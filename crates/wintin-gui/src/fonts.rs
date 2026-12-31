//! System monospace & UI font discovery and loading for crisp 2026 terminal
//! rendering on Windows (Cascadia Mono, Consolas, Lucida Console, Courier New,
//! Segoe UI) with graceful fallback to egui's bundled fonts.

use egui::{FontData, FontDefinitions, FontFamily};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// Available terminal font choices exposed in the Settings dialog.
pub const FONT_CHOICES: &[&str] = &[
    "Auto (Cascadia / Consolas)",
    "Cascadia Mono",
    "Consolas",
    "Lucida Console",
    "Courier New",
    "Built-in Monospace",
];

/// Custom font family name for bold monospace spans.
pub const MONO_BOLD_FAMILY: &str = "MonoBold";

/// Install crisp monospace and UI fonts into the `egui::Context`.
pub fn configure_fonts(ctx: &egui::Context, preferred_mono: &str) {
    let mut fonts = FontDefinitions::default();

    // Load Segoe UI for crisp native-feeling Windows chrome if available.
    if let Some(ui_bytes) = load_first_existing(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]) {
        fonts.font_data.insert(
            "system_ui".to_owned(),
            Arc::new(FontData::from_owned(ui_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "system_ui".to_owned());
    }

    let (regular_candidates, bold_candidates): (&[&str], &[&str]) = match preferred_mono {
        "Cascadia Mono" => (
            &[
                r"C:\Windows\Fonts\CascadiaMono.ttf",
                r"C:\Windows\Fonts\CascadiaCode.ttf",
                r"C:\Windows\Fonts\consola.ttf",
            ],
            &[
                r"C:\Windows\Fonts\CascadiaMono-Bold.ttf",
                r"C:\Windows\Fonts\consolab.ttf",
            ],
        ),
        "Consolas" => (
            &[r"C:\Windows\Fonts\consola.ttf"],
            &[r"C:\Windows\Fonts\consolab.ttf"],
        ),
        "Lucida Console" => (
            &[r"C:\Windows\Fonts\lucon.ttf"],
            &[r"C:\Windows\Fonts\lucon.ttf"],
        ),
        "Courier New" => (
            &[r"C:\Windows\Fonts\cour.ttf"],
            &[r"C:\Windows\Fonts\courbd.ttf"],
        ),
        "Built-in Monospace" => (&[], &[]),
        _ => (
            &[
                r"C:\Windows\Fonts\CascadiaMono.ttf",
                r"C:\Windows\Fonts\consola.ttf",
                r"C:\Windows\Fonts\lucon.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            ],
            &[
                r"C:\Windows\Fonts\consolab.ttf",
                r"C:\Windows\Fonts\courbd.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            ],
        ),
    };

    if let Some(mono_bytes) = load_first_existing(regular_candidates) {
        fonts.font_data.insert(
            "terminal_mono".to_owned(),
            Arc::new(FontData::from_owned(mono_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "terminal_mono".to_owned());
    }

    let mut bold_chain = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    if let Some(bold_bytes) = load_first_existing(bold_candidates) {
        fonts.font_data.insert(
            "terminal_mono_bold".to_owned(),
            Arc::new(FontData::from_owned(bold_bytes)),
        );
        bold_chain.insert(0, "terminal_mono_bold".to_owned());
    }
    fonts
        .families
        .insert(FontFamily::Name(MONO_BOLD_FAMILY.into()), bold_chain);

    ctx.set_fonts(fonts);
}

fn load_first_existing(paths: &[&str]) -> Option<Vec<u8>> {
    for p in paths {
        if Path::new(p).is_file() {
            if let Ok(bytes) = fs::read(p) {
                return Some(bytes);
            }
        }
    }
    None
}
