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
