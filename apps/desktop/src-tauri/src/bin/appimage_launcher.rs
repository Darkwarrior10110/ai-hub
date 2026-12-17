fn main() {
    #[cfg(target_os = "linux")]
    {
        let code = app_lib::installer::platform::linux::appimage_bootstrap::main_entry();
        std::process::exit(code);
    }

    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("ai-hub-appimage launcher is supported on Linux only.");
        std::process::exit(1);
    }
}
