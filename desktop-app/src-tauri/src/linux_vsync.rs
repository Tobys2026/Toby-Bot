//! Lets WebKitGTK pace frames at the monitor's real refresh rate on NVIDIA.
//!
//! WebKitGTK drives requestAnimationFrame and painting from a vblank monitor. It only
//! uses real vsync if it can (1) match the GDK monitor to a DRM connector by *exact*
//! physical size and (2) call `drmWaitVBlank`. Otherwise it falls back to a fixed 60fps
//! timer. Both fail here: the kernel reports EDID sizes in whole centimetres while GDK
//! reports millimetres, and nvidia-drm does not support `drmWaitVBlank`.
//!
//! These exported symbols interpose the GDK/libdrm functions WebKit calls from this
//! process (see `build.rs`), so WebKit finds the CRTC and gets ticks at the CRTC's
//! actual refresh rate. When the real calls work, they are used unchanged.

use libc::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::ffi::CStr;
use std::sync::atomic::{AtomicI64, Ordering};

type GdkMonitor = c_void;
type MonitorMmFn = unsafe extern "C" fn(*mut GdkMonitor) -> c_int;

unsafe fn next_symbol(name: &CStr) -> *mut c_void {
    libc::dlsym(libc::RTLD_NEXT, name.as_ptr())
}

unsafe fn real_monitor_mm(monitor: *mut GdkMonitor) -> Option<(c_int, c_int)> {
    let w = next_symbol(c"gdk_monitor_get_width_mm");
    let h = next_symbol(c"gdk_monitor_get_height_mm");
    if w.is_null() || h.is_null() {
        return None;
    }
    let w: MonitorMmFn = std::mem::transmute(w);
    let h: MonitorMmFn = std::mem::transmute(h);
    Some((w(monitor), h(monitor)))
}

/// Physical sizes of connected outputs as the kernel reports them (EDID cm * 10).
fn drm_connector_sizes() -> Vec<(c_int, c_int)> {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains('-'))
        .filter_map(|e| {
            let path = e.path();
            let status = std::fs::read_to_string(path.join("status")).ok()?;
            if status.trim() != "connected" {
                return None;
            }
            let edid = std::fs::read(path.join("edid")).ok()?;
            let (w, h) = (*edid.get(21)? as c_int * 10, *edid.get(22)? as c_int * 10);
            (w > 0 && h > 0).then_some((w, h))
        })
        .collect()
}

unsafe fn snapped_monitor_mm(monitor: *mut GdkMonitor) -> (c_int, c_int) {
    let Some((w, h)) = real_monitor_mm(monitor) else {
        return (0, 0);
    };
    let distance = |&(cw, ch): &(c_int, c_int)| (cw - w).abs() + (ch - h).abs();
    match drm_connector_sizes().into_iter().min_by_key(distance) {
        Some(size) if distance(&size) <= 20 => size,
        _ => (w, h),
    }
}

#[no_mangle]
pub unsafe extern "C" fn gdk_monitor_get_width_mm(monitor: *mut GdkMonitor) -> c_int {
    snapped_monitor_mm(monitor).0
}

#[no_mangle]
pub unsafe extern "C" fn gdk_monitor_get_height_mm(monitor: *mut GdkMonitor) -> c_int {
    snapped_monitor_mm(monitor).1
}

// --- libdrm ---------------------------------------------------------------------------

const DRM_VBLANK_RELATIVE: c_uint = 0x1;
const DRM_VBLANK_SECONDARY: c_uint = 0x2000_0000;
const DRM_VBLANK_HIGH_CRTC_MASK: c_uint = 0x0000_003e;
const DRM_VBLANK_HIGH_CRTC_SHIFT: c_uint = 1;
const MAX_CRTCS: usize = 32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrmVBlankRequest {
    kind: c_uint,
    sequence: c_uint,
    signal: c_ulong,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DrmVBlankReply {
    kind: c_uint,
    sequence: c_uint,
    tval_sec: c_long,
    tval_usec: c_long,
}

#[repr(C)]
pub union DrmVBlank {
    request: DrmVBlankRequest,
    reply: DrmVBlankReply,
}

#[repr(C)]
struct DrmModeRes {
    count_fbs: c_int,
    fbs: *mut u32,
    count_crtcs: c_int,
    crtcs: *mut u32,
    count_connectors: c_int,
    connectors: *mut u32,
    count_encoders: c_int,
    encoders: *mut u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

#[repr(C)]
struct DrmModeModeInfo {
    clock: u32,
    hdisplay: u16,
    hsync_start: u16,
    hsync_end: u16,
    htotal: u16,
    hskew: u16,
    vdisplay: u16,
    vsync_start: u16,
    vsync_end: u16,
    vtotal: u16,
    vscan: u16,
    vrefresh: u32,
    flags: u32,
    kind: u32,
    name: [c_char; 32],
}

#[repr(C)]
struct DrmModeCrtc {
    crtc_id: u32,
    buffer_id: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    mode_valid: c_int,
    mode: DrmModeModeInfo,
    gamma_size: c_int,
}

static PERIOD_NS: [AtomicI64; MAX_CRTCS] = [const { AtomicI64::new(0) }; MAX_CRTCS];
static NEXT_TICK_NS: [AtomicI64; MAX_CRTCS] = [const { AtomicI64::new(0) }; MAX_CRTCS];

fn monotonic_ns() -> i64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec * 1_000_000_000 + ts.tv_nsec
}

/// Frame period of the CRTC's current mode, read via the unprivileged mode-query ioctls.
unsafe fn crtc_period_ns(fd: c_int, index: usize) -> i64 {
    let cached = PERIOD_NS[index].load(Ordering::Relaxed);
    if cached > 0 {
        return cached;
    }
    let mut period = 1_000_000_000 / 60;
    let get_res = libc::dlsym(libc::RTLD_DEFAULT, c"drmModeGetResources".as_ptr());
    let free_res = libc::dlsym(libc::RTLD_DEFAULT, c"drmModeFreeResources".as_ptr());
    let get_crtc = libc::dlsym(libc::RTLD_DEFAULT, c"drmModeGetCrtc".as_ptr());
    let free_crtc = libc::dlsym(libc::RTLD_DEFAULT, c"drmModeFreeCrtc".as_ptr());
    if !get_res.is_null() && !free_res.is_null() && !get_crtc.is_null() && !free_crtc.is_null() {
        let get_res: unsafe extern "C" fn(c_int) -> *mut DrmModeRes = std::mem::transmute(get_res);
        let free_res: unsafe extern "C" fn(*mut DrmModeRes) = std::mem::transmute(free_res);
        let get_crtc: unsafe extern "C" fn(c_int, u32) -> *mut DrmModeCrtc = std::mem::transmute(get_crtc);
        let free_crtc: unsafe extern "C" fn(*mut DrmModeCrtc) = std::mem::transmute(free_crtc);

        let res = get_res(fd);
        if !res.is_null() {
            if index < (*res).count_crtcs.max(0) as usize {
                let crtc = get_crtc(fd, *(*res).crtcs.add(index));
                if !crtc.is_null() {
                    let mode = &(*crtc).mode;
                    if (*crtc).mode_valid != 0 && mode.clock > 0 && mode.htotal > 0 && mode.vtotal > 0 {
                        period = mode.htotal as i64 * mode.vtotal as i64 * 1_000_000 / mode.clock as i64;
                    }
                    free_crtc(crtc);
                }
            }
            free_res(res);
        }
    }
    PERIOD_NS[index].store(period, Ordering::Relaxed);
    period
}

#[no_mangle]
pub unsafe extern "C" fn drmWaitVBlank(fd: c_int, vbl: *mut DrmVBlank) -> c_int {
    let real = next_symbol(c"drmWaitVBlank");
    if vbl.is_null() || real.is_null() {
        return -libc::EINVAL;
    }
    let real: unsafe extern "C" fn(c_int, *mut DrmVBlank) -> c_int = std::mem::transmute(real);

    let request = (*vbl).request;
    let ret = real(fd, vbl);
    if ret == 0 || request.kind & DRM_VBLANK_RELATIVE == 0 {
        return ret;
    }

    let index = if request.kind & DRM_VBLANK_SECONDARY != 0 {
        1
    } else {
        ((request.kind & DRM_VBLANK_HIGH_CRTC_MASK) >> DRM_VBLANK_HIGH_CRTC_SHIFT) as usize
    };
    if index >= MAX_CRTCS {
        return ret;
    }
    if request.sequence == 0 {
        return 0;
    }

    // Sleep to the next frame boundary on a fixed grid so ticks don't drift.
    let period = crtc_period_ns(fd, index);
    let now = monotonic_ns();
    let mut target = NEXT_TICK_NS[index].load(Ordering::Relaxed);
    if target <= now {
        target = now + period - (now - target) % period;
    }
    target += (request.sequence as i64 - 1) * period;
    NEXT_TICK_NS[index].store(target + period, Ordering::Relaxed);

    let deadline = libc::timespec {
        tv_sec: (target / 1_000_000_000) as libc::time_t,
        tv_nsec: (target % 1_000_000_000) as c_long,
    };
    while libc::clock_nanosleep(libc::CLOCK_MONOTONIC, libc::TIMER_ABSTIME, &deadline, std::ptr::null_mut())
        == libc::EINTR
    {}

    (*vbl).reply = DrmVBlankReply {
        kind: request.kind,
        sequence: 0,
        tval_sec: deadline.tv_sec as c_long,
        tval_usec: deadline.tv_nsec / 1000,
    };
    0
}
