fn main() {
    // Export the WebKitGTK vsync interposers (src/linux_vsync.rs) from the executable so
    // they take precedence over the GDK/libdrm definitions at dynamic-link time.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        for symbol in ["gdk_monitor_get_width_mm", "gdk_monitor_get_height_mm", "drmWaitVBlank"] {
            println!("cargo:rustc-link-arg-bins=-Wl,--export-dynamic-symbol={symbol}");
        }
    }
    tauri_build::build()
}
