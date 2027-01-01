//! Matched system monospace & UI font loading for crisp DPI-aware rendering.
//!
//! Always pairs Regular and Bold from the exact same font family so ANSI bold
//! spans share identical glyph advance width and vertical baseline.

use egui::{FontData, FontDefinitions, FontFamily};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// Available terminal font choices exposed in Settings.
pub const FONT_CHOICES: &[&str] = &[
    "Auto",
    "Consolas",
    "Cascadia Mono",
    "Lucida Console",
    "Courier New",
    "Built-in",
];

/// Custom font family name for bold monospace spans.
pub const MONO_BOLD_FAMILY: &str = "MonoBold";

struct FontPair {
    regular: &'static str,
    bold: &'static str,
}

const MATCHED_MONO_PAIRS: &[(&str, &[FontPair])] = &[
    (
        "Consolas",
        &[FontPair {
            regular: r"C:\Windows\Fonts\consola.ttf",
            bold: r"C:\Windows\Fonts\consolab.ttf",
        }],
    ),
    (
        "Cascadia Mono",
        &[
            FontPair {
                regular: r"C:\Windows\Fonts\CascadiaMono.ttf",
                bold: r"C:\Windows\Fonts\CascadiaMono-Bold.ttf",
            },
            FontPair {
                regular: r"C:\Windows\Fonts\CascadiaMono.ttf",
                bold: r"C:\Windows\Fonts\CascadiaMono.ttf",
            },
        ],
    ),
    (
        "Lucida Console",
        &[FontPair {
            regular: r"C:\Windows\Fonts\lucon.ttf",
            bold: r"C:\Windows\Fonts\lucon.ttf",
        }],
    ),
    (
        "Courier New",
        &[FontPair {
            regular: r"C:\Windows\Fonts\cour.ttf",
            bold: r"C:\Windows\Fonts\courbd.ttf",
        }],
    ),
];

/// Install matched monospace and UI fonts into the `egui::Context`.
pub fn configure_fonts(ctx: &egui::Context, preferred_mono: &str) {
    let mut fonts = FontDefinitions::default();

    // Load Segoe UI (or DejaVu Sans on Linux) for crisp native UI chrome.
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

    let selected_pair: Option<(Vec<u8>, Option<Vec<u8>>)> = if preferred_mono == "Built-in" {
        None
    } else if let Some((_, pairs)) = MATCHED_MONO_PAIRS
        .iter()
        .find(|(name, _)| *name == preferred_mono)
    {
        load_matched_pair(pairs)
    } else {
        // "Auto": prefer a family that has BOTH matched static Regular and Bold files
        // (Consolas on Windows, DejaVu Sans Mono on Linux) so bold text never shifts baseline.
        let auto_pairs = [
            FontPair {
                regular: r"C:\Windows\Fonts\consola.ttf",
                bold: r"C:\Windows\Fonts\consolab.ttf",
            },
            FontPair {
                regular: r"C:\Windows\Fonts\CascadiaMono.ttf",
                bold: r"C:\Windows\Fonts\CascadiaMono-Bold.ttf",
            },
            FontPair {
                regular: r"C:\Windows\Fonts\CascadiaMono.ttf",
                bold: r"C:\Windows\Fonts\CascadiaMono.ttf",
            },
            FontPair {
                regular: r"C:\Windows\Fonts\cour.ttf",
                bold: r"C:\Windows\Fonts\courbd.ttf",
            },
            FontPair {
                regular: r"C:\Windows\Fonts\lucon.ttf",
                bold: r"C:\Windows\Fonts\lucon.ttf",
            },
            FontPair {
                regular: "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                bold: "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            },
        ];
        load_matched_pair(&auto_pairs)
    };

    if let Some((reg_bytes, bold_bytes_opt)) = selected_pair {
        fonts.font_data.insert(
            "terminal_mono".to_owned(),
            Arc::new(FontData::from_owned(reg_bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "terminal_mono".to_owned());

        let mut bold_chain = fonts
            .families
            .get(&FontFamily::Monospace)
            .cloned()
            .unwrap_or_default();
        if let Some(bold_bytes) = bold_bytes_opt {
            fonts.font_data.insert(
                "terminal_mono_bold".to_owned(),
                Arc::new(FontData::from_owned(bold_bytes)),
            );
            bold_chain.insert(0, "terminal_mono_bold".to_owned());
        }
        fonts
            .families
            .insert(FontFamily::Name(MONO_BOLD_FAMILY.into()), bold_chain);
    } else {
        let mono_chain = fonts
            .families
            .get(&FontFamily::Monospace)
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(FontFamily::Name(MONO_BOLD_FAMILY.into()), mono_chain);
    }

    ctx.set_fonts(fonts);
}

fn load_matched_pair(pairs: &[FontPair]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    for pair in pairs {
        if Path::new(pair.regular).is_file() && Path::new(pair.bold).is_file() {
            if let Ok(reg) = fs::read(pair.regular) {
                let bold = if pair.bold == pair.regular {
                    None
                } else {
                    fs::read(pair.bold).ok()
                };
                return Some((reg, bold));
            }
        }
    }
    None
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
