//! Glob matching ported from `old-source/GLOB.c`.
//!
//! Recognizes only `*` (zero or more characters) and `\` (escape next character)
//! as special characters, matching Spencer Sun's TinTin++ glob semantics while
//! running in polynomial O(n * m) worst-case time without exponential backtracking.

/// Returns `true` if `text` matches `pattern` using WinTin's glob rules
/// (`*` matches any sequence of characters; `\` escapes the next character).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();

    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && pat[pi] == '*' {
            // Collapse consecutive '*' wildcards.
            while pi < pat.len() && pat[pi] == '*' {
                pi += 1;
            }
            star_pi = Some(pi);
            star_ti = ti;
        } else if pi < pat.len() && pat[pi] == '\\' {
            let expected = if pi + 1 < pat.len() {
                pat[pi + 1]
            } else {
                '\\'
            };
            if txt[ti] == expected {
                pi = if pi + 1 < pat.len() { pi + 2 } else { pi + 1 };
                ti += 1;
            } else if let Some(sp) = star_pi {
                star_ti += 1;
                ti = star_ti;
                pi = sp;
            } else {
                return false;
            }
        } else if pi < pat.len() && pat[pi] == txt[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            star_ti += 1;
            ti = star_ti;
            pi = sp;
        } else {
            return false;
        }
    }

    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }

    pi == pat.len()
}

/// Returns `true` if `s1` is a prefix/abbreviation of `s2` (faithful port of
/// `UTILS.c::is_abrev`). Empty `s1` returns `false` to prevent accidental
/// matches on empty command tokens.
pub fn is_abrev(s1: &str, s2: &str) -> bool {
    !s1.is_empty() && s2.starts_with(s1)
}
