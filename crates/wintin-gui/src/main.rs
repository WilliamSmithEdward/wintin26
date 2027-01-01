#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use wintin_gui::WinTinApp;

fn main() -> eframe::Result {
    // Faithful CLI support matching WinTin 95 (`telnet.cpp:75`, `MAIN.C:205`):
    // - A leading `-` flag skips loading saved profile settings.
    // - A file path argument loads that command file on startup.
    let mut args = std::env::args().skip(1);
    let first_arg = args.next();
    let read_profile = first_arg
        .as_deref()
        .map(|s| !s.starts_with('-'))
        .unwrap_or(true);
    let startup_rc = first_arg.filter(|s| !s.starts_with('-'));

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("WinTin26")
            .with_icon(wintin_gui::app_icon())
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "WinTin26",
        native_options,
        Box::new(move |cc| Ok(Box::new(WinTinApp::new(cc, startup_rc, read_profile)))),
    )
}
