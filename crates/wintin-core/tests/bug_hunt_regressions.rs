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
