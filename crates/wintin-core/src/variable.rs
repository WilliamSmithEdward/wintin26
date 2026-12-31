//! Variable substitution and list-variable helpers ported from
//! `old-source/VARIABLE.c`.
//!
//! Fixes original C bugs:
//! - `popflag` was never reset to 0 between multiple `$var` occurrences in one string.
//! - `varname[20]` fixed stack buffer overflow on long variable names.
//! - `nowsp` underflow on empty strings (`buf[strlen(p)-1]`).

use crate::config::{DEFAULT_CLOSE, DEFAULT_OPEN};
use crate::list::TinList;
use std::borrow::Cow;

/// Trim leading and trailing ASCII spaces (`VARIABLE.c::nowsp`).
pub fn trim_spaces(s: &str) -> &str {
    s.trim_matches(' ')
}

/// Extract the first comma-separated list element from `s` (`VARIABLE.c::element`).
pub fn first_list_element(s: &str) -> &str {
    let s = s.strip_prefix(',').unwrap_or(s);
    let s = s.trim_start_matches(' ');
    let end = s.find(',').unwrap_or(s.len());
    s[..end].trim_end_matches(' ')
}

/// Split a WinTin comma-separated list variable into trimmed elements.
pub fn split_list_elements(s: &str) -> Vec<String> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    s.split(',')
        .map(|part| part.trim_matches(' ').to_string())
        .collect()
}

/// Pop the last element from a comma-separated list variable (`$@var`).
pub fn pop_list_element(value: &mut String) -> String {
    if let Some(comma_pos) = value.rfind(',') {
        let popped = value[comma_pos + 1..].trim_start_matches(' ').to_string();
        value.truncate(comma_pos);
        popped
    } else {
        let popped = value.clone();
        value.clear();
        popped
    }
}

/// Zero-allocation fast path when `input` contains no `$` bytes.
pub fn substitute_myvars_cow<'a>(
    input: &'a str,
    myvars: &mut TinList,
    elapsed_secs: u64,
) -> Cow<'a, str> {
    if !input.as_bytes().contains(&b'$') {
        Cow::Borrowed(input)
    } else {
        Cow::Owned(substitute_myvars(input, myvars, elapsed_secs))
    }
}

/// Substitute `$var`, `$@var` (pop), and `$time` respecting brace nesting depth
/// (`$$var` inside `{...}`) and `\$` escaping. Faithful port of
/// `VARIABLE.c::substitute_myvars`.
pub fn substitute_myvars(
    input: &str,
    myvars: &mut TinList,
    elapsed_secs: u64,
) -> String {
    if !input.as_bytes().contains(&b'$') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len() + 32);
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut nest: i32 = 0;

    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut counter = 0usize;
            while i + counter < bytes.len() && bytes[i + counter] == b'$' {
                counter += 1;
            }

            let pop_flag = i + counter < bytes.len() && bytes[i + counter] == b'@';
            let pop_offset = usize::from(pop_flag);

            let name_start = i + counter + pop_offset;
            let mut alpha_len = 0usize;
            while name_start + alpha_len < bytes.len()
                && bytes[name_start + alpha_len].is_ascii_alphabetic()
            {
                alpha_len += 1;
            }

            // Also check extended identifier `[a-zA-Z][a-zA-Z0-9_]*` if defined,
            // falling back to classic `[a-zA-Z]+` for 100% TinTin++ compatibility!
            let mut ext_len = alpha_len;
            if alpha_len > 0 {
                while name_start + ext_len < bytes.len()
                    && (bytes[name_start + ext_len].is_ascii_alphanumeric()
                        || bytes[name_start + ext_len] == b'_')
                {
                    ext_len += 1;
                }
            }

            let is_positional_digit = !pop_flag
                && alpha_len == 0
                && name_start < bytes.len()
                && bytes[name_start].is_ascii_digit();

            if counter as i32 == nest + 1 && !is_positional_digit && alpha_len > 0 {
                let ext_name = &input[name_start..name_start + ext_len];
                let alpha_name = &input[name_start..name_start + alpha_len];

                let matched_len = if ext_len > alpha_len && myvars.search_exact(ext_name).is_some()
                {
                    Some(ext_len)
                } else if myvars.search_exact(alpha_name).is_some() {
                    Some(alpha_len)
                } else {
                    None
                };

                if let Some(used_len) = matched_len {
                    let varname = &input[name_start..name_start + used_len];
                    if let Some(node) = myvars.search_exact_mut(varname) {
                        if pop_flag {
                            let popped = pop_list_element(&mut node.right);
                            out.push_str(&popped);
                        } else {
                            out.push_str(&node.right);
                        }
                        i = name_start + used_len;
                        continue;
                    }
                } else if !pop_flag && alpha_name == "time" {
                    out.push_str(&elapsed_secs.to_string());
                    i = name_start + alpha_len;
                    continue;
                }
            }

            // Unmatched variable or nested `$$var`: copy literally.
            let literal_end = i + counter + pop_offset + alpha_len;
            out.push_str(&input[i..literal_end]);
            i = literal_end;
        } else if bytes[i] == DEFAULT_OPEN as u8 {
            nest += 1;
            out.push(DEFAULT_OPEN);
            i += 1;
        } else if bytes[i] == DEFAULT_CLOSE as u8 {
            nest -= 1;
            out.push(DEFAULT_CLOSE);
            i += 1;
        } else if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'$' && nest == 0 {
            out.push('$');
            i += 2;
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    out
}

/// Remove the first occurrence of `target` from a comma-separated list string
/// (`VARIABLE.c::remove_command`).
pub fn remove_list_element(list_value: &str, target: &str) -> String {
    let target = trim_spaces(target);
    let mut elements = split_list_elements(list_value);
    if let Some(pos) = elements.iter().position(|e| e == target) {
        elements.remove(pos);
    }
    elements.join(", ")
}

/// Execute `#select` lookup modes (`found`, `missing`, `prev`, `next`).
/// Returns `Ok(Some(selected))` if the action body should run with `%0 = selected`,
/// `Ok(None)` if condition wasn't met (do not run), or `Err(())` for invalid mode syntax.
pub fn select_list_element(
    list_value: &str,
    mode: &str,
    place: &str,
) -> Result<Option<String>, ()> {
    let elements = split_list_elements(list_value);
    let found_idx = elements.iter().position(|e| e == place);

    match mode {
        "missing" => {
            if found_idx.is_none() {
                Ok(Some(place.to_string()))
            } else {
                Ok(None)
            }
        }
        "found" => Ok(found_idx.map(|_| place.to_string())),
        "prev" => {
            let Some(idx) = found_idx else {
                return Ok(None);
            };
            if elements.is_empty() {
                return Ok(None);
            }
            let prev_idx = if idx == 0 { elements.len() - 1 } else { idx - 1 };
            Ok(Some(elements[prev_idx].clone()))
        }
        "next" => {
            let Some(idx) = found_idx else {
                return Ok(None);
            };
            if elements.is_empty() {
                return Ok(None);
            }
            let next_idx = (idx + 1) % elements.len();
            Ok(Some(elements[next_idx].clone()))
        }
        _ => Err(()),
    }
}
