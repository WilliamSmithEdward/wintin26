//! ANSI color state machine, escape sequence parsing, WinTin window-switch
//! routing, and stripping ported from `old-source/colorstate.cpp`,
//! `old-source/MAIN.C`, and `old-source/telnevw.cpp`.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Represents a foreground or background ANSI color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AnsiColor {
    #[default]
    Default,
    /// Standard 8 colors (0=black, 1=red, 2=green, 3=yellow/brown, 4=blue, 5=magenta, 6=cyan, 7=white).
    Standard(u8),
    /// Bright/intense 8 colors (0..=7, e.g. SGR 90..97 / 100..107).
    Bright(u8),
    /// 256-color palette index (SGR 38;5;n / 48;5;n).
    Indexed(u8),
    /// 24-bit TrueColor RGB (SGR 38;2;r;g;b / 48;2;r;g;b).
    Rgb(u8, u8, u8),
}

/// Faithful representation of WinTin's `ColorState` extended for modern ANSI SGR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ColorState {
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    /// SGR 1: bold (and brightens standard fg in classic terminals).
    pub bold: bool,
    /// SGR 2: in WinTin (`highligh.c` & `telnevw.cpp`), code 2 means bright/light palette!
    pub light: bool,
    /// SGR 3: italic.
    pub italic: bool,
    /// SGR 4: underline.
    pub underline: bool,
    /// SGR 7: reverse video.
    pub reverse: bool,
}

/// Outcome of applying an ANSI SGR sequence (`\x1b[...m`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SgrOutcome {
    /// Sequence was invalid or incomplete.
    Invalid,
    /// Normal SGR codes applied to `ColorState` (with count of codes).
    Applied(usize),
    /// WinTin's special `\x1b[99m` code requesting revert to previous color state.
    RevertPrevious,
}

/// A styled text segment within a terminal line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyledSpan {
    pub text: String,
    pub style: ColorState,
}

impl ColorState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Assign a single classic SGR code matching `ColorState::Assign` plus modern SGR codes.
    pub fn assign(&mut self, code: u16) {
        match code {
            0 => self.reset(),
            1 => self.bold = true,
            2 => self.light = true,
            3 => self.italic = true,
            4 => self.underline = true,
            7 => self.reverse = true,
            22 => {
                self.bold = false;
                self.light = false;
            }
            23 => self.italic = false,
            24 => self.underline = false,
            27 => self.reverse = false,
            30..=37 => self.fg = AnsiColor::Standard((code - 30) as u8),
            39 => self.fg = AnsiColor::Default,
            40..=47 => self.bg = AnsiColor::Standard((code - 40) as u8),
            49 => self.bg = AnsiColor::Default,
            90..=97 => self.fg = AnsiColor::Bright((code - 90) as u8),
            100..=107 => self.bg = AnsiColor::Bright((code - 100) as u8),
            _ => {}
        }
    }

    /// Parse and merge an ANSI SGR sequence starting at `buf` (`\x1b[...m`).
    /// Returns `(outcome, bytes_consumed)`.
    pub fn merge_ansi(&mut self, buf: &str) -> (SgrOutcome, usize) {
        let bytes = buf.as_bytes();
        if bytes.len() < 3 || bytes[0] != 0x1b || bytes[1] != b'[' {
            return (SgrOutcome::Invalid, 0);
        }

        let mut i = 2usize;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b';') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'm' {
            return (SgrOutcome::Invalid, 0);
        }

        let consumed = i + 1;
        let inner = &buf[2..i];

        // `\x1b[m` is equivalent to `\x1b[0m` in ANSI/VT100.
        if inner.is_empty() {
            self.reset();
            return (SgrOutcome::Applied(1), consumed);
        }

        // WinTin highlights emit `\x1b[;31m` (leading semicolon) — skip empty leading fields.
        // Stack-allocated buffer avoids heap allocation on every ANSI SGR code.
        let mut codes = [0u16; 16];
        let mut count = 0usize;
        for part in inner.split(';') {
            if part.is_empty() {
                continue;
            }
            if let Ok(v) = part.parse::<u16>() {
                if count < codes.len() {
                    codes[count] = v;
                    count += 1;
                }
            }
        }

        if count == 0 {
            self.reset();
            return (SgrOutcome::Applied(1), consumed);
        }

        if count == 1 && codes[0] == 99 {
            return (SgrOutcome::RevertPrevious, consumed);
        }

        let mut idx = 0usize;
        while idx < count {
            match codes[idx] {
                38 if idx + 2 < count && codes[idx + 1] == 5 => {
                    self.fg = AnsiColor::Indexed(codes[idx + 2] as u8);
                    idx += 3;
                }
                38 if idx + 4 < count && codes[idx + 1] == 2 => {
                    self.fg = AnsiColor::Rgb(
                        codes[idx + 2] as u8,
                        codes[idx + 3] as u8,
                        codes[idx + 4] as u8,
                    );
                    idx += 5;
                }
                48 if idx + 2 < count && codes[idx + 1] == 5 => {
                    self.bg = AnsiColor::Indexed(codes[idx + 2] as u8);
                    idx += 3;
                }
                48 if idx + 4 < count && codes[idx + 1] == 2 => {
                    self.bg = AnsiColor::Rgb(
                        codes[idx + 2] as u8,
                        codes[idx + 3] as u8,
                        codes[idx + 4] as u8,
                    );
                    idx += 5;
                }
                code => {
                    self.assign(code);
                    idx += 1;
                }
            }
        }

        (SgrOutcome::Applied(count), consumed)
    }

    /// Format this state back into an ANSI escape sequence (fixes the original
    /// `ColorState::FormatAnsi` bug where `csAnsi->Left(...)` ignored its return value).
    pub fn format_ansi(&self) -> String {
        if self.is_default() {
            return "\x1b[0m".to_string();
        }

        let mut parts: Vec<String> = Vec::new();
        match self.fg {
            AnsiColor::Default => {}
            AnsiColor::Standard(n) => parts.push((30 + n).to_string()),
            AnsiColor::Bright(n) => parts.push((90 + n).to_string()),
            AnsiColor::Indexed(n) => parts.push(format!("38;5;{n}")),
            AnsiColor::Rgb(r, g, b) => parts.push(format!("38;2;{r};{g};{b}")),
        }
        match self.bg {
            AnsiColor::Default => {}
            AnsiColor::Standard(n) => parts.push((40 + n).to_string()),
            AnsiColor::Bright(n) => parts.push((100 + n).to_string()),
            AnsiColor::Indexed(n) => parts.push(format!("48;5;{n}")),
            AnsiColor::Rgb(r, g, b) => parts.push(format!("48;2;{r};{g};{b}")),
        }
        if self.bold {
            parts.push("1".to_string());
        }
        if self.light {
            parts.push("2".to_string());
        }
        if self.italic {
            parts.push("3".to_string());
        }
        if self.underline {
            parts.push("4".to_string());
        }
        if self.reverse {
            parts.push("7".to_string());
        }
        if parts.is_empty() {
            return "\x1b[0m".to_string();
        }
        format!("\x1b[{}m", parts.join(";"))
    }
}

/// Zero-allocation fast path when `input` contains no ESC (`0x1b`) bytes.
pub fn strip_ansi_cow(input: &str) -> Cow<'_, str> {
    if !input.as_bytes().contains(&0x1b) {
        Cow::Borrowed(input)
    } else {
        Cow::Owned(strip_ansi(input))
    }
}

/// Strip ANSI color sequences (`\x1b[[0-9;]*m`) as well as trailing incomplete
/// escape sequences (faithful port of `MAIN.C::strip`, safe on empty strings).
pub fn strip_ansi(input: &str) -> String {
    if !input.as_bytes().contains(&0x1b) {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut chunk_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                let mut end = i + 2;
                while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b';') {
                    end += 1;
                }
                if end >= bytes.len() {
                    // Partial ANSI sequence at end of string: strip it (matches MAIN.C::strip).
                    out.push_str(&input[chunk_start..i]);
                    return out;
                }
                if bytes[end] == b'm' {
                    out.push_str(&input[chunk_start..i]);
                    i = end + 1;
                    chunk_start = i;
                    continue;
                }
                // Non-SGR CSI sequence: preserve literally and advance to `end`.
                i = end;
                continue;
            } else if i + 1 == bytes.len() {
                // Trailing bare ESC: strip it (matches MAIN.C::strip).
                out.push_str(&input[chunk_start..i]);
                return out;
            }
        }
        // Safe for UTF-8: 0x1b (< 0x80) never appears in UTF-8 continuation bytes.
        i += 1;
    }

    out.push_str(&input[chunk_start..]);
    out
}

/// Parse a string containing ANSI SGR codes into styled spans, updating `current`
/// and `previous` color state (for WinTin's `\x1b[99m` revert code).
pub fn parse_ansi_spans(
    input: &str,
    current: &mut ColorState,
    previous: &mut ColorState,
) -> Vec<StyledSpan> {
    if input.is_empty() {
        return Vec::new();
    }
    let bytes = input.as_bytes();
    if !bytes.contains(&0x1b) {
        return vec![StyledSpan {
            text: input.to_string(),
            style: *current,
        }];
    }
    let mut spans: Vec<StyledSpan> = Vec::new();
    let mut text_start = 0usize;
    let mut i = 0usize;

    let push_slice = |spans: &mut Vec<StyledSpan>, slice: &str, style: ColorState| {
        if slice.is_empty() {
            return;
        }
        if let Some(last) = spans.last_mut() {
            if last.style == style {
                last.text.push_str(slice);
                return;
            }
        }
        spans.push(StyledSpan {
            text: slice.to_string(),
            style,
        });
    };

    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'[' {
            let mut probe = *current;
            let (outcome, consumed) = probe.merge_ansi(&input[i..]);
            match outcome {
                SgrOutcome::Applied(_) => {
                    push_slice(&mut spans, &input[text_start..i], *current);
                    *previous = *current;
                    *current = probe;
                    i += consumed;
                    text_start = i;
                    continue;
                }
                SgrOutcome::RevertPrevious => {
                    push_slice(&mut spans, &input[text_start..i], *current);
                    *current = *previous;
                    i += consumed;
                    text_start = i;
                    continue;
                }
                SgrOutcome::Invalid => {
                    // Check if it is a non-SGR CSI sequence (e.g. \x1b[2J, \x1b[H) and strip it cleanly
                    // instead of displaying raw ESC garbage in the terminal.
                    let mut end = i + 2;
                    while end < bytes.len()
                        && (bytes[end].is_ascii_digit() || bytes[end] == b';' || bytes[end] == b'?')
                    {
                        end += 1;
                    }
                    if end < bytes.len() && (0x40..=0x7e).contains(&bytes[end]) {
                        push_slice(&mut spans, &input[text_start..i], *current);
                        i = end + 1;
                        text_start = i;
                        continue;
                    }
                }
            }
        }
        // Safe for UTF-8: 0x1b (< 0x80) never appears in UTF-8 continuation bytes.
        i += 1;
    }

    push_slice(&mut spans, &input[text_start..], *current);
    spans
}

/// Segment emitted after splitting WinTin window-switch sequences (`\x1b[5Xm` / `\x1b[6Xm`)
/// as implemented in `MAIN.C::keyio` and `MAIN.C::wswitch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowChunk {
    /// Target window index (0 = main window, 1..=9 = child windows).
    pub window: usize,
    /// If `true` (`6X`), also echo to main window 0.
    pub also_main: bool,
    pub text: String,
}

/// Parse WinTin's window-switch escape sequences (`\x1b[5Xm` and `\x1b[6Xm`)
/// routed by `#highlight {51} ...` through `{69}`.
/// Fast O(N) scan (zero heap allocations) checking whether `input` contains any
/// WinTin child-window switch sequence (`\x1b[5Nm`, `\x1b[6Nm`, `\x1b[5N,`, `\x1b[6N,`).
pub fn has_window_switch(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i + 4 < bytes.len() {
        if bytes[i] == 0x1b
            && bytes[i + 1] == b'['
            && (bytes[i + 2] == b'5' || bytes[i + 2] == b'6')
            && bytes[i + 3].is_ascii_digit()
            && (bytes[i + 4] == b'm' || bytes[i + 4] == b',')
        {
            return true;
        }
        i += 1;
    }
    false
}

pub fn split_window_switches(input: &str) -> Vec<WindowChunk> {
    let mut chunks = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut literal_start = 0usize;

    while i < bytes.len() {
        if i + 4 < bytes.len()
            && bytes[i] == 0x1b
            && bytes[i + 1] == b'['
            && (bytes[i + 2] == b'5' || bytes[i + 2] == b'6')
            && bytes[i + 3].is_ascii_digit()
            && (bytes[i + 4] == b'm' || bytes[i + 4] == b',')
        {
            if i > literal_start {
                chunks.push(WindowChunk {
                    window: 0,
                    also_main: false,
                    text: input[literal_start..i].to_string(),
                });
            }

            let window = (bytes[i + 3] - b'0') as usize;
            let also_main = bytes[i + 2] == b'6';
            let payload_start = i + 5;

            if let Some(rel_end) = input[payload_start..].find("\x1b[99m") {
                let payload_end = payload_start + rel_end;
                let payload = &input[payload_start..payload_end];
                if !payload.is_empty() {
                    chunks.push(WindowChunk {
                        window,
                        also_main,
                        text: format!("{payload}\r\n"),
                    });
                }
                i = payload_end + 5; // skip \x1b[99m
                literal_start = i;
            } else {
                let payload = &input[payload_start..];
                if !payload.is_empty() {
                    chunks.push(WindowChunk {
                        window,
                        also_main,
                        text: format!("{payload}\r\n"),
                    });
                }
                return chunks;
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            i += ch.len_utf8();
        }
    }

    if literal_start < bytes.len() {
        chunks.push(WindowChunk {
            window: 0,
            also_main: false,
            text: input[literal_start..].to_string(),
        });
    }

    chunks
}
