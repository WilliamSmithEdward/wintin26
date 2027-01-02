# WinTin26 Repository Engineering Guidelines

## Cubit / UIA Automation First

When developing or modifying any GUI feature in WinTin26, always keep Cubit's ability to interface with WinTin26 over Windows UI Automation (AccessKit) as fast, efficient, and accurate as possible:

- Preserve deterministic, session-scoped AccessKit labels and stable `AutomationId`s (`WinTin26.<Control>.<name>`) on every interactive and telemetry control (`Command input (<name>)`, `Send`, `Session status (<name>)`, `Terminal output (<name>)`, `Output tail lines (<name>)`, `Panel output (<name>)`), and never skip emitting them during transient layout/minimization frames.
- Keep all three UIA command submission paths working without requiring window focus: `ValuePattern.SetValue` with trailing `\n`/`\r\n`, `SetValue` + `Invoke` on `Send`, and `SetValue` + `Enter`.
- Keep detached per-session OS windows (`<Mud Name > Character Name>` / `<name>`) strictly isolated: input and output for a detached session must never steal focus from or mutate `active_session` in another window.
- Expose structured plain-text state and recent output via read-only AccessKit values whenever adding new stateful UI features (avoid forcing agents to OCR screenshots).
- Update `AgentUse.md` whenever UIA node names, status fields, or window conventions change, and cover UIA paths with `egui_kittest` tests in `crates/wintin-gui/tests/gui_tests.rs`.

## Visual & Code Standards

- **Palette**: Single matte charcoal UI with crisp white/grey text and accents; reserve vibrant color for MUD ANSI output (and pale yellow for local command echo). All UI colors must come from `ThemePalette` in `crates/wintin-gui/src/theme.rs` (zero `Color32::` literals outside `theme.rs`).
- **Less is more**: Avoid superfluous helper text, tutorial hints, redundant toolbar buttons, and duplicate styling code.
- **DRY**: Reuse shared frame, button (at most 2 styles: `theme::button` and `theme::compact_button` with `expansion = 0.0`), and text input (`theme::text_input`) builders from `crates/wintin-gui/src/theme.rs`, and keep all palette, contrast (`>= 150` luminance delta across inactive/hovered/active/selection states), and DRY invariants locked in `crates/wintin-gui/tests/gui_tests.rs`.
- **Matched monospace fonts**: Always pair Regular and Bold from the same font family so ANSI bold spans never shift baseline or cell width.

## Build Workflow

- **Rebuild on push / PR to GitHub**: Whenever pushing or opening/merging a PR to GitHub, run `cargo build --release --offline` so `target/release/wintin26.exe` stays in sync with the pushed/merged code. Only force-kill running `wintin26.exe` sessions (`Stop-Process -Name wintin26 -Force -ErrorAction SilentlyContinue`) if a running instance locks the binary and blocks the build.
