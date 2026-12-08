#![windows_subsystem = "windows"]

fn main() {
    #[cfg(windows)]
    vietype::tray_app::run_main();
}
