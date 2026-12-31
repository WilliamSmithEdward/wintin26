use wintin_core::{EngineEvent, WinTinEngine, WIN_DEBUG, WIN_INPUT, WIN_MAIN};

fn sent_lines(engine: &mut WinTinEngine) -> Vec<(String, String)> {
    engine
        .drain_events()
        .into_iter()
        .filter_map(|e| match e {
            EngineEvent::SendLine { session_name, line } => Some((session_name, line)),
            _ => None,
        })
        .collect()
}

fn setup_engine_with_session() -> WinTinEngine {
    let mut engine = WinTinEngine::new();
    engine.create_local_session("mud", "localhost", 4000).unwrap();
    engine.drain_events();
    engine
}

#[test]
fn aliases_positional_grouped_and_remainder() {
    let mut e = setup_engine_with_session();
    e.submit_input("#alias {gt} {say %1 told %2: %r}");
    e.drain_events();

    e.submit_input("gt {Big Bob} Alice hello there friend");
    assert_eq!(
        sent_lines(&mut e),
        vec![("mud".into(), "say Big Bob told Alice: hello there friend".into())]
    );

    // Alias without % placeholders appends raw argument automatically.
    e.submit_input("#alias {k} {kill}");
    e.drain_events();
    e.submit_input("k goblin");
    assert_eq!(sent_lines(&mut e), vec![("mud".into(), "kill goblin".into())]);

    // Unalias with wildcard.
    e.submit_input("#unalias {g*}");
    assert!(e.active_session().unwrap().aliases.search_exact("gt").is_none());
    assert!(e.active_session().unwrap().aliases.search_exact("k").is_some());
}

#[test]
fn actions_priority_captures_anchor_and_semicolon_sanitization() {
    let mut e = setup_engine_with_session();
    e.submit_input("#action {^%0 hits you for %1 damage.} {say Ouch $0 took %1!} {2}");
    e.submit_input("#action {hits you} {flee} {8}");
    e.drain_events();

    // Feed ANSI-prefixed line with malicious semicolon inside mob name!
    e.feed_mud_text("mud", "\x1b[31mGoblin;#end hits you for 42 damage.\r\n");

    let sent = sent_lines(&mut e);
    // Priority 2 fires before priority 8; `$0` strips `;` so `#end` cannot execute!
    assert_eq!(
        sent,
        vec![
            ("mud".into(), "say Ouch Goblin#end took 42!".into()),
            ("mud".into(), "flee".into()),
        ]
    );
    // Session was NOT closed by injected `#end`.
    assert_eq!(e.sessions.len(), 1);
}

#[test]
fn password_prompt_suppresses_echo_and_history() {
    let mut e = setup_engine_with_session();
    assert!(!e.is_password_mode());

    e.feed_mud_text("mud", "Enter your password:");
    assert!(e.is_password_mode());

    e.submit_input("SuperSecret123");
    assert!(!e.is_password_mode());
    assert_eq!(sent_lines(&mut e), vec![("mud".into(), "SuperSecret123".into())]);
    // Password must NOT be stored in history or echoed to main window!
    assert!(e.active_session().unwrap().history.is_empty());
    let main_text: String = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!main_text.contains("SuperSecret123"));
}

#[test]
fn variables_lists_push_pop_remove_select_loop_match_case_rnd() {
    let mut e = setup_engine_with_session();
    e.set_rng_seed(42);

    e.submit_input("#var {hero} {Conan}");
    e.submit_input("say Hello $hero!");
    assert_eq!(sent_lines(&mut e), vec![("mud".into(), "say Hello Conan!".into())]);

    // Push & pop (`$@bag`) + multiple vars on one line (regression for `popflag` leak!).
    e.submit_input("#push {bag} {sword}");
    e.submit_input("#push {bag} {shield}");
    e.submit_input("#push {bag} {potion}");
    e.drain_events();
    e.submit_input("say popped $@bag for $hero");
    assert_eq!(
        sent_lines(&mut e),
        vec![("mud".into(), "say popped potion for Conan".into())]
    );
    // `$hero` must NOT have been popped!
    assert_eq!(
        e.active_session().unwrap().myvars.search_exact("hero").unwrap().right,
        "Conan"
    );
    assert_eq!(
        e.active_session().unwrap().myvars.search_exact("bag").unwrap().right,
        "sword, shield"
    );

    // `#select` modes: found, missing, next, prev
    e.submit_input("#push {bag} {torch}");
    e.drain_events();
    e.submit_input("#select {bag,next,torch} {say next=%0}");
    e.submit_input("#select {bag,prev,sword} {say prev=%0}");
    e.submit_input("#select {bag,missing,gem} {say missing=%0}");
    e.submit_input("#select {bag,found,shield} {say found=%0}");
    assert_eq!(
        sent_lines(&mut e),
        vec![
            ("mud".into(), "say next=sword".into()),
            ("mud".into(), "say prev=torch".into()),
            ("mud".into(), "say missing=gem".into()),
            ("mud".into(), "say found=shield".into()),
        ]
    );

    // `#remove`
    e.submit_input("#remove {bag} {shield}");
    assert_eq!(
        e.active_session().unwrap().myvars.search_exact("bag").unwrap().right,
        "sword, torch"
    );

    // `#tolower` / `#toupper`
    e.submit_input("#tolower {lo} {HeLLo}");
    e.submit_input("#toupper {hi} {HeLLo}");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("lo").unwrap().right, "hello");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("hi").unwrap().right, "HELLO");

    // `#loop` numeric ascending & descending
    e.drain_events();
    e.submit_input("#loop {1,3} {say %0}");
    e.submit_input("#loop {2,1} {say down %0}");
    assert_eq!(
        sent_lines(&mut e),
        vec![
            ("mud".into(), "say 1".into()),
            ("mud".into(), "say 2".into()),
            ("mud".into(), "say 3".into()),
            ("mud".into(), "say down 2".into()),
            ("mud".into(), "say down 1".into()),
        ]
    );

    // `#loop` over list `$@bag` pops all items tail-to-head
    e.submit_input("#loop {$@bag} {drop %0}");
    assert_eq!(
        sent_lines(&mut e),
        vec![
            ("mud".into(), "drop torch".into()),
            ("mud".into(), "drop sword".into()),
        ]
    );
    assert_eq!(e.active_session().unwrap().myvars.search_exact("bag").unwrap().right, "");

    // `#match` filters a list
    e.submit_input("#var {mobs} {red dragon, blue goblin, red orc}");
    e.submit_input("#match {reds} {mobs} {red %0} {%0}");
    assert_eq!(
        e.active_session().unwrap().myvars.search_exact("reds").unwrap().right,
        "dragon, orc"
    );

    // `#rnd` stays within 1..=N and handles 0 safely
    e.submit_input("#rnd {roll} {6}");
    let r: u64 = e
        .active_session()
        .unwrap()
        .myvars
        .search_exact("roll")
        .unwrap()
        .right
        .parse()
        .unwrap();
    assert!((1..=6).contains(&r));
    e.submit_input("#rnd {safe} {0}");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("safe").unwrap().right, "1");
}

#[test]
fn math_and_if_else_expressions() {
    let mut e = setup_engine_with_session();
    e.submit_input("#math {x} {(2 + 3) * 4 - 6 / 2}");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("x").unwrap().right, "17");

    // Left-associative subtraction & division/multiplication!
    e.submit_input("#math {a} {10 - 3 - 2}");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("a").unwrap().right, "5");
    e.submit_input("#math {b} {12 / 3 * 2}");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("b").unwrap().right, "8");

    // Division by zero does not panic.
    e.submit_input("#math {z} {42 / 0}");
    assert_eq!(e.active_session().unwrap().myvars.search_exact("z").unwrap().right, "42");

    e.drain_events();
    e.submit_input("#if {$x == 17 && T} {say yes} else {say no}");
    e.submit_input("#if {$x < 10} {say wrong} else {say fallback}");
    e.submit_input("#if {[dragon slayer]>[slayer]} {say substr_ok}");
    e.submit_input("#if {[abc]=[abc]} {say eq_ok}");
    e.submit_input("#if {[abc]=[xyz]} {say bad} else {say neq_ok}");
    assert_eq!(
        sent_lines(&mut e),
        vec![
            ("mud".into(), "say yes".into()),
            ("mud".into(), "say fallback".into()),
            ("mud".into(), "say substr_ok".into()),
            ("mud".into(), "say eq_ok".into()),
            ("mud".into(), "say neq_ok".into()),
        ]
    );
}

#[test]
fn substitutes_gags_antisubs_presub_and_capture() {
    let mut e = setup_engine_with_session();
    e.submit_input("#gag {spam line}");
    e.submit_input("#sub {old word %0} {new word %0}");
    e.submit_input("#antisub {keep old word}");
    e.submit_input("#capture {roomdesc} {Exits:}");
    e.drain_events();

    e.feed_mud_text(
        "mud",
        "This is a spam line\r\nold word alpha\r\nkeep old word beta\r\nExits: north south\r\n",
    );

    let main_lines: Vec<String> = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.clone())
        .collect();
    assert!(!main_lines.iter().any(|l| l.contains("This is a spam line")));
    assert!(main_lines.iter().any(|l| l == "new word alpha"));
    assert!(main_lines.iter().any(|l| l == "keep old word beta"));

    let cap = e
        .active_session()
        .unwrap()
        .myvars
        .search_exact("roomdesc")
        .unwrap()
        .right
        .clone();
    assert_eq!(cap, "new word alpha, keep old word beta, Exits: north south");
    assert!(e.active_session().unwrap().captures.is_empty());
}

#[test]
fn highlights_colors_and_child_window_routing() {
    let mut e = setup_engine_with_session();
    e.submit_input("#openwin {1} {Chat}");
    e.submit_input("#highlight {yellow} {DRAGON}");
    e.submit_input("#highlight {grey} {stone}");
    e.submit_input("#highlight {51} {CHAT: %0}");
    e.submit_input("#highlight {62} {ALERT: %0}");
    e.drain_events();

    e.feed_mud_text("mud", "A stone DRAGON appears!\r\nCHAT: hi everyone\r\nALERT: boss spawned\r\n");

    // Window 1 received CHAT only (51 = child only, not main).
    let win1_text: String = e.windows[1]
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(win1_text.contains("CHAT: hi everyone"));

    // Window 2 received ALERT AND main window also received ALERT (62 = both).
    let win2_text: String = e.windows[2]
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(win2_text.contains("ALERT: boss spawned"));

    let main_lines: Vec<String> = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.clone())
        .collect();
    assert!(main_lines.iter().any(|l| l.contains("ALERT: boss spawned")));
    assert!(!main_lines.iter().any(|l| l.contains("CHAT: hi everyone")));
    // Verify DRAGON and stone both got highlighted with ANSI spans on the main window.
    let dragon_line = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .find(|l| l.plain.contains("A stone DRAGON appears!"))
        .unwrap();
    assert!(dragon_line.spans.len() >= 4);
}

#[test]
fn path_tracking_return_unpath_and_savepath() {
    let mut e = setup_engine_with_session();
    e.submit_input("#pathdir {n} {s}");
    e.submit_input("#pathdir {e} {w}");
    e.submit_input("#mark");
    e.drain_events();

    e.submit_input("2ne");
    assert_eq!(
        sent_lines(&mut e),
        vec![
            ("mud".into(), "n".into()),
            ("mud".into(), "n".into()),
            ("mud".into(), "e".into()),
        ]
    );
    assert_eq!(e.active_session().unwrap().path.len(), 3);

    e.submit_input("#return");
    assert_eq!(sent_lines(&mut e), vec![("mud".into(), "w".into())]);
    assert_eq!(e.active_session().unwrap().path.len(), 2);

    e.submit_input("#savepath {run_north}");
    assert_eq!(
        e.active_session()
            .unwrap()
            .aliases
            .search_exact("run_north")
            .unwrap()
            .right,
        "n;n"
    );

    e.submit_input("#unpath");
    assert_eq!(e.active_session().unwrap().path.len(), 1);
}

#[test]
fn history_recall_and_key_macros() {
    let mut e = setup_engine_with_session();
    e.submit_input("look");
    e.submit_input("score");
    e.drain_events();

    e.submit_input("!!");
    e.submit_input("!lo");
    assert_eq!(
        sent_lines(&mut e),
        vec![("mud".into(), "score".into()), ("mud".into(), "look".into())]
    );

    e.submit_input("#alias {VK_F1} {cast heal}");
    e.drain_events();
    assert!(e.trigger_key_macro("VK_F1"));
    assert!(!e.trigger_key_macro("VK_F2"));
    assert_eq!(sent_lines(&mut e), vec![("mud".into(), "cast heal".into())]);
}

#[test]
fn ticks_multi_session_snoop_panel_debug_split_and_repeat() {
    let mut e = setup_engine_with_session();
    e.create_local_session("alt", "localhost", 4001).unwrap();
    e.drain_events();

    // Active is now `alt`; snoop `mud` and send `#all`.
    e.submit_input("#snoop mud");
    e.drain_events();
    e.submit_input("#all {who}");
    assert_eq!(
        sent_lines(&mut e),
        vec![("mud".into(), "who".into()), ("alt".into(), "who".into())]
    );

    // Snooped session output appears prefixed with `mud% `.
    e.feed_mud_text("mud", "Dragon snooped line\r\n");
    let main_all: String = e.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .map(|l| l.plain.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(main_all.contains("mud% Dragon snooped line"));

    // `#panel`, `#debug`, `#split`, `#3` repeat, `#verbatim`, `\` verbatim escape.
    e.submit_input("#panel {1} {HP: 100}");
    e.submit_input("#debug {trace msg}");
    e.submit_input("#split");
    assert!(e.splitting);
    assert_eq!(e.panels[0], "HP: 100");
    assert!(e.windows[WIN_DEBUG]
        .buffer
        .lines()
        .iter()
        .any(|l| l.plain.contains("trace msg")));
    assert!(e.windows[WIN_INPUT].open);

    e.drain_events();
    e.submit_input("#3 {clap}");
    assert_eq!(sent_lines(&mut e).len(), 3);

    e.submit_input(r"\#notacommand");
    assert_eq!(sent_lines(&mut e), vec![("alt".into(), "#notacommand".into())]);

    // Ticks
    e.submit_input("#ticksize 30");
    e.submit_input("#tickon");
    let base = 1_700_000_000u64;
    e.tick_at(base);
    // Advance until tick fires (`#TICK!!!` triggers actions too).
    e.submit_input("#action {#TICK!!!} {say tick!}");
    e.drain_events();
    for offset in 1..=35 {
        e.tick_at(base + offset);
    }
    assert!(sent_lines(&mut e).iter().any(|(_, l)| l == "say tick!"));

    // `#en` does not quit; `#end` quits.
    e.submit_input("#en");
    assert!(!e.drain_events().contains(&EngineEvent::QuitRequested));
    e.submit_input("#end");
    assert!(e.drain_events().contains(&EngineEvent::QuitRequested));
    assert!(e.sessions.is_empty());
}
