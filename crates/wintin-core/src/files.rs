//! Command file reading (`#read`, `#readsrc`), writing (`#write`, `#writesession`),
//! tab completion dictionaries (`#tabread`, `#tabwrite`), and startup rc discovery
//! ported from `old-source/FILES.c`, `old-source/MAIN.C`, and `old-source/MISC.C`.

use crate::list::TinList;
use crate::parser_args::prepare_for_write;
use crate::session::CommonLists;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Read a tab-completion dictionary file (fixes `FILES.c:34` where `fopen("tab.txt", "r")`
/// ignored its `filename` parameter!).
pub fn read_tab_file(path: &Path) -> io::Result<Vec<String>> {
    let content = fs::read_to_string(path)?;
    Ok(content
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// Write a tab-completion dictionary file.
pub fn write_tab_file(path: &Path, words: &[String]) -> io::Result<()> {
    let mut out = String::new();
    for w in words {
        out.push_str(w);
        out.push('\n');
    }
    fs::write(path, out)
}

/// Discover default startup `tintinrc` command file matching `MAIN.C:217-237`.
pub fn find_default_rc_file(home: Option<&str>) -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("tintinrc."), PathBuf::from("tintinrc.txt")];
    if let Some(h) = home.filter(|s| !s.is_empty()) {
        candidates.push(Path::new(h).join("tintinrc."));
        candidates.push(Path::new(h).join("tintinrc.txt"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Discover default startup `tab.txt` file matching `MAIN.C:129-138`.
pub fn find_default_tab_file(home: Option<&str>) -> Option<PathBuf> {
    let local = PathBuf::from("tab.txt");
    if local.is_file() {
        return Some(local);
    }
    if let Some(h) = home.filter(|s| !s.is_empty()) {
        let p = Path::new(h).join("tab.txt");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Parse a multi-line braced SRC file (`FILES.c::readsrc_command`) into complete commands,
/// safely handling empty lines without reading `*(cptr - 1)` before buffer start.
pub fn parse_src_file_commands(content: &str) -> Result<(Option<char>, Vec<String>), (usize, usize)> {
    let mut commands = Vec::new();
    let mut first_char: Option<char> = None;
    let mut num_open: usize = 0;
    let mut num_close: usize = 0;
    let mut acc = String::new();
    let mut start_line = 1usize;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim_end_matches('\r');

        if first_char.is_none() {
            first_char = line.chars().next();
        }

        for ch in line.chars() {
            if ch == '{' {
                num_open += 1;
            } else if ch == '}' {
                num_close += 1;
            }
        }

        let trimmed = line.trim_matches(' ');
        if acc.len() + trimmed.len() > 65_536 {
            return Err((line_no, start_line));
        }

        acc.push_str(trimmed);

        if num_open == num_close && num_close > 1 {
            commands.push(std::mem::take(&mut acc));
            num_open = 0;
            num_close = 0;
            start_line = line_no + 1;
        }
    }

    if !acc.is_empty() && num_open == num_close {
        commands.push(acc);
    }

    Ok((first_char, commands))
}

/// Serialize lists for `#write` (all definitions) or `#writesession` (excluding common entries).
#[allow(clippy::too_many_arguments)]
pub fn format_command_file(
    tintin_char: char,
    aliases: &TinList,
    actions: &TinList,
    antisubs: &TinList,
    subs: &TinList,
    myvars: &TinList,
    highs: &TinList,
    pathdirs: &TinList,
    exclude_common: Option<&CommonLists>,
) -> String {
    let mut out = String::new();

    for n in aliases.iter() {
        if exclude_common.is_some_and(|c| c.aliases.search_exact(&n.left).is_some()) {
            continue;
        }
        out.push_str(&prepare_for_write(tintin_char, "alias", &n.left, &n.right, ""));
    }

    for n in actions.iter() {
        if exclude_common.is_some_and(|c| c.actions.search_exact(&n.left).is_some()) {
            continue;
        }
        out.push_str(&prepare_for_write(
            tintin_char,
            "action",
            &n.left,
            &n.right,
            &n.pr,
        ));
    }

    for n in antisubs.iter() {
        if exclude_common.is_some_and(|c| c.antisubs.search_exact(&n.left).is_some()) {
            continue;
        }
        let right = if exclude_common.is_some() { "" } else { &n.right };
        out.push_str(&prepare_for_write(
            tintin_char,
            "antisubstitute",
            &n.left,
            right,
            "",
        ));
    }

    for n in subs.iter() {
        if exclude_common.is_some_and(|c| c.subs.search_exact(&n.left).is_some()) {
            continue;
        }
        out.push_str(&prepare_for_write(
            tintin_char,
            "substitute",
            &n.left,
            &n.right,
            "",
        ));
    }

    for n in myvars.iter() {
        if exclude_common.is_some_and(|c| c.myvars.search_exact(&n.left).is_some()) {
            continue;
        }
        out.push_str(&prepare_for_write(
            tintin_char,
            "variable",
            &n.left,
            &n.right,
            "",
        ));
    }

    for n in highs.iter() {
        if exclude_common.is_some_and(|c| c.highs.search_exact(&n.left).is_some()) {
            continue;
        }
        // Note: in WinTin `highs` stores left=pattern, right=color, while `#highlight {color} {pattern}` reverses them.
        out.push_str(&prepare_for_write(
            tintin_char,
            "highlight",
            &n.right,
            &n.left,
            "",
        ));
    }

    if exclude_common.is_none() {
        for n in pathdirs.iter() {
            // Note: faithful to FILES.c (`left` = dir, `right` = reverse dir -> fixed argument order
            // so `#read` restores pathdir accurately!).
            out.push_str(&prepare_for_write(
                tintin_char,
                "pathdir",
                &n.left,
                &n.right,
                "",
            ));
        }
    }

    out
}

/// Serialize character-specific additions, overrides, and removals relative to an
/// inherited `Global + MUD` baseline so auto-saving a character's `.tin` script
/// preserves overrides without duplicating unchanged inherited definitions.
pub fn format_session_diff_file(
    tintin_char: char,
    current: &CommonLists,
    baseline: &CommonLists,
) -> String {
    let mut out = String::new();

    for n in current.aliases.iter() {
        let same = baseline
            .aliases
            .search_exact(&n.left)
            .is_some_and(|b| b.right == n.right);
        if !same {
            out.push_str(&prepare_for_write(tintin_char, "alias", &n.left, &n.right, ""));
        }
    }
    for b in baseline.aliases.iter() {
        if current.aliases.search_exact(&b.left).is_none() {
            out.push_str(&prepare_for_write(tintin_char, "unalias", &b.left, "", ""));
        }
    }

    for n in current.actions.iter() {
        let same = baseline
            .actions
            .search_exact(&n.left)
            .is_some_and(|b| b.right == n.right && b.pr == n.pr);
        if !same {
            out.push_str(&prepare_for_write(
                tintin_char,
                "action",
                &n.left,
                &n.right,
                &n.pr,
            ));
        }
    }
    for b in baseline.actions.iter() {
        if current.actions.search_exact(&b.left).is_none() {
            out.push_str(&prepare_for_write(tintin_char, "unaction", &b.left, "", ""));
        }
    }

    for n in current.antisubs.iter() {
        if baseline.antisubs.search_exact(&n.left).is_none() {
            out.push_str(&prepare_for_write(
                tintin_char,
                "antisubstitute",
                &n.left,
                "",
                "",
            ));
        }
    }
    for b in baseline.antisubs.iter() {
        if current.antisubs.search_exact(&b.left).is_none() {
            out.push_str(&prepare_for_write(
                tintin_char,
                "unantisubstitute",
                &b.left,
                "",
                "",
            ));
        }
    }

    for n in current.subs.iter() {
        let same = baseline
            .subs
            .search_exact(&n.left)
            .is_some_and(|b| b.right == n.right);
        if !same {
            out.push_str(&prepare_for_write(
                tintin_char,
                "substitute",
                &n.left,
                &n.right,
                "",
            ));
        }
    }
    for b in baseline.subs.iter() {
        if current.subs.search_exact(&b.left).is_none() {
            out.push_str(&prepare_for_write(
                tintin_char,
                "unsubstitute",
                &b.left,
                "",
                "",
            ));
        }
    }

    for n in current.myvars.iter() {
        let same = baseline
            .myvars
            .search_exact(&n.left)
            .is_some_and(|b| b.right == n.right);
        if !same {
            out.push_str(&prepare_for_write(
                tintin_char,
                "variable",
                &n.left,
                &n.right,
                "",
            ));
        }
    }
    for b in baseline.myvars.iter() {
        if current.myvars.search_exact(&b.left).is_none() {
            out.push_str(&prepare_for_write(
                tintin_char,
                "unvariable",
                &b.left,
                "",
                "",
            ));
        }
    }

    for n in current.highs.iter() {
        let same = baseline
            .highs
            .search_exact(&n.left)
            .is_some_and(|b| b.right == n.right);
        if !same {
            out.push_str(&prepare_for_write(
                tintin_char,
                "highlight",
                &n.right,
                &n.left,
                "",
            ));
        }
    }
    for b in baseline.highs.iter() {
        if current.highs.search_exact(&b.left).is_none() {
            out.push_str(&prepare_for_write(
                tintin_char,
                "unhighlight",
                &b.left,
                "",
                "",
            ));
        }
    }

    for n in current.pathdirs.iter() {
        let same = baseline
            .pathdirs
            .search_exact(&n.left)
            .is_some_and(|b| b.right == n.right);
        if !same {
            out.push_str(&prepare_for_write(
                tintin_char,
                "pathdir",
                &n.left,
                &n.right,
                "",
            ));
        }
    }

    out
}
