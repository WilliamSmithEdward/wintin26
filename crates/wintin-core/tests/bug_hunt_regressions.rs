use wintin_core::{EngineEvent, WinTinEngine, WIN_MAIN};

#[test]
fn regression_action_zapping_session_mid_chunk_never_panics_or_corrupts_other_session() {
    let mut e = WinTinEngine::new();
    e.create_local_session("s1", "localhost", 4000).unwrap();
    e.create_local_session("s2", "localhost", 4001).unwrap();
    e.activate_session("s1");
    e.submit_input("#action {FATAL DISCONNECT} {#zap}");
    e.drain_events();

    // Feed multiple lines where line 1 zaps s1; lines 2-3 must NOT panic or touch s2!
    e.feed_mud_text("s1", "FATAL DISCONNECT\r\nTrailing line after zap\r\n");

    assert_eq!(e.sessions.len(), 1);
    assert_eq!(e.sessions[0].name, "s2");
    assert_eq!(e.active_session_name(), Some("s2"));
}

#[test]
fn regression_unterminated_prompt_flushes_immediately_over_tcp_bytes() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.drain_events();

    // Real MUD sends password prompt without CRLF and without IAC GA!
    e.feed_mud_bytes("mud", b"Password: ");
    assert!(e.is_password_mode());
    assert!(e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .any(|l| l.plain.contains("Password: ")));
}

#[test]
fn regression_split_bare_esc_across_tcp_chunks_preserves_ansi() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.drain_events();

    // Split `\x1b[32mGreen text\x1b[0m\r\n` right after bare `\x1b` and mid-CSI `\x1b[3`!
    e.feed_mud_bytes("mud", b"Hello \x1b");
    e.feed_mud_bytes("mud", b"[32mGreen\x1b[0");
    e.feed_mud_bytes("mud", b"m world\r\n");

    let line = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .find(|l| l.plain.contains("Green"))
        .expect("should reconstruct split ANSI line");
    assert_eq!(line.plain, "Hello Green world");
    assert!(line.spans.iter().any(|sp| sp.text == "Green"));
}

#[test]
fn regression_anchored_highlight_does_not_match_mid_line() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#highlight {red} {alpha}");
    e.submit_input("#highlight {yellow} {^beta}");
    e.drain_events();

    e.feed_mud_text("mud", "alpha beta\r\n");
    let line = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .find(|l| l.plain == "alpha beta")
        .unwrap();

    // Only "alpha" should be highlighted red; "^beta" must NOT match at offset > 0!
    assert_eq!(line.spans.len(), 2);
    assert_eq!(line.spans[0].text, "alpha");
    assert_eq!(line.spans[1].text, " beta");
    assert!(!line.spans[1].style.light);
}

#[test]
fn regression_compound_if_string_comparisons_and_not_equal() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.drain_events();

    e.submit_input("#if {[foo]=[bar] || [ok]=[ok]} {say compound_or_pass}");
    e.submit_input("#if {[foo]!=[bar] && (2 + 2 == 4)} {say neq_and_pass}");
    e.submit_input("#if {![abc]=[xyz]} {say negated_pass}");

    let sent: Vec<String> = e
        .drain_events()
        .into_iter()
        .filter_map(|ev| match ev {
            EngineEvent::SendLine { line, .. } => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(
        sent,
        vec!["say compound_or_pass", "say neq_and_pass", "say negated_pass"]
    );
}

#[test]
fn regression_action_remainder_with_variable_pattern_and_recursion_guard() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#var {hp_max} {250}");
    e.submit_input("#var {mob} {Orc}");
    e.submit_input("#action {$mob shouts:} {say heard:%r (max=$hp_max)}");
    e.drain_events();

    e.feed_mud_text("mud", "Orc shouts: charge!\r\n");
    let sent: Vec<String> = e
        .drain_events()
        .into_iter()
        .filter_map(|ev| match ev {
            EngineEvent::SendLine { line, .. } => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec!["say heard: charge! (max=250)"]);

    // Infinite recursive alias must terminate cleanly via recursion guard!
    e.submit_input("#alias {inf} {inf}");
    e.drain_events();
    e.submit_input("inf");
    // Reached here without stack overflow!
}

#[test]
fn regression_self_deleting_action_stops_safely() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#action {once} {#unaction {once}; say fired_once} {1}");
    e.drain_events();

    e.feed_mud_text("mud", "once\r\nonce\r\n");
    let sent: Vec<String> = e
        .drain_events()
        .into_iter()
        .filter_map(|ev| match ev {
            EngineEvent::SendLine { line, .. } => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec!["say fired_once"]);
}

#[test]
fn regression_unterminated_prompt_drops_subsequent_mud_output_to_new_line() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();

    // Packet 1: unterminated combat prompt ending with `Exits:NEU> `
    e.feed_mud_bytes(
        "mud",
        b"287H 131V 83848X 80.00% 2025C [Payne:V.Good] T:60 Exits:NEU> ",
    );
    // Packet 2: combat output arrives without a leading CRLF
    e.feed_mud_bytes(
        "mud",
        b"Your precision thrust connects, leaving a master archer wounded.\r\n",
    );

    let ses = &e.sessions[e.find_session_index("mud").unwrap()];
    let lines: Vec<&str> = ses
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        2,
        "combat line must drop down to a new line after NEU>, got: {lines:?}"
    );
    assert!(lines[0].ends_with("Exits:NEU> "));
    assert!(lines[1].starts_with("Your precision thrust connects"));
}

#[test]
fn regression_triggered_action_echoes_in_pale_orange_after_trigger_line() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#action {You are hungry.} {eat bread}");
    e.drain_events();

    e.feed_mud_text("mud", "You are hungry.\r\n52H 109V Exits:N> ");
    let ses = &e.sessions[e.find_session_index("mud").unwrap()];
    let non_empty: Vec<(&str, &str)> = ses
        .buffer
        .lines()
        .iter()
        .filter(|l| !l.plain.is_empty())
        .map(|l| (l.plain.as_str(), l.raw.as_str()))
        .collect();
    let hunger_pos = non_empty
        .iter()
        .position(|(p, _)| *p == "You are hungry.")
        .expect("triggering line present");
    let (echo_plain, echo_raw) = non_empty[hunger_pos + 1];
    assert_eq!(echo_plain, "eat bread");
    assert!(
        echo_raw.contains("\x1b[38;2;245;190;142m"),
        "expected pale orange ANSI echo, got: {echo_raw:?}"
    );

    // Silent internal triggers (`#var`, `#if` false branch, `#panel`) must NOT spam pale orange lines.
    e.submit_input("#action {^%0H %1V} {#var last_hp %0; #if {%0 < 10} {flee}}");
    e.drain_events();
    let lines_before = e.sessions[e.find_session_index("mud").unwrap()]
        .buffer
        .len();
    e.feed_mud_text("mud", "200H 100V Exits:N> ");
    let ses = &e.sessions[e.find_session_index("mud").unwrap()];
    assert!(
        !ses.buffer
            .lines()
            .iter()
            .skip(lines_before)
            .any(|l| l.raw.contains("\x1b[38;2;245;190;142m")),
        "silent internal/false-branch action must not emit pale-orange echo into terminal"
    );
}

#[test]
fn regression_session_died_notice_never_pollutes_other_session_buffer() {
    let mut e = WinTinEngine::new();
    e.create_local_session("Payne", "localhost", 4000).unwrap();
    e.create_local_session("Ceralicia", "localhost", 4000)
        .unwrap();
    e.feed_mud_text("Payne", "Make a choice: ");

    e.handle_session_closed("Ceralicia", Some("Remote host closed the connection."));

    let payne = &e.sessions[e.find_session_index("Payne").unwrap()];
    assert!(
        !payne
            .buffer
            .lines()
            .iter()
            .any(|l| l.plain.contains("DIED") || l.plain.contains("ACTIVATED")),
        "other session's window must never receive Ceralicia's DIED/ACTIVATED notice"
    );
}

#[test]
fn regression_mark_disconnected_preserves_session_and_reconnects_in_place() {
    let mut e = WinTinEngine::new();
    e.create_local_session("Payne", "mud.example.org", 4000)
        .unwrap();
    e.submit_input("#alias {hi} {say hello}");
    e.drain_events();

    e.mark_session_disconnected("Payne", Some("Remote host closed the connection."));
    let idx = e
        .find_session_index("Payne")
        .expect("disconnected session must stay open");
    assert!(!e.sessions[idx].connected);
    assert!(
        e.sessions[idx]
            .buffer
            .lines()
            .iter()
            .any(|l| l.plain.contains("DISCONNECTED")),
        "disconnect notice must appear in the session's own buffer"
    );
    assert!(e.sessions[idx].aliases.search_exact("hi").is_some());

    e.drain_events();
    assert!(e.reconnect_session("Payne"));
    assert!(e.sessions[idx].connected);
    let events = e.drain_events();
    assert!(
        events.iter().any(|ev| matches!(
            ev,
            EngineEvent::ConnectTcp { session_name, host, port }
                if session_name == "Payne" && host == "mud.example.org" && *port == 4000
        )),
        "reconnect must emit ConnectTcp for the same host:port, got: {events:?}"
    );
}
