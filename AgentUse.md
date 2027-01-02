# AgentUse: Automating WinTin26 via Windows UIA (Cubit)

WinTin26 exposes a structured Windows UI Automation (AccessKit) surface so an AI agent (such as Cubit) can read live MUD output, inspect session state, and send commands accurately without OCR or stealing keyboard focus from another session.

## Multi-Session / Multi-Window Isolation

When playing one character manually while an agent automates another:

1. In the **Profiles** sidebar (`Ctrl+B`) or **Profiles** modal (`Ctrl+K`), click **Win** / **New Window** on a character, drag any session tab outside the main window to tear it off, or right-click a session tab and select **Pop Out to Window**.
2. Each popped-out session runs in its own native Windows OS window titled identically to its main-window tab:
   - `<Mud Name > Character Name>` (or `<session_name>` for sessions opened via `#ses`)
3. Lock Cubit to that specific window title / HWND.
4. Commands sent to that detached window call `submit_input_for_session(Some(session_name), line)` directly:
   - Does **not** switch `active_session` in the main window.
   - Does **not** steal keyboard focus from the main window or other detached windows.
   - Output is isolated to each session's dedicated scrollback buffer.

Dragging a detached OS window back over the main window darkens the dragged window and highlights the drop zone (Left, Right, Top, Bottom, or Center) to re-dock it on release. Closing a detached OS window closes and disconnects that session.

## Accessible UIA Nodes (Per Session Window)

Every live session viewport (both in docked split panes and in detached OS windows) exposes six deterministic UIA elements with stable `AutomationId` values (unaffected by tab reordering, splitting, or pop-outs) and never drops them during layout resize/minimization frames:

| UIA Name (`Label`) | `AutomationId` | Role / Type | Purpose |
|---|---|---|---|
| `Command input (<session_name>)` | `WinTin26.CommandInput.<session_name>` | Text input | Send commands to `<session_name>` (coalesces rapid same-tick `SetValue` calls in order) |
| `Send` | `WinTin26.Send.<session_name>` | Button (invisible UIA target) | Submit current command input (UIA `InvokePattern`) |
| `Session status (<session_name>)` | `WinTin26.SessionStatus.<session_name>` | Read-only value | Machine-readable state summary (fires `UIA_ValueValuePropertyId` on change) |
| `Terminal output (<session_name>)` | `WinTin26.TerminalOutput.<session_name>` | Read-only value | ANSI-stripped plain-text output matching the active query (default: last `300` lines; fires `UIA_ValueValuePropertyId` on change) |
| `Output tail lines (<session_name>)` | `WinTin26.OutputTailLines.<session_name>` | Text input (invisible UIA target) | Query control (`300`, `since=<seq>`, `find=...`, `regex=...`) via `SetValue` without focusing |
| `Panel output (<session_name>)` | `WinTin26.PanelOutput.<session_name>` | Read-only value | Sticky 50-line high-priority comms/alert ring buffer populated via `#panel` (never scrolled out by combat/speedwalk; fires `UIA_ValueValuePropertyId` on change) |

When no session tab is open (Welcome view), the bottom input bar exposes `Command input` (`WinTin26.CommandInput`) and `Send` (`WinTin26.Send`).

### `Session status (<session_name>)` Format

Semicolon-separated key-value pairs exposed as the node's UIA `Value`:

```text
session=<name>; host=<host>:<port>; connected=<bool>; password_mode=<bool>; ver=<u64>; seq=<u64>; panel_seq=<u64>; mode=<mode>; lines=<total_lines>; unread=<count>; tick=<secs|off>; aliases=<n>; actions=<n>; vars=<n>; panel1=<text>; panel2=<text>; prompt=<latest_nonempty_line>
```

### Fast Delta Reads & Selective Search (`Output tail lines (<session_name>)`)

Call `ValuePattern.SetValue` on `Output tail lines (<session_name>)` (no focus needed) to control what `Terminal output (<session_name>)` returns:

- **Tail (default `300`)**: `"300"`, `"lines=50"`, `"tail=100"`, or `"default"` (`1..=5000` lines).
- **Incremental delta (lowest latency)**: `"since=<seq>"` (using `seq=<u64>` from `Session status (<session_name>)`) returns **only lines appended after `<seq>`**, eliminating client-side diffing and large IPC reads.
- **Substring search (all lines by default)**: `"find=tells you"` or with options `"find=tells you; last=500; limit=50; case=1; ctx=1"`.
- **Regex search (all lines by default, linear-time / ReDoS-safe)**: `"regex=^\\d+H \\d+V|tells you"` or `"regex=You receive \\d+ experience; last=1000; limit=50; ctx=1"`.
  - Search results are prefixed with their monotonic sequence number `[<seq>] <line>` in chronological order (`last=all` or omitted searches the entire scrollback buffer; `case=0` case-insensitive by default; `ctx=0..10` adds surrounding context lines).

Tips for lowest-latency automation:
- **Event-driven wakeup (0% idle polling)**: Subscribe to `UIA_ValueValuePropertyId` property-change events on `Session status (<session_name>)`, `Terminal output (<session_name>)`, or `Panel output (<session_name>)`. AccessKit automatically raises `UiaRaiseAutomationPropertyChangedEvent` whenever `ver`, `seq`, `panel_seq`, or output text changes, even when the window is occluded or minimized.
- **Fast polling fallback**: Poll `Session status (<session_name>)` first (~200 bytes) and check `ver=<u64>` / `seq=<u64>` / `panel_seq=<u64>`. Skip reading `Terminal output (<session_name>)` completely when `ver` is unchanged.
- **Incremental deltas**: In active loops, set `since=<last_seq>` so each read transfers only newly arrived lines.
- **Sticky high-priority comms (`Panel output (<session_name>)`)**: Route tells, alerts, or boss triggers with `#action {%0 tells the group '%1'} {#panel {%0: %1}}` (or `#panel {log} {<text>}` / `#panel {clear}`). Entries are stored in a dedicated 50-line ANSI-stripped ring buffer that can never be scrolled out by combat spam or speedwalks.
- **Password & prompt awareness**: Check `password_mode=true` before sending commands so credentials are never logged or misrouted, and read `prompt=<latest_nonempty_line>` for HP/Mana/Movement/Exits directly without parsing the full transcript.

## Sending Commands via UIA

WinTin26 supports all three UIA submission methods on `Command input (<session_name>)`:

1. **Single-call submit (fastest, no focus required)**:
   Set `ValuePattern.SetValue("get all corpse\n")` (trailing `\n` or `\r\n`). WinTin26 intercepts the newline and immediately submits the line(s) to that session without needing OS focus. Multiple newline-separated lines (`"cmd1\ncmd2\n"`) or rapid back-to-back single-line `SetValue` calls arriving in the same UI tick are coalesced and submitted together in exact arrival order.
2. **SetValue + Invoke**:
   Set `ValuePattern.SetValue("look")`, then call `InvokePattern.Invoke()` on the `Send` button node in the same window.
3. **SetValue + Enter**:
   Set `ValuePattern.SetValue("look")`, then send `Enter` (works even if the text input was not focused prior to `SetValue`).

Sent commands are echoed locally in the same frame in soft pale yellow (`RGB(242, 229, 168)`) in that session's terminal buffer (and stripped to plain text in `Terminal output (<session_name>)`).

## Inheritable Global -> MUD -> Character Profiles

In the **Profiles** sidebar (`Ctrl+B`) and **Profiles** modal (`Ctrl+K`):
- **Global (All MUDs)** applies to every session, defaulting to Numpad movement aliases (`VK_NUMPAD8`=`north`, `VK_NUMPAD2`=`south`, `VK_NUMPAD4`=`west`, `VK_NUMPAD6`=`east`, `VK_ADD`=`down`, `VK_SUBTRACT`=`up`).
- **MUD Profile** holds connection info (`Name`, `Host`, `Port`) plus a base `Script` (`.tin`, inherits Global) and owns its Characters.
- **Character Profile** inherits Global and its parent MUD, auto-assigns a Windows-safe `<mud>_<character>.tin` script for new characters (with inline conflict deconfliction, never overwriting an existing character's established script on rename), and launches the session (`Connect` / `New Window` in the modal, or `Go` / `Win` in the sidebar).
- Prompt-created, overridden, or deleted `#alias`, `#action`, `#variable`, `#highlight`, `#substitute`, `#antisubstitute`, `#gag`, and `#pathdir` definitions auto-save as a diff to that character's `.tin` file without duplicating unchanged inherited Global/MUD definitions.
- Launching a character runs layers in order:
  1. Global script & defaults
  2. MUD script (overrides Global)
  3. Character `.tin` script (overrides MUD and Global)

Later `#alias`, `#action`, `#variable`, `#highlight`, and `#substitute` definitions automatically override earlier layers with the same key.
