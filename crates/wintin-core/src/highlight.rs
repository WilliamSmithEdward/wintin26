//! Highlight validation, ANSI sequence emission, and line highlighting
//! ported from `old-source/highligh.c`.
//!
//! Fixes two classic WinTin C bugs:
//! 1. `find_earliest_highlight` operator precedence bug `p && qx == NULL || p < qx`.
//! 2. `grey` / `b grey` accepted by `is_high_arg` yet omitted in `add_codes`.

use crate::action::{
    apply_captures, substitute_vars_cow, test_action_pattern, ActionVars,
};
use crate::ansi::strip_ansi_cow;
use crate::glob::is_abrev;
use crate::list::{ListNode, TinList};
use std::borrow::Cow;

const VALID_HIGHLIGHT_NAMES: &[&str] = &[
    "red",
    "blue",
    "cyan",
    "green",
    "yellow",
    "magenta",
    "white",
    "grey",
    "black",
    "brown",
    "charcoal",
    "light red",
    "light blue",
    "light cyan",
    "light magenta",
    "light green",
    "b red",
    "b blue",
    "b cyan",
    "b green",
    "b yellow",
    "b magenta",
    "b white",
    "b grey",
    "b black",
    "b brown",
    "b charcoal",
    "b light red",
    "b light blue",
    "b light cyan",
    "b light magenta",
    "b light green",
];

/// Validate a single highlight color/effect token (`highligh.c::is_high_arg`).
pub fn is_high_arg(token: &str) -> bool {
    let s = token.trim();
    if s.is_empty() {
        return false;
    }
    if VALID_HIGHLIGHT_NAMES.iter().any(|name| is_abrev(s, name)) {
        return true;
    }
    if s.as_bytes()[0].is_ascii_digit() {
        if let Ok(code) = s.parse::<i32>() {
            return (1..=32).contains(&code) || (50..=69).contains(&code);
        }
    }
    false
}

/// Validate a comma-separated highlight specification (e.g. `"yellow, b blue"` or `"51"`).
pub fn is_valid_highlight_spec(spec: &str) -> bool {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.split(',').all(is_high_arg)
}

/// Wrap `text` with ANSI SGR highlight codes and WinTin's `\x1b[99m` revert marker
/// (`highligh.c::add_codes`).
pub fn add_codes(text: &str, htype: &str) -> String {
    let mut out = String::with_capacity(text.len() + 24);
    out.push_str("\x1b[");

    for raw_part in htype.split(',') {
        let s = raw_part.trim();
        let code: i32 = if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            s.parse::<i32>().map(|v| v - 1).unwrap_or(-1)
        } else {
            -1
        };

        if is_abrev(s, "black") || code == 0 {
            out.push_str(";30");
        } else if is_abrev(s, "red") || code == 1 {
            out.push_str(";31");
        } else if is_abrev(s, "green") || code == 2 {
            out.push_str(";32");
        } else if is_abrev(s, "brown") || code == 3 {
            out.push_str(";33");
        } else if is_abrev(s, "blue") || code == 4 {
            out.push_str(";34");
        } else if is_abrev(s, "magenta") || code == 5 {
            out.push_str(";35");
        } else if is_abrev(s, "cyan") || code == 6 {
            out.push_str(";36");
        } else if is_abrev(s, "grey") || code == 7 {
            out.push_str(";37");
        } else if is_abrev(s, "charcoal") || code == 8 {
            out.push_str(";30;2");
        } else if is_abrev(s, "light red") || code == 9 {
            out.push_str(";31;2");
        } else if is_abrev(s, "light green") || code == 10 {
            out.push_str(";32;2");
        } else if is_abrev(s, "yellow") || code == 11 {
            out.push_str(";33;2");
        } else if is_abrev(s, "light blue") || code == 12 {
            out.push_str(";34;2");
        } else if is_abrev(s, "light magenta") || code == 13 {
            out.push_str(";35;2");
        } else if is_abrev(s, "light cyan") || code == 14 {
            out.push_str(";36;2");
        } else if is_abrev(s, "white") || code == 15 {
            out.push_str(";37;2");
        } else if is_abrev(s, "b black") || code == 16 {
            out.push_str(";40");
        } else if is_abrev(s, "b red") || code == 17 {
            out.push_str(";41");
        } else if is_abrev(s, "b green") || code == 18 {
            out.push_str(";42");
        } else if is_abrev(s, "b brown") || code == 19 {
            out.push_str(";43");
        } else if is_abrev(s, "b blue") || code == 20 {
            out.push_str(";44");
        } else if is_abrev(s, "b magenta") || code == 21 {
            out.push_str(";45");
        } else if is_abrev(s, "b cyan") || code == 22 {
            out.push_str(";46");
        } else if is_abrev(s, "b grey") || code == 23 {
            out.push_str(";47");
        } else if is_abrev(s, "b charcoal") || code == 24 {
            out.push_str(";40;2");
        } else if is_abrev(s, "b light red") || code == 25 {
            out.push_str(";41;2");
        } else if is_abrev(s, "b light green") || code == 26 {
            out.push_str(";42;2");
        } else if is_abrev(s, "b yellow") || code == 27 {
            out.push_str(";43;2");
        } else if is_abrev(s, "b light blue") || code == 28 {
            out.push_str(";44;2");
        } else if is_abrev(s, "b light magenta") || code == 29 {
            out.push_str(";45;2");
        } else if is_abrev(s, "b light cyan") || code == 30 {
            out.push_str(";46;2");
        } else if is_abrev(s, "b white") || code == 31 {
            out.push_str(";47;2");
        } else if (49..=68).contains(&code) {
            out.push_str(&(code + 1).to_string());
        }
    }

    out.push('m');
    out.push_str(text);
    out.push_str("\x1b[99m");
    out
}

/// Apply all matching highlights from `highs` onto `line` left-to-right without
/// overlapping (`highligh.c::do_one_high`).
/// `expand_vars` expands session `$variables` inside highlight patterns.
pub fn apply_highlights<F>(
    line: &mut String,
    highs: &TinList,
    action_vars: &mut ActionVars,
    mut expand_vars: F,
) where
    F: for<'a> FnMut(&'a str) -> Cow<'a, str>,
{
    if highs.is_empty() || line.is_empty() {
        return;
    }

    let mut check_from = 0usize;
    let mut fired = false;
    let mut iterations = 0usize;

    while check_from < line.len() && iterations < 128 {
        iterations += 1;
        let slice = &line[check_from..];
        let mut earliest: Option<(usize, &ListNode, [Option<(usize, usize)>; 10], String)> = None;

        for node in highs.iter() {
            // Bug fix: `^`-anchored highlights only apply at the actual start of the line (`check_from == 0`).
            if check_from > 0 && node.left.starts_with('^') {
                continue;
            }
            let expanded = expand_vars(&node.left);
            if check_from > 0 && expanded.starts_with('^') {
                continue;
            }

            // Fast zero-allocation test before allocating or cloning ActionVars!
            let Some(captures) = test_action_pattern(slice, &expanded) else {
                continue;
            };

            let pat = node.left.strip_prefix('^').unwrap_or(&node.left);
            let matched_text = if !pat.contains('%') && !pat.contains('$') && !pat.contains('\\') {
                pat.to_string()
            } else {
                let mut probe_vars = action_vars.clone();
                apply_captures(slice, &expanded, &node.left, &captures, &mut probe_vars);
                let stage1 = substitute_vars_cow(pat, &probe_vars);
                expand_vars(&stage1).into_owned()
            };

            if matched_text.is_empty() {
                continue;
            }
            if let Some(rel_pos) = slice.find(&matched_text) {
                let is_better = match &earliest {
                    None => true,
                    Some((best_pos, _, _, _)) => rel_pos < *best_pos,
                };
                if is_better {
                    earliest = Some((rel_pos, node, captures, matched_text));
                    if rel_pos == 0 {
                        // Cannot find an earlier match than offset 0.
                        break;
                    }
                }
            }
        }

        let Some((rel_pos, node, captures, matched_text)) = earliest else {
            break;
        };

        // Re-bind action_vars to the winning highlight match.
        let expanded = expand_vars(&node.left);
        apply_captures(slice, &expanded, &node.left, &captures, action_vars);

        let abs_start = check_from + rel_pos;
        let abs_end = abs_start + matched_text.len();
        let clean_match = strip_ansi_cow(&matched_text);
        let highlighted = add_codes(&clean_match, &node.right);

        let mut next_line = String::with_capacity(line.len() + highlighted.len());
        next_line.push_str(&line[..abs_start]);
        next_line.push_str(&highlighted);
        let new_check_from = next_line.len();
        next_line.push_str(&line[abs_end..]);

        *line = next_line;
        check_from = new_check_from;
        fired = true;
    }

    // Preserve trailing CRLF at end of line if highlight wrapped across line break (`highligh.c`).
    if fired && (line.contains('\r') || line.contains('\n')) {
        let stripped: String = line.chars().filter(|&c| c != '\r' && c != '\n').collect();
        *line = format!("{stripped}\r\n");
    }
}
