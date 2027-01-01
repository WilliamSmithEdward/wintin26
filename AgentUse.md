# AgentUse: Automating WinTin26 via Windows UIA (Cubit)

WinTin26 exposes a structured Windows UI Automation (AccessKit) surface so an AI agent (such as Cubit) can read live MUD output, inspect session state, and send commands accurately without OCR or stealing keyboard focus from another session.

## Multi-Session / Multi-Window Isolation

When playing one character manually while an agent automates another:

1. In the **Profiles** sidebar (`Ctrl+B`) or **Profiles** modal (`Ctrl+K`), click **Win** / **New Window** on a character, drag any session tab outside the main window to tear it off, or right-click a session tab and select **Pop Out to Window**.
2. Each popped-out session runs in its own native Windows OS window titled:
   - `WinTin26 - <Mud Name > Character Name> (<host>:<port>)` (or `WinTin26 - <session_name> (<host>:<port>)` for sessions opened via `#ses`)
3. Lock Cubit to that specific window title / HWND.
4. Commands sent to that detached window call `submit_input_for_session(Some(session_name), line)` directly:
   - Does **not** switch `active_session` in the main window.
   - Does **not** steal keyboard focus from the main window or other detached windows.
   - Output is isolated to each session's dedicated scrollback buffer.

Dragging a detached OS window back over the main window darkens the dragged window and highlights the drop zone (Left, Right, Top, Bottom, or Center) to re-dock it on release. Closing a detached OS window closes and disconnects that session.

## Accessible UIA Nodes (Per Session Window)

Every live session viewport (both in docked split panes and in detached OS windows) exposes five deterministic UIA elements:

| UIA Name (`Label`) | Role / Type | Purpose |
|---|---|---|
| `Command input (<session_name>)` | Text input | Send commands to `<session_name>` |
| `Send` | Button (invisible UIA target) | Submit current command input (UIA `InvokePattern`) |
| `Session status (<session_name>)` | Read-only value | Machine-readable state summary |
| `Terminal output (<session_name>)` | Read-only value | Last `N` ANSI-stripped plain-text lines (default `300`, newline-separated) |
| `Output tail lines (<session_name>)` | Text input (invisible UIA target) | Optional line-count control (`1..=5000`, default `300`); call `SetValue("50")` or `SetValue("default")` without focusing |

When no session tab is open (Welcome view), the bottom input bar exposes `Command input` and `Send`.

### `Session status (<session_name>)` Format

Semicolon-separated key-value pairs exposed as the node's UIA `Value`:

```text
session=<name>; host=<host>:<port>; connected=<bool>; password_mode=<bool>; ver=<u64>; tail=<tail_lines>; lines=<total_lines>; unread=<count>; tick=<secs|off>; panel1=<text>; panel2=<text>; prompt=<latest_nonempty_line>
```

Tips for lowest-latency polling:
- Poll `Session status (<session_name>)` first (~150 bytes) and check `ver=<u64>` (a monotonic counter that increments on every buffer change, even after scrollback hits capacity). Skip reading `Terminal output (<session_name>)` completely whenever `ver` is unchanged.
- Tune `Output tail lines (<session_name>)` via `ValuePattern.SetValue("40")` during fast combat loops (or `"1000"` when inspecting long room/help output, `"default"` to return to `300`) to minimize UIA IPC payload size.
- Check `password_mode=true` before sending commands so credentials are never logged or misrouted.
- Use `prompt=<latest_nonempty_line>` to read HP/Mana/Movement/Exits directly without parsing the full transcript.

## Sending Commands via UIA

WinTin26 supports all three UIA submission methods on `Command input (<session_name>)`:

1. **Single-call submit (fastest, no focus required)**:
   Set `ValuePattern.SetValue("get all corpse\n")` (trailing `\n` or `\r\n`). WinTin26 intercepts the newline and immediately submits the line(s) to that session without needing OS focus. Multiple newline-separated lines are submitted as a batch in order.
2. **SetValue + Invoke**:
   Set `ValuePattern.SetValue("look")`, then call `InvokePattern.Invoke()` on the `Send` button node in the same window.
3. **SetValue + Enter**:
   Set `ValuePattern.SetValue("look")`, then send `Enter` (works even if the text input was not focused prior to `SetValue`).

Sent commands are echoed locally in the same frame in soft pale yellow (`RGB(242, 229, 168)`) in that session's terminal buffer (and stripped to plain text in `Terminal output (<session_name>)`).

## Inheritable Global -> MUD -> Character Profiles

In the **Profiles** sidebar (`Ctrl+B`) and **Profiles** modal (`Ctrl+K`):
- **Global (All MUDs)** applies to every session, defaulting to Numpad movement aliases (`VK_NUMPAD8`=`north`, `VK_NUMPAD2`=`south`, `VK_NUMPAD4`=`west`, `VK_NUMPAD6`=`east`, `VK_ADD`=`down`, `VK_SUBTRACT`=`up`).
- **MUD Profile** holds connection info (`Name`, `Host`, `Port`) plus base `Script` and `Commands` (inherits Global) and owns its Characters.
- **Character Profile** inherits Global and its parent MUD, adds character-specific `Script` and `Commands`, and launches the session (`Connect` / `New Window` in the modal, or `Go` / `Win` in the sidebar).
- Launching a character runs layers in order:
  1. Global `Script` (`#read`) and `Commands`
  2. MUD `Script` (`#read`) and `Commands` (overrides Global)
  3. Character `Script` (`#read`) and `Commands` (overrides MUD and Global)

Later `#alias`, `#action`, `#variable`, `#highlight`, and `#substitute` definitions automatically override earlier layers with the same key.
