//! `wintin-gui` library modules exposing `WinTinApp` for both the desktop binary
//! and automated `egui_kittest` headless GUI & visual snapshot tests.

pub mod app;
pub mod dock;
pub mod fonts;
pub mod input_bar;
pub mod panels;
pub mod sidebar;
pub mod sound;
pub mod storage;
pub mod terminal_view;
pub mod theme;

pub use app::WinTinApp;

/// Custom WinTin26 application icon (64x64 RGBA) applied to the main window
/// and every detached session window.
pub fn app_icon() -> std::sync::Arc<egui::IconData> {
    std::sync::Arc::new(egui::IconData {
        rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
        width: 64,
        height: 64,
    })
}
