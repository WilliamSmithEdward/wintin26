//! Built-in `#help` system and `tinhelp.txt` loader ported from `old-source/HELP.c`.
//!
//! Never invokes `popen` or blocking `getchar()`. If `tinhelp.txt` is present in
//! the working directory it is searched using WinTin's `~TOPIC` format; otherwise
//! built-in help documentation covering all WinTin26 commands is returned.

use crate::glob::is_abrev;
use std::fs;
use std::path::Path;

const BUILTIN_HELP_TOPICS: &[(&str, &str)] = &[
    (
        "ACTION",
        "#action {<pattern>} {<commands>} [{<priority>}]\nDefine a trigger that fires when a MUD line matches <pattern> (supports ^ anchor, %0-%9, %r). Default priority is 5 (0 = highest).",
    ),
    (
        "ALIAS",
        "#alias {<name>} {<commands>}\nDefine a command shorthand. Supports %0 (all args), %1-%9, %r (remainder), and {grouped args}. Also supports VK_F1..VK_F12 and VK_NUMPAD0..VK_NUMPAD9 key macros.",
    ),
    (
        "ALL",
        "#all {<commands>}\nExecute <commands> across every open MUD session.",
    ),
    (
        "ANTISUBSTITUTE",
        "#antisubstitute {<pattern>}\nPrevent matching lines from being modified by #substitute or #gag.",
    ),
    (
        "APPEND",
        "#append {<filename>} {<text>}\nAppend a formatted line of text to <filename>.",
    ),
    ("BELL", "#bell\nPlay the terminal bell sound."),
    (
        "BPP",
        "#bpp\nToggle BPP Smart Client packet parsing mode for the active session.",
    ),
    (
        "CAPTURE",
        "#capture {<var>} {<end-pattern>}\nCapture incoming lines into comma-separated variable $<var> until a line matches <end-pattern>.",
    ),
    (
        "CHAR",
        "#char {<punctuation>}\nChange the WinTin command prefix character (default '#').",
    ),
    ("CR", "#cr\nSend a blank newline to the active session."),
    (
        "DEBUG",
        "#debug {<text>}\nWrite formatted text to the Debug output window.",
    ),
    (
        "ECHO",
        "#echo [on|off]\nToggle or set command/trigger trace output to the Debug window.",
    ),
    ("END", "#end\nClose all sessions and exit WinTin26 (must be spelled out in full)."),
    (
        "GAG",
        "#gag {<pattern>}\nHide lines matching <pattern> (shorthand for #substitute {<pattern>} {.}).",
    ),
    (
        "HIGHLIGHT",
        "#highlight {<color[,bg]>|<1-32>|<50-69>} {<pattern>}\nColorize matching text or route it to child windows (50-59 = child only, 60-69 = child + main).",
    ),
    (
        "HISTORY",
        "#history\nDisplay recent commands for the active session. Use !!, !<n>, or !<prefix> to recall.",
    ),
    (
        "IF",
        "#if {<expr>} {<then-cmds>} [else {<else-cmds>}]\nEvaluate integer/boolean expressions or string comparisons ([a]=[b], [a]>[b], [a]<[b]).",
    ),
    (
        "IGNORE",
        "#ignore\nToggle whether #actions are ignored for the active session.",
    ),
    (
        "INFO",
        "#info\nDisplay counts of defined lists and active toggle flags.",
    ),
    (
        "KILLALL",
        "#killall\nClear all aliases, actions, variables, highlights, substitutes, antisubs, and paths.",
    ),
    (
        "LOG",
        "#log [<filename>]\nStart logging session output/input to <filename>, or stop logging if active.",
    ),
    (
        "LOOP",
        "#loop {<start>,<end>} {<cmd>}  OR  #loop {$<list>|$@<list>} {<cmd>}\nRepeat <cmd> with %0 set to each number or comma-separated list item.",
    ),
    (
        "MAP",
        "#map {<direction>}\nManually add a direction (north/south/east/west/up/down or custom #pathdir) to the current #path.",
    ),
    ("MARK", "#mark\nClear and mark the start of a new #path."),
    (
        "MATCH",
        "#match {<outvar>} {<invar>} {<pattern>} {<format>}\nFilter comma-separated list $<invar> against <pattern>, formatting matches into $<outvar>.",
    ),
    (
        "MATH",
        "#math {<var>} {<expr>}\nEvaluate an integer/boolean expression and store the result in $<var>.",
    ),
    (
        "MESSAGE",
        "#message <aliases|actions|substitutes|antisubstitutes|highlights|variables|pathdirs>\nToggle confirmation messages for a category.",
    ),
    ("MUSIC", "#music {<file>}\nPlay a music file via the sound engine."),
    ("NOP", "#nop [comment]\nNo-operation (commonly used for comments in command files)."),
    (
        "OPENWIN",
        "#openwin {<0-9>} {<title>}\nOpen or rename a numbered child output window.",
    ),
    (
        "PANEL",
        "#panel {<text>} | #panel {log} {<text>} | #panel {clear} | #panel {<1|2>} {<text>}\nAppend high-priority text to the session's sticky Panel output UIA ring buffer (or set panel 1/2).",
    ),
    ("PATH", "#path\nDisplay the recorded movement path."),
    (
        "PATHDIR",
        "#pathdir {<dir>} {<reverse-dir>}\nRegister a movement command and its reverse for #path and #return.",
    ),
    (
        "PRESUB",
        "#presub\nToggle whether #actions match before or after #substitutes.",
    ),
    (
        "PUSH",
        "#push {<var>} {<item>}\nAppend <item> to comma-separated list variable $<var>.",
    ),
    (
        "READ",
        "#read {<filename>}\nRead and execute a WinTin command file line by line.",
    ),
    (
        "READSRC",
        "#readsrc {<filename>}\nRead and execute a multi-line braced SRC command file.",
    ),
    ("REDRAW", "#redraw\nToggle redrawing the inline input buffer when MUD output arrives."),
    (
        "REMOVE",
        "#remove {<var>} {<item>}\nRemove the first matching <item> from comma-separated list $<var>.",
    ),
    ("RETURN", "#return\nWalk back one step along the recorded #path."),
    (
        "RND",
        "#rnd {<var>} {<upper>}\nSet $<var> to a random integer from 1 to <upper>.",
    ),
    (
        "SAVEPATH",
        "#savepath {<alias>}\nSave the recorded #path as an alias.",
    ),
    (
        "SELECT",
        "#select {<list>,<found|missing|prev|next>,<item>} {<cmd>}\nQuery a comma-separated list and run <cmd> with %0 set to the selected element.",
    ),
    (
        "SESSION",
        "#session [{<name>} {<host> <port>}]\nList sessions, inspect one, or open a new Telnet session.",
    ),
    (
        "SHOWME",
        "#showme {<text>}\nPrint formatted text locally (also checked against #actions).",
    ),
    (
        "SNOOP",
        "#snoop [<session>]\nToggle snooping output from an inactive session.",
    ),
    ("SOUND", "#sound {<file>}\nPlay a sound effect file."),
    (
        "SPEEDWALK",
        "#speedwalk [on|off]\nToggle expanding sequences like 3n2eu into individual direction commands.",
    ),
    ("SPLIT", "#split / #unsplit\nToggle split input window mode."),
    (
        "SUBSTITUTE",
        "#substitute {<pattern>} {<replacement>}\nReplace matching MUD output lines (use '.' to gag).",
    ),
    (
        "TAB",
        "#tabadd <word>, #tabdelete <word>, #tablist, #tabread <file>, #tabwrite <file>\nManage the Tab-completion dictionary.",
    ),
    ("TEXTIN", "#textin {<filename>}\nSend each line of a text file directly to the MUD."),
    (
        "TICK",
        "#tick, #tickon, #tickoff, #tickset [<window>], #ticksize {<secs>}\nConfigure and inspect the MUD tick countdown timer.",
    ),
    ("TOGGLESUBS", "#togglesubs\nToggle whether substitutes/gags are ignored."),
    (
        "TOLOWER",
        "#tolower {<var>} {<text>}  /  #toupper {<var>} {<text>}\nStore lowercased or uppercased text in $<var>.",
    ),
    ("UNPATH", "#unpath\nForget the most recent step in #path."),
    (
        "UPDATE",
        "#update\nToggle updating common lists when a session closes.",
    ),
    (
        "VARIABLE",
        "#variable {<name>} {<value>}\nDefine a session/common variable referenced via $<name> (or $@<name> to pop from a list; $time gives uptime in seconds).",
    ),
    (
        "VERBATIM",
        "#verbatim\nToggle sending all typed lines raw to the MUD without parsing aliases/commands.",
    ),
    ("VERSION", "#version\nDisplay WinTin26 version information."),
    (
        "WINMAP",
        "#winmap <start|stop|mark|prompt|send|block|clear|profile> [<arg>]\nRecord room descriptions and movement events for the built-in mapper log.",
    ),
    ("WIZLIST", "#wizlist\nDisplay TinTin++ / WinTin credits."),
    (
        "WRITE",
        "#write {<filename>}  /  #writesession {<filename>}\nSave all definitions (or only session-specific ones) to a command file.",
    ),
    ("ZAP", "#zap\nClose the active session immediately."),
];

/// Look up help text from `tinhelp.txt` if present, falling back to built-in topics.
pub fn lookup_help(topic: &str) -> Vec<String> {
    let topic = topic.trim();

    if let Some(lines) = lookup_help_file(Path::new("tinhelp.txt"), topic) {
        return lines;
    }

    if topic.is_empty() {
        let mut lines = vec![
            "#WinTin26 Command Reference (type #help <command> for details):".to_string(),
        ];
        let names: Vec<&str> = BUILTIN_HELP_TOPICS.iter().map(|(k, _)| *k).collect();
        for chunk in names.chunks(6) {
            lines.push(format!("  {}", chunk.join(", ")));
        }
        return lines;
    }

    let upper = topic.to_ascii_uppercase();
    for (name, desc) in BUILTIN_HELP_TOPICS {
        if is_abrev(&upper, name) {
            return desc.lines().map(|l| l.to_string()).collect();
        }
    }

    vec!["#Sorry, no help on that word.".to_string()]
}

fn lookup_help_file(path: &Path, topic: &str) -> Option<Vec<String>> {
    let content = fs::read_to_string(path).ok()?;
    let mut lines = Vec::new();
    let all_lines: Vec<&str> = content.lines().collect();

    if topic.is_empty() {
        for line in all_lines {
            if line.starts_with('~') {
                break;
            }
            lines.push(line.to_string());
        }
        return Some(lines);
    }

    let needle = format!("~{}", topic.to_ascii_uppercase());
    let mut idx = 0usize;
    while idx < all_lines.len() {
        let line = all_lines[idx];
        if let Some(after_tilde) = line.strip_prefix('~') {
            if after_tilde.starts_with('*') {
                return Some(vec!["#Sorry, no help on that word.".to_string()]);
            }
            if is_abrev(&needle, line) {
                idx += 1;
                while idx < all_lines.len() && !all_lines[idx].starts_with('~') {
                    lines.push(all_lines[idx].to_string());
                    idx += 1;
                }
                return Some(lines);
            }
        }
        idx += 1;
    }

    Some(vec!["#Sorry, no help on that word.".to_string()])
}
