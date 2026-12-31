//! Argument parsing, speedwalk expansion, and command-file quoting helpers
//! ported from `old-source/PARSE.C` and `old-source/FILES.c`.

use crate::config::{DEFAULT_CLOSE, DEFAULT_OPEN};

/// Advance past leading ASCII whitespace (`PARSE.C::space_out`).
pub fn space_out(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_ascii_whitespace())
}

/// Extract all remaining characters up to an unnested `;`, preserving `\` and `"`
/// (`PARSE.C::get_arg_all`). Returns `(arg, rest)`.
pub fn get_arg_all(s: &str) -> (String, &str) {
    let s = space_out(s);
    let mut arg = String::with_capacity(s.len());
    let mut nest: i32 = 0;
    let mut chars = s.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            arg.push(ch);
            if let Some((_, next_ch)) = chars.next() {
                arg.push(next_ch);
            }
        } else if ch == ';' && nest < 1 {
            return (arg, &s[idx..]);
        } else if ch == DEFAULT_OPEN {
            nest += 1;
            arg.push(ch);
        } else if ch == DEFAULT_CLOSE {
            nest -= 1;
            arg.push(ch);
        } else {
            arg.push(ch);
        }
    }

    (arg, "")
}

/// Extract all remaining characters up to an unnested `;`, unescaping `\`
/// (`PARSE.C::get_arg_with_spaces`). Returns `(arg, rest)`.
pub fn get_arg_with_spaces(s: &str) -> (String, &str) {
    let s = space_out(s);
    let mut arg = String::with_capacity(s.len());
    let mut nest: i32 = 0;
    let mut chars = s.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            if let Some((_, next_ch)) = chars.next() {
                arg.push(next_ch);
            }
        } else if ch == ';' && nest == 0 {
            return (arg, &s[idx..]);
        } else if ch == DEFAULT_OPEN {
            nest += 1;
            arg.push(ch);
        } else if ch == DEFAULT_CLOSE {
            arg.push(ch);
            nest -= 1;
        } else {
            arg.push(ch);
        }
    }

    (arg, "")
}

/// Extract one argument stopping at unquoted spaces or unquoted `;`, stripping `"`
/// and unescaping `\` (`PARSE.C::get_arg_stop_spaces`). Returns `(arg, rest)`.
pub fn get_arg_stop_spaces(s: &str) -> (String, &str) {
    let s = space_out(s);
    let mut arg = String::with_capacity(s.len());
    let mut inside_quotes = false;
    let mut chars = s.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            if let Some((_, next_ch)) = chars.next() {
                arg.push(next_ch);
            }
        } else if ch == '"' {
            inside_quotes = !inside_quotes;
        } else if ch == ';' {
            if inside_quotes {
                arg.push(ch);
            } else {
                return (arg, &s[idx..]);
            }
        } else if !inside_quotes && ch == ' ' {
            return (arg, &s[idx..]);
        } else {
            arg.push(ch);
        }
    }

    (arg, "")
}

/// Result of `get_arg_in_braces`: `(arg, rest, unmatched_braces)`.
pub fn get_arg_in_braces(s: &str, with_spaces: bool) -> (String, &str, bool) {
    let s = space_out(s);
    if !s.starts_with(DEFAULT_OPEN) {
        let (arg, rest) = if with_spaces {
            get_arg_with_spaces(s)
        } else {
            get_arg_stop_spaces(s)
        };
        return (arg, rest, false);
    }

    let inner = &s[DEFAULT_OPEN.len_utf8()..];
    let mut arg = String::with_capacity(inner.len());
    let mut nest: i32 = 0;

    for (idx, ch) in inner.char_indices() {
        if ch == DEFAULT_CLOSE && nest == 0 {
            let after = &inner[idx + ch.len_utf8()..];
            return (arg, after, false);
        }
        if ch == DEFAULT_OPEN {
            nest += 1;
        } else if ch == DEFAULT_CLOSE {
            nest -= 1;
        }
        arg.push(ch);
    }

    // Reached end of string without matching '}'
    (arg, "", true)
}

/// Direction lookup table matching `PARSE.C::dirmap`.
pub fn is_speedwalk_dir(c: char) -> bool {
    matches!(c, 'n' | 's' | 'e' | 'w' | 'u' | 'd')
}

/// Full direction name matching `PARSE.C::full_dir`.
pub fn full_dir(c: char) -> Option<&'static str> {
    match c {
        'n' => Some("north"),
        's' => Some("south"),
        'e' => Some("east"),
        'w' => Some("west"),
        'u' => Some("up"),
        'd' => Some("down"),
        _ => None,
    }
}

/// Returns `true` if `s` is a valid WinTin speedwalk token (only digits and
/// `n/s/e/w/u/d`, with at least one direction character). Matches `PARSE.C::is_speedwalk_dirs`.
pub fn is_speedwalk_dirs(s: &str) -> bool {
    let mut has_dir = false;
    for ch in s.chars() {
        if !is_speedwalk_dir(ch) && !ch.is_ascii_digit() {
            return false;
        }
        if !ch.is_ascii_digit() {
            has_dir = true;
        }
    }
    has_dir
}

/// Expand a speedwalk string (e.g. `"3n2eu"`) into individual single-letter
/// direction steps (`['n','n','n','e','e','u']`), capped cleanly per multiplier
/// to prevent accidental DoS from huge numbers like `"999999999n"`.
pub fn expand_speedwalk(s: &str) -> Vec<char> {
    const MAX_STEP_REPEAT: usize = 1000;
    let mut steps = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        let mut count: usize = 0;
        let mut has_digits = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            has_digits = true;
            count = count
                .saturating_mul(10)
                .saturating_add((bytes[i] - b'0') as usize)
                .min(MAX_STEP_REPEAT);
            i += 1;
        }
        if i < bytes.len() {
            let dir = bytes[i] as char;
            if is_speedwalk_dir(dir) {
                let repeat = if has_digits { count } else { 1 };
                for _ in 0..repeat {
                    steps.push(dir);
                }
            }
            i += 1;
        }
    }
    steps
}

/// Format a command definition for `#write` / `#writesession` (`FILES.c::prepare_for_write`).
pub fn prepare_for_write(
    tintin_char: char,
    command: &str,
    left: &str,
    right: &str,
    pr: &str,
) -> String {
    let mut out = format!("{tintin_char}{command} {{{left}}}");
    if !right.is_empty() {
        out.push_str(&format!(" {{{right}}}"));
    }
    if !pr.is_empty() {
        out.push_str(&format!(" {{{pr}}}"));
    }
    out.push('\n');
    out
}

/// Escape unbraced double quotes (`FILES.c::prepare_quotes`).
pub fn prepare_quotes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut nest = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            out.push(ch);
            if let Some(next_ch) = chars.next() {
                out.push(next_ch);
            }
        } else if ch == '"' && !nest {
            out.push('\\');
            out.push(ch);
        } else if ch == '{' {
            nest = true;
            out.push(ch);
        } else if ch == '}' {
            nest = false;
            out.push(ch);
        } else {
            out.push(ch);
        }
    }
    out
}
