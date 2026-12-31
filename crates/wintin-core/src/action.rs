//! Trigger/action pattern matching and `%0..%9` / `%r` / `$0..$9` variable
//! substitution ported from `old-source/ACTION.c`.
//!
//! Optimized with literal-prefix `str::find` acceleration (eliminating O(N*M)
//! byte-by-byte scans) and zero-allocation fast paths when patterns contain no
//! variable placeholders.

use crate::config::{DEFAULT_CLOSE, DEFAULT_OPEN};
use std::borrow::Cow;

/// Captured match bindings for an action or alias invocation (`vars[0..10]` and `remvars`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionVars {
    pub vars: [String; 10],
    pub remvars: String,
}

/// Return the literal prefix of `mask` up to the first `%d` placeholder (or the full mask).
#[inline]
fn literal_segment(mask: &str) -> &str {
    let mb = mask.as_bytes();
    let mut i = 0usize;
    while i < mb.len() {
        if mb[i] == b'%' && i + 1 < mb.len() && mb[i + 1].is_ascii_digit() {
            return &mask[..i];
        }
        i += 1;
    }
    mask
}

/// Match a literal prefix of `mask` (up to the next `%0..%9` placeholder or end of mask)
/// against the beginning of `line`. Returns the byte length matched, or `None`.
/// Faithful port of `ACTION.c::match_a_string`.
#[inline]
pub fn match_a_string(line: &str, mask: &str) -> Option<usize> {
    let lit = literal_segment(mask);
    if line.starts_with(lit) {
        Some(lit.len())
    } else {
        None
    }
}

/// Test whether `line` matches `expanded_pattern` without mutating `ActionVars`,
/// returning captured byte slices on success.
pub fn test_action_pattern(
    line: &str,
    expanded_pattern: &str,
) -> Option<[Option<(usize, usize)>; 10]> {
    let mut captures = [None; 10];
    if check_a_action_inner(line, expanded_pattern, &mut captures) {
        Some(captures)
    } else {
        None
    }
}

/// Match `line` against an already-variable-substituted `pattern` containing
/// optional leading `^` anchor and `%0..%9` wildcards.
/// Updates `action_vars` in-place (preserving unmodified `%i` slots like original `ACTION.c`)
/// and sets `remvars` to the unmatched tail following the highest capture or matched literal.
pub fn check_one_action_with_pattern(
    line: &str,
    expanded_pattern: &str,
    raw_pattern: &str,
    action_vars: &mut ActionVars,
) -> bool {
    let Some(captures) = test_action_pattern(line, expanded_pattern) else {
        return false;
    };
    apply_captures(line, expanded_pattern, raw_pattern, &captures, action_vars);
    true
}

/// Populate `action_vars` from already-computed match capture slices.
pub fn apply_captures(
    line: &str,
    expanded_pattern: &str,
    raw_pattern: &str,
    captures: &[Option<(usize, usize)>; 10],
    action_vars: &mut ActionVars,
) {
    for (i, cap) in captures.iter().enumerate() {
        if let Some((start, end)) = *cap {
            action_vars.vars[i].clear();
            action_vars.vars[i].push_str(&line[start..end]);
        }
    }

    // Determine highest `%0..%9` referenced in raw_pattern for `%r` remainder (`ACTION.c`).
    let mut max_var: Option<usize> = None;
    let raw_bytes = raw_pattern.as_bytes();
    for idx in 0..raw_bytes.len().saturating_sub(1) {
        if raw_bytes[idx] == b'%' && raw_bytes[idx + 1].is_ascii_digit() {
            let d = (raw_bytes[idx + 1] - b'0') as usize;
            max_var = Some(max_var.map_or(d, |cur| cur.max(d)));
        }
    }

    action_vars.remvars.clear();
    if let Some(mv) = max_var {
        if let Some((_, end)) = captures[mv] {
            action_vars.remvars.push_str(&line[end..]);
        }
    } else {
        // Bug fix: search using `expanded_pattern` so patterns containing `$variables`
        // still set `%r` accurately.
        let needle = expanded_pattern.strip_prefix('^').unwrap_or(expanded_pattern);
        if let Some(pos) = line.find(needle) {
            action_vars.remvars.push_str(&line[pos + needle.len()..]);
        }
    }
}

fn check_a_action_inner(
    line: &str,
    pattern: &str,
    captures: &mut [Option<(usize, usize)>; 10],
) -> bool {
    let mut lpos = 0usize;
    let mut tpos = 0usize;
    let lb = line.as_bytes();
    let tb = pattern.as_bytes();

    let anchored = tb.first() == Some(&b'^');
    if anchored {
        tpos = 1;
        // Skip over initial ANSI color sequence at start of line, matching ACTION.c.
        if lb.get(lpos) == Some(&0x1b) {
            while lpos < lb.len() && lb[lpos] != b'm' {
                lpos += 1;
            }
            if lpos < lb.len() {
                lpos += 1;
            }
        }
        let lit = literal_segment(&pattern[tpos..]);
        if !line[lpos..].starts_with(lit) {
            return false;
        }
        lpos += lit.len();
        tpos += lit.len();
    } else {
        let lit = literal_segment(&pattern[tpos..]);
        if !lit.is_empty() {
            let Some(rel) = line[lpos..].find(lit) else {
                return false;
            };
            lpos += rel + lit.len();
            tpos += lit.len();
        }
    }

    while tpos < tb.len() {
        // Expect `%d` placeholder at `tpos`.
        if !(tb[tpos] == b'%' && tpos + 1 < tb.len() && tb[tpos + 1].is_ascii_digit()) {
            return false;
        }
        let var_idx = (tb[tpos + 1] - b'0') as usize;
        let next_tpos = tpos + 2;

        if next_tpos == tb.len() {
            captures[var_idx] = Some((lpos, lb.len()));
            return true;
        }

        let next_lit = literal_segment(&pattern[next_tpos..]);
        if next_lit.is_empty() {
            // Back-to-back placeholders like `%0%1`: `%0` captures empty string.
            captures[var_idx] = Some((lpos, lpos));
            tpos = next_tpos;
            continue;
        }

        let Some(rel) = line[lpos..].find(next_lit) else {
            return false;
        };
        let match_start = lpos + rel;
        captures[var_idx] = Some((lpos, match_start));
        lpos = match_start + next_lit.len();
        tpos = next_tpos + next_lit.len();
    }

    true
}

/// Zero-allocation fast path for `substitute_vars` when `arg` contains no `%`, `$`, or `\`.
pub fn substitute_vars_cow<'a>(arg: &'a str, action_vars: &ActionVars) -> Cow<'a, str> {
    if !arg
        .as_bytes()
        .iter()
        .any(|&b| b == b'%' || b == b'$' || b == b'\\')
    {
        Cow::Borrowed(arg)
    } else {
        Cow::Owned(substitute_vars(arg, action_vars))
    }
}

/// Substitute `%0..%9`, `%r`, and `$0..$9` (semicolon-stripped!) respecting brace
/// nesting depth (`%%0` inside `{...}`), faithfully porting `ACTION.c::substitute_vars`.
pub fn substitute_vars(arg: &str, action_vars: &ActionVars) -> String {
    if !arg
        .as_bytes()
        .iter()
        .any(|&b| b == b'%' || b == b'$' || b == b'\\')
    {
        return arg.to_string();
    }

    let mut out = String::with_capacity(arg.len() + 32);
    let bytes = arg.as_bytes();
    let mut i = 0usize;
    let mut nest: i32 = 0;

    while i < bytes.len() {
        if bytes[i] == b'%' {
            let mut num = 0usize;
            while i + num < bytes.len() && bytes[i + num] == b'%' {
                num += 1;
            }
            if i + num < bytes.len() && bytes[i + num].is_ascii_digit() && num as i32 == nest + 1 {
                let n = (bytes[i + num] - b'0') as usize;
                out.push_str(&action_vars.vars[n]);
                i += num + 1;
                continue;
            } else if i + num < bytes.len() && bytes[i + num] == b'r' && num as i32 == nest + 1 {
                out.push_str(&action_vars.remvars);
                i += num + 1;
                continue;
            } else {
                let end = (i + num).min(bytes.len());
                out.push_str(&arg[i..end]);
                i = end;
                continue;
            }
        }

        if bytes[i] == b'$' {
            let mut num = 0usize;
            while i + num < bytes.len() && bytes[i + num] == b'$' {
                num += 1;
            }
            if i + num < bytes.len() && bytes[i + num].is_ascii_digit() && num as i32 == nest + 1 {
                let n = (bytes[i + num] - b'0') as usize;
                for ch in action_vars.vars[n].chars() {
                    if ch != ';' {
                        out.push(ch);
                    }
                }
                i += num + 1;
                continue;
            } else {
                out.push_str(&arg[i..i + num]);
                i += num;
                continue;
            }
        } else if bytes[i] == DEFAULT_OPEN as u8 {
            nest += 1;
            out.push(DEFAULT_OPEN);
            i += 1;
        } else if bytes[i] == DEFAULT_CLOSE as u8 {
            nest -= 1;
            out.push(DEFAULT_CLOSE);
            i += 1;
        } else if bytes[i] == b'\\' && nest == 0 {
            let start = i;
            while i < bytes.len() && bytes[i] == b'\\' {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'%' {
                out.push_str(&arg[start..i - 1]);
                out.push('%');
                i += 1;
                if i < bytes.len() {
                    let ch = arg[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            } else {
                out.push_str(&arg[start..i]);
            }
        } else {
            let ch = arg[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

/// Bind alias positional arguments `%0..%9` and `%r` with `{grouped}` support
/// matching `PARSE.C::parse_input`.
pub fn bind_alias_args(alias_body: &str, raw_arg: &str, action_vars: &mut ActionVars) {
    action_vars.vars[0].clear();
    action_vars.vars[0].push_str(raw_arg);
    for i in 1..10 {
        action_vars.vars[i].clear();
    }
    action_vars.remvars.clear();

    let mut max_var: i32 = -1;
    let body_bytes = alias_body.as_bytes();
    for idx in 0..body_bytes.len().saturating_sub(1) {
        if body_bytes[idx] == b'%' && body_bytes[idx + 1].is_ascii_digit() {
            let d = (body_bytes[idx + 1] - b'0') as i32;
            if d > max_var {
                max_var = d;
            }
        }
    }

    let mut rest = raw_arg;
    for i in 1..10 {
        rest = rest.trim_start_matches(' ');
        let (end_char, slice) = if let Some(after_brace) = rest.strip_prefix('{') {
            ('}', after_brace)
        } else {
            (' ', rest)
        };

        let end_pos = slice.find(end_char).unwrap_or(slice.len());
        action_vars.vars[i].push_str(&slice[..end_pos]);

        if i as i32 == max_var + 1 {
            action_vars.remvars.push_str(slice);
        }

        rest = if end_pos < slice.len() {
            &slice[end_pos + end_char.len_utf8()..]
        } else {
            ""
        };
    }
}
