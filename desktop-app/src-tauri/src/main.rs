// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux_vsync;

fn main() {
    #[cfg(target_os = "linux")]
    {
        // On NVIDIA the DMA-BUF renderer either crashes on Wayland (protocol error 71)
        // or drops to ~60fps while scrolling; the fallback renderer keeps up at 240Hz.
        // Runs native Wayland when available (XWayland blurs fractionally scaled monitors).
        if std::env::var("WEBKIT_DISABLE_DMABUF_RENDERER").is_err() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }

    desktop_app_lib::run();
}
