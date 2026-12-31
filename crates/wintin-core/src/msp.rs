//! MUD Sound Protocol (`!!SOUND(...)`, `!!MUSIC(...)`) parser and safe sound
//! path resolver ported from `old-source/sound.c`.
//!
//! Security hardening compared to original `sound.c`:
//! - Strictly confines resolved filenames inside `msp_dir`, blocking path traversal
//!   (`..`), drive letters, UNC paths, and absolute paths from untrusted MUD servers.
//! - Fixes the original uninitialized `buf` bug in `play_msp_effect` (`prefix_dir(buf)`
//!   instead of `prefix_dir(fbuf)`) and `_access(fname, 4)` uninitialized check.
//! - Never auto-executes or downloads arbitrary remote URLs without explicit user action.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Parsed MSP effect parameters corresponding to `struct effect` in `sound.h`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MspEffect {
    pub kind: MspKind,
    pub fname: String,
    pub vol: u8,
    pub repeats: i32,
    pub priority: i32,
    pub cont: i32,
    pub sound_type: String,
    pub url: String,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MspKind {
    Sound,
    Music,
}

/// Action emitted by the MSP processor for the host/GUI audio subsystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MspAction {
    Play {
        kind: MspKind,
        path: PathBuf,
        volume: u8,
        repeats: i32,
    },
    Stop {
        kind: MspKind,
    },
    MissingFile {
        kind: MspKind,
        requested: String,
        url: String,
    },
    DebugEcho(String),
}

#[derive(Debug, Clone, Default)]
pub struct MspState {
    pub curr_sound: Option<MspEffect>,
    pub curr_music: Option<MspEffect>,
}

/// Parse an MSP trigger command string such as `!!SOUND(sword.wav V=80 P=60 L=1)`.
pub fn parse_msp_command(cmd: &str) -> Option<MspEffect> {
    let kind = if cmd.starts_with("!!SOUND(") {
        MspKind::Sound
    } else if cmd.starts_with("!!MUSIC(") {
        MspKind::Music
    } else {
        return None;
    };

    let open = cmd.find('(')?;
    let close = cmd[open + 1..].find(')')? + open + 1;
    let body = cmd[open + 1..close].trim();
    if body.is_empty() {
        return None;
    }

    let mut parts = body.split_whitespace();
    let fname = parts.next()?.to_string();

    let mut eff = MspEffect {
        kind,
        fname,
        vol: 100,
        repeats: 1,
        priority: 50,
        cont: 0,
        sound_type: String::new(),
        url: String::new(),
        active: false,
    };

    for token in parts {
        if let Some((k, v)) = token.split_once('=') {
            match k.to_ascii_uppercase().as_str() {
                "V" => {
                    if let Ok(n) = v.parse::<i32>() {
                        eff.vol = n.clamp(0, 100) as u8;
                    }
                }
                "P" => {
                    if let Ok(n) = v.parse::<i32>() {
                        eff.priority = n;
                    }
                }
                "L" => {
                    if let Ok(n) = v.parse::<i32>() {
                        eff.repeats = n;
                    }
                }
                "C" => {
                    if let Ok(n) = v.parse::<i32>() {
                        eff.cont = n;
                    }
                }
                "T" => eff.sound_type = v.to_string(),
                "U" => eff.url = v.to_string(),
                _ => {}
            }
        }
    }

    Some(eff)
}

/// Extract and process MSP commands in a line, stripping them from `line`
/// (faithful port of `sound.c::process_msp`).
pub fn process_msp_line(
    line: &mut String,
    state: &mut MspState,
    require_newline: bool,
    echo: bool,
    msp_dir: &str,
) -> Vec<MspAction> {
    let mut actions = Vec::new();

    loop {
        let sound_pos = line.find("!!SOUND(");
        let music_pos = line.find("!!MUSIC(");
        let start = match (sound_pos, music_pos) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };

        if require_newline && start != 0 {
            break;
        }

        let Some(rel_end) = line[start..].find(')') else {
            break;
        };
        let end = start + rel_end + 1;
        let cmd = line[start..end].to_string();
        line.replace_range(start..end, "");

        if echo {
            actions.push(MspAction::DebugEcho(cmd.clone()));
        }

        if let Some(mut eff) = parse_msp_command(&cmd) {
            if eff.fname.eq_ignore_ascii_case("Off") {
                match eff.kind {
                    MspKind::Sound => state.curr_sound = None,
                    MspKind::Music => state.curr_music = None,
                }
                actions.push(MspAction::Stop { kind: eff.kind });
                continue;
            }

            let slot = match eff.kind {
                MspKind::Sound => &mut state.curr_sound,
                MspKind::Music => &mut state.curr_music,
            };

            if let Some(active) = slot {
                if active.active && eff.priority <= active.priority {
                    continue;
                }
            }

            if let Some(path) = resolve_safe_sound_path(msp_dir, &eff.fname) {
                eff.active = true;
                let repeats = eff.repeats;
                let vol = eff.vol;
                let kind = eff.kind;
                *slot = Some(eff);
                actions.push(MspAction::Play {
                    kind,
                    path,
                    volume: vol,
                    repeats,
                });
            } else {
                actions.push(MspAction::MissingFile {
                    kind: eff.kind,
                    requested: eff.fname,
                    url: eff.url,
                });
            }
        }
    }

    actions
}

/// Safely resolve a requested MSP sound filename inside `msp_dir`.
/// Rejects path traversal (`..`), absolute paths, Windows prefixes/UNC paths,
/// and NUL bytes. Supports exact match or safe glob-stem matching inside `msp_dir`.
pub fn resolve_safe_sound_path(msp_dir: &str, requested: &str) -> Option<PathBuf> {
    if requested.is_empty() || requested.contains('\0') {
        return None;
    }

    let normalized = requested.replace('\\', "/");
    let rel = Path::new(&normalized);
    if rel.is_absolute() {
        return None;
    }

    let mut clean_rel = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.contains(':') || s.starts_with('.') {
                    return None;
                }
                clean_rel.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }

    if clean_rel.as_os_str().is_empty() {
        return None;
    }

    let base = if msp_dir.is_empty() {
        PathBuf::from(".")
    } else {
        PathBuf::from(msp_dir)
    };

    let candidate = base.join(&clean_rel);
    if candidate.is_file() {
        return Some(candidate);
    }

    // If no extension specified (or wildcard `*`), search matching files in target subdir.
    let parent = candidate.parent()?;
    let file_pattern = clean_rel.file_name()?.to_string_lossy();
    let pattern = if file_pattern.contains('.') {
        file_pattern.to_string()
    } else {
        format!("{file_pattern}.*")
    };

    let entries = std::fs::read_dir(parent).ok()?;
    let mut matches: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| crate::glob::glob_match(&pattern, name))
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}
