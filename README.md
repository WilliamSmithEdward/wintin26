# WinTin26

A faithful, memory-safe Rust port of **WinTin 95 v1.80** (originally created by **William Lees**, http://wintin.org/, based on the public-domain **TinTin++ v1.64**), paired with a modernized 2026 GPU-accelerated desktop GUI built with `egui` and `eframe`.

## Credits and Legal Notice

- **Original WinTin 95 Author**: **William Lees** (http://wintin.org/, `william@wintin.org`), Portions Copyright (c) William Lees 1996-2002.
- **Original TinTin / TinTin++ Authors** (public domain, v1.64): Peter Unold, Bill Reiss, David A. Wagner, Joann Ellsworth, Jeremy C. Jack, and L. Kahn.
- **License & Non-Commercial Terms**: In respect of William Lees's original WinTin 95 legal notice (http://wintin.org/winhlp.htm#_legal), WinTin26 is distributed for **personal, non-commercial use** on the same basis and may not be exploited for profit or distributed for a charge without written agreement from William Lees. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for full terms.
- Original WinTin 95 source and binary archives are **not** redistributed in this repository; this repository contains only the Rust port and modernized GUI.

## Workspace Structure

- `crates/wintin-core`: Pure, zero-unsafe Rust implementation of the WinTin / TinTin++ MUD engine, parser, scripting runtime, Telnet IAC codec, ANSI SGR state machine, bounded scrollback buffer, linear-time (ReDoS-safe) Thompson NFA regex/delta search engine, MSP sound parser, BPP Smart Client parser, and `#winmap` recorder.
- `crates/wintin-gui`: Modern 2026 desktop client (`wintin26`) staying faithful to WinTin in spirit with a single matte-charcoal UI, high-DPI GPU text rendering, a collapsible Profiles sidebar (`Ctrl+B`) and unified `Global -> MUD -> Character` Profiles modal (`Ctrl+K`) with per-character `<mud>_<character>.tin` script auto-save and conflict detection, tab reordering, recursive 5-way drag-compass splitting/stacking, tear-off and drag-to-dock native OS session windows matching active tab geometry, virtualized bottom-anchored scrollback with single-line ellipsis overflow (`...`), smooth multi-line selection, and live search, Windows UIA automation support with coalesced command submission, incremental delta reads, regex search, and a sticky `#panel` comms ring buffer ([AgentUse.md](AgentUse.md)), and automated headless GUI and latency verification.

## Security Hardening vs. Legacy WinTin 95

- No unsafe C string buffers, stack overflows, or use-after-free bugs.
- `#system` shell execution and `popen` are omitted.
- External untrusted COM servers (`Mapper.exe`, `COleObjectFactory::UpdateRegistryAll`) are never invoked; `#winmap` events are recorded safely in-memory.
- MSP sound triggers (`!!SOUND(...)` / `!!MUSIC(...)`) strictly confine file resolution inside the configured sound directory, blocking `..` traversal, drive prefixes, UNC paths, and automatic remote URL downloads.
- Recursive `#alias` / `#action` loops and speedwalk repeat counts are bounded safely against runaway execution.

## Notable Legacy Bugs Found and Fixed

1. **Telnet `IAC IAC` infinite loop & option-0 truncation (`NET.C`)**: Replaced with a streaming state machine that handles escaped `0xFF 0xFF`, split packets across TCP reads, subnegotiations (`TTYPE`, `NAWS`), server `WILL ECHO` password masking, and exact byte lengths.
2. **Near-black ANSI backgrounds (`telnevw.cpp`)**: Original code passed `RGB(1, 0, 0)` instead of full RGB channel values for ANSI SGR 40-47. Fixed with full theme-aware 16-color, 256-color, and 24-bit TrueColor rendering.
3. **Broken `ColorState::FormatAnsi` (`colorstate.cpp`)**: Discarded `CString::Left(...)` return value, emitting trailing semicolons before `m`.
4. **Unsigned underflow in `CScreenBuffer::DisposeLines` (`SCRBUF.CPP`)**: Replaced with a bounded `VecDeque` ring buffer (`200,000` lines default) and O(1) eviction.
5. **Highlight precedence & missing `grey` color (`highligh.c`)**: Fixed `p && qx == NULL || p < qx`, added `grey` / `b grey`, and prevented `^`-anchored highlights from matching mid-line after earlier matches.
6. **Variable & capture bugs (`VARIABLE.c`)**: Fixed leaked `popflag` across multiple `$var` substitutions, `#capture` deleting from `myvars` instead of `captures`, `#match` crashing with no active session, and added `$var_name` support while preserving TinTin++ compatibility.
7. **Expression evaluator bugs (`IVARS.c`)**: Fixed operator associativity (`10 - 3 - 2`, `12 / 3 * 2`), compound string comparisons (`[a]=[b] || [c]=[c]`), and `[a]!=[b]`.
8. **MSP uninitialized buffer bugs (`sound.c`)**: Fixed `prefix_dir(buf)` and `_access(fname, 4)` operating on uninitialized stack buffers and independent sound vs. music priority tracking.
9. **BPP Smart Client bugs (`packet.cpp`, `MAIN.C`, `ENHSTR.CPP`)**: Fixed `for(i = 0; i < iMax; i--)` infinite loop, wrong popup command index, `CEnhString::Replace` infinite loop, and `#bpp` disabling normal line processing.
10. **Macro key loop & `#tabread` bugs (`telnevw.cpp`, `FILES.c`)**: Fixed `VK_*` macro aliases being shadowed by default key handlers and `#tabread` ignoring its filename argument.

## Building & Running

```powershell
# Run all unit, integration, regression, and GUI tests
cargo test --workspace

# Launch the desktop client
cargo run --release -p wintin-gui

# Launch with a startup command file (or '-' to skip loading saved profile)
cargo run --release -p wintin-gui -- mymud.tin
```

## Quick Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+B` | Toggle Profiles Sidebar |
| `Ctrl+K` | Open Profiles Modal (`Global -> MUD -> Character`) |
| `Ctrl+F` | Find in Scrollback |
| `Ctrl+C` / `Ctrl+V` | Copy Selection / Paste |
| `Ctrl+A` | Select All Scrollback |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom Terminal Font Size |
| `Up` / `Down` | Smart Prefix-Filtered Command History |
| `Tab` | Tab-Complete / Cycle Candidates |
| `Shift+Enter` | Insert Newline (Multi-Line Batch) |
| `Numpad 8 / 2 / 4 / 6 / + / -` | Default Global Movement (`north`, `south`, `west`, `east`, `down`, `up`) |
| `F1` - `F12`, `PgUp` / `PgDn` | Trigger `VK_*` Aliases (or Page Scroll when unbound) |
| Drag Tab / Popout Window | Reorder Tabs, Stack (`Center`), 4-way Split (`Left`/`Right`/`Top`/`Bottom`), Tear Off, or Drag Back to Dock (`Esc` cancels) |
| Middle-Click Tab | Close / Disconnect Tab |
| Right-Click Popout Surface | Copy, Select All, Find, Clear Output, or `Make same size as main window` |
