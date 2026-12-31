use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};
use wintin_core::ansi::{
    parse_ansi_spans, split_window_switches, strip_ansi, AnsiColor, ColorState,
};
use wintin_core::bpp::BppMudState;
use wintin_core::msp::{parse_msp_command, process_msp_line, resolve_safe_sound_path, MspAction, MspState};
use wintin_core::screen::ScreenBuffer;
use wintin_core::telnet::{
    net_channel, NetMessage, TcpTransport, TelnetCodec, TelnetEvent, DO, GA, IAC, OPT_ECHO,
    OPT_NAWS, OPT_TTYPE, SB, SE, WILL, WONT,
};
use wintin_core::{EngineEvent, WinTinEngine, WIN_MAIN};

const TEL_ECHO: u8 = OPT_ECHO;
const TEL_NAWS: u8 = OPT_NAWS;
const TEL_TTYPE: u8 = OPT_TTYPE;

#[test]
fn ansi_color_state_revert_256_truecolor_and_window_switch() {
    let mut cur = ColorState::default();
    let mut prev = ColorState::default();
    let spans = parse_ansi_spans(
        "\x1b[32mgreen \x1b[;33;2myellow\x1b[99m back_green \x1b[38;2;10;20;30mrgb\x1b[0m plain",
        &mut cur,
        &mut prev,
    );
    assert_eq!(spans.len(), 5);
    assert_eq!(spans[0].text, "green ");
    assert_eq!(spans[0].style.fg, AnsiColor::Standard(2));
    assert_eq!(spans[1].text, "yellow");
    assert_eq!(spans[1].style.fg, AnsiColor::Standard(3));
    assert!(spans[1].style.light);
    assert_eq!(spans[2].text, " back_green ");
    assert_eq!(spans[2].style.fg, AnsiColor::Standard(2));
    assert_eq!(spans[3].text, "rgb");
    assert_eq!(spans[3].style.fg, AnsiColor::Rgb(10, 20, 30));
    assert_eq!(spans[4].text, " plain");
    assert_eq!(spans[4].style, ColorState::default());

    // FormatAnsi bug fix: no trailing semicolon before 'm'.
    let mut st = ColorState::default();
    st.fg = AnsiColor::Standard(1);
    st.bold = true;
    assert_eq!(st.format_ansi(), "\x1b[31;1m");

    // Strip ANSI including empty string and trailing partial ESC.
    assert_eq!(strip_ansi(""), "");
    assert_eq!(strip_ansi("\x1b[31mhi\x1b[0m\x1b"), "hi");
    assert_eq!(strip_ansi("text\x1b[31"), "text");

    let chunks = split_window_switches("pre\x1b[51mchat\x1b[99mpost");
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0].window, 0);
    assert_eq!(chunks[1].window, 1);
    assert!(!chunks[1].also_main);
    assert_eq!(chunks[1].text, "chat\r\n");
    assert_eq!(chunks[2].text, "post");
}

#[test]
fn screen_buffer_carryover_ring_eviction_selection_and_search() {
    let mut buf = ScreenBuffer::with_max_lines(20);
    buf.append_str("\x1b[36mCyan line 1\r\nLine 2 inherits cyan\r\n\x1b[0mReset line 3");
    assert_eq!(buf.len(), 3);
    assert_eq!(buf.get(1).unwrap().start_style.fg, AnsiColor::Standard(6));
    assert_eq!(buf.get(2).unwrap().end_style, ColorState::default());

    // Selection across multiple lines (both forward and reversed order).
    let sel = buf.extract_selection(0, 5, 2, 5);
    assert_eq!(sel, "line 1\r\nLine 2 inherits cyan\r\nReset");
    assert_eq!(buf.extract_selection(2, 5, 0, 5), sel);

    // Search
    let matches = buf.search("cyan", false);
    assert_eq!(matches.len(), 2);
    assert_eq!(buf.search("cyan", true).len(), 1);

    // Ring buffer eviction never underflows or exceeds max_lines.
    for i in 0..100 {
        buf.add_line(&format!("row {i}"));
    }
    assert!(buf.len() <= 20);
    assert!(buf.purged_lines() > 0);
    assert!(buf.current().unwrap().plain.contains("row 99"));
}

#[test]
fn telnet_codec_handles_iac_iac_split_packets_echo_naws_ttype_and_zero_option() {
    let mut codec = TelnetCodec::default();

    // Feed IAC WILL ECHO byte-by-byte across chunks!
    let seq = [IAC, WILL, TEL_ECHO];
    let mut got_echo = false;
    let mut replies = Vec::new();
    for &b in &seq {
        for ev in codec.process_bytes(&[b]) {
            match ev {
                TelnetEvent::ServerEcho(true) => got_echo = true,
                TelnetEvent::SendRaw(r) => replies.push(r),
                _ => {}
            }
        }
    }
    assert!(got_echo);
    assert_eq!(replies, vec![vec![IAC, DO, TEL_ECHO]]);

    // IAC IAC (escaped 0xFF) must NOT infinite-loop (regression for NET.C bug!)
    let evs = codec.process_bytes(&[b'A', IAC, IAC, b'B']);
    assert_eq!(evs, vec![TelnetEvent::Data(vec![b'A', 255, b'B'])]);

    // Option 0x00 (BINARY) must send full 3 bytes (regression for `strlen` truncation in NET.C!)
    let evs = codec.process_bytes(&[IAC, DO, 0]);
    assert_eq!(evs, vec![TelnetEvent::SendRaw(vec![IAC, WONT, 0])]);

    // TTYPE negotiation + subnegotiation
    let evs = codec.process_bytes(&[IAC, DO, TEL_TTYPE, IAC, SB, TEL_TTYPE, 1, IAC, SE]);
    assert!(evs.contains(&TelnetEvent::SendRaw(vec![IAC, WILL, TEL_TTYPE])));
    let mut expected_ttype = vec![IAC, SB, TEL_TTYPE, 0];
    expected_ttype.extend_from_slice(b"WINTIN26");
    expected_ttype.extend_from_slice(&[IAC, SE]);
    assert!(evs.contains(&TelnetEvent::SendRaw(expected_ttype)));

    // NAWS negotiation + PromptSignal (GA)
    let evs = codec.process_bytes(&[IAC, DO, TEL_NAWS, b'>', IAC, GA]);
    assert!(codec.naws_enabled);
    assert!(evs.contains(&TelnetEvent::PromptSignal));
}

#[test]
fn msp_parser_priority_and_path_traversal_security() {
    let eff = parse_msp_command("!!SOUND(combat/sword.wav V=75 P=80 L=2 T=battle)").unwrap();
    assert_eq!(eff.fname, "combat/sword.wav");
    assert_eq!(eff.vol, 75);
    assert_eq!(eff.priority, 80);
    assert_eq!(eff.repeats, 2);
    assert_eq!(eff.sound_type, "battle");

    // Security: hostile MUD server attempts path traversal, drive letter, UNC path.
    let tmp = std::env::temp_dir().join("wintin26_msp_sec_test");
    let _ = std::fs::create_dir_all(&tmp);
    let safe_wav = tmp.join("ding.wav");
    std::fs::write(&safe_wav, b"RIFF").unwrap();
    let dir_str = tmp.to_string_lossy().to_string();

    assert!(resolve_safe_sound_path(&dir_str, "ding.wav").is_some());
    assert!(resolve_safe_sound_path(&dir_str, "../ding.wav").is_none());
    assert!(resolve_safe_sound_path(&dir_str, r"..\..\Windows\System32\cmd.exe").is_none());
    assert!(resolve_safe_sound_path(&dir_str, r"\\attacker\share\evil.wav").is_none());
    assert!(resolve_safe_sound_path(&dir_str, r"C:\Windows\Media\ding.wav").is_none());

    // Priority arbitration + require_newline check
    let mut state = MspState::default();
    let mut line = "Bob tells you '!!SOUND(ding.wav P=60)'".to_string();
    let acts = process_msp_line(&mut line, &mut state, true, false, &dir_str);
    assert!(acts.is_empty()); // Blocked in tells when require_newline = true!

    let mut line2 = "!!SOUND(ding.wav P=60)Hit!".to_string();
    let acts2 = process_msp_line(&mut line2, &mut state, true, false, &dir_str);
    assert_eq!(line2, "Hit!");
    assert!(matches!(acts2.first(), Some(MspAction::Play { .. })));

    // Lower priority sound is ignored while higher priority is active.
    let mut line3 = "!!SOUND(ding.wav P=50)".to_string();
    let acts3 = process_msp_line(&mut line3, &mut state, false, false, &dir_str);
    assert!(acts3.is_empty());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn bpp_smart_client_protocol_and_normal_line_coexistence() {
    let mut mud = BppMudState::default();
    let config: Vec<String> = [
        "Config",
        "1",
        "Inventory",
        "2",
        "Wear",
        "wear $1",
        "Drop",
        "drop $1 ($2)",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert!(mud.parse_block(&config));

    let content: Vec<String> = [
        "Content",
        "Inventory",
        "2",
        "Iron Helmet",
        "helmet",
        "3",
        "Small Bag",
        "bag",
        "2",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert!(mud.parse_block(&content));

    let inv = &mud.services[0];
    let bag_cmds = inv.commands_for_item(1);
    assert_eq!(bag_cmds.len(), 1);
    assert_eq!(bag_cmds[0].1.name, "Drop");
    assert_eq!(bag_cmds[0].1.format("bag", "Small Bag"), "drop bag (Small Bag)");

    // Test inside WinTinEngine: enabling `#bpp` must STILL process normal lines & triggers!
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#bpp");
    e.submit_input("#action {Hello adventurer} {say hi}");
    e.drain_events();

    e.feed_mud_text(
        "mud",
        "BPP\r\nConfig\r\n1\r\nPlayers\r\n1\r\nLook\r\nlook $1\r\nBPP\r\nHello adventurer\r\n",
    );
    assert_eq!(e.active_session().unwrap().bpp.services.len(), 1);
    assert!(e
        .drain_events()
        .contains(&EngineEvent::SendLine {
            session_name: "mud".into(),
            line: "say hi".into()
        }));
}

#[test]
fn files_read_write_readsrc_log_append_textin_tab() {
    let dir = std::env::temp_dir().join("wintin26_files_test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let rc_path = dir.join("saved.tin");
    let src_path = dir.join("multi.src");
    let log_path = dir.join("session.log");
    let app_path = dir.join("notes.txt");
    let text_path = dir.join("poem.txt");
    let tab_path = dir.join("custom_tabs.txt");

    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#alias {heal} {cast 'cure light'}");
    e.submit_input("#action {You are hungry.} {eat bread} {2}");
    e.submit_input("#var {target} {orc}");
    e.submit_input("#highlight {red} {CRITICAL}");
    e.submit_input("#pathdir {nw} {se}");
    e.submit_input(&format!("#write {{{}}}", rc_path.display()));
    assert!(rc_path.is_file());

    // Reload into fresh engine and verify everything round-tripped!
    let mut e2 = WinTinEngine::new();
    e2.create_local_session("mud", "localhost", 4000).unwrap();
    e2.submit_input(&format!("#read {{{}}}", rc_path.display()));
    let s2 = e2.active_session().unwrap();
    assert_eq!(s2.aliases.search_exact("heal").unwrap().right, "cast 'cure light'");
    assert_eq!(s2.actions.search_exact("You are hungry.").unwrap().pr, "2");
    assert_eq!(s2.myvars.search_exact("target").unwrap().right, "orc");
    assert_eq!(s2.highs.search_exact("CRITICAL").unwrap().right, "red");
    assert_eq!(s2.pathdirs.search_exact("nw").unwrap().right, "se");

    // `#readsrc` multi-line braced command + empty lines
    std::fs::write(
        &src_path,
        "#alias {combo} {\n  look;\n  score\n}\n\n#var {srcok} {yes}\n",
    )
    .unwrap();
    e2.submit_input(&format!("#readsrc {{{}}}", src_path.display()));
    assert_eq!(
        e2.active_session().unwrap().aliases.search_exact("combo").unwrap().right,
        "look;score"
    );
    assert_eq!(
        e2.active_session().unwrap().myvars.search_exact("srcok").unwrap().right,
        "yes"
    );

    // `#log`, `#append`, `#textin`
    e2.submit_input(&format!("#log {{{}}}", log_path.display()));
    e2.feed_mud_text("mud", "\x1b[32mWelcome!\r\n");
    e2.submit_input("look");
    e2.submit_input("#log"); // turn off
    let logged = std::fs::read_to_string(&log_path).unwrap();
    assert!(logged.contains("Welcome!"));
    assert!(logged.contains("look"));
    assert!(!logged.contains("\x1b["));

    e2.submit_input(&format!("#append {{{}}} {{Target is $target}}", app_path.display()));
    assert_eq!(std::fs::read_to_string(&app_path).unwrap().trim(), "Target is orc");

    std::fs::write(&text_path, "line one\nline two\n").unwrap();
    e2.drain_events();
    e2.submit_input(&format!("#textin {{{}}}", text_path.display()));
    let sent: Vec<String> = e2
        .drain_events()
        .into_iter()
        .filter_map(|ev| match ev {
            EngineEvent::SendLine { line, .. } => Some(line),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec!["line one", "line two"]);

    // `#tabadd`, `#tabwrite`, `#tabread` (verifies filename bug fix from FILES.c!)
    e2.submit_input("#tabadd {fireball}");
    e2.submit_input("#tabadd {frostbolt}");
    e2.submit_input(&format!("#tabwrite {{{}}}", tab_path.display()));
    e2.tab_words.clear();
    e2.submit_input(&format!("#tabread {{{}}}", tab_path.display()));
    assert_eq!(e2.tab_complete("cast fir", false), Some("cast fireball".into()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn winmap_sanitizes_and_records_events() {
    let mut e = WinTinEngine::new();
    e.create_local_session("mud", "localhost", 4000).unwrap();
    e.submit_input("#winmap start");
    e.submit_input("#winmap mark");
    e.feed_mud_text("mud", "Town <Square> & Fountain\r\n");
    e.submit_input("#winmap prompt");
    e.submit_input("n");
    e.submit_input("#winmap stop");

    let cmds: Vec<&str> = e.mapper.events.iter().map(|ev| ev.command.as_str()).collect();
    assert_eq!(cmds[0], "<mapon/>");
    assert!(cmds[1].starts_with("<room>Town  Square    Fountain"));
    assert!(cmds[1].ends_with("</room>"));
    assert_eq!(cmds[2], "<move>north</move>");
    assert_eq!(cmds[3], "<mapoff/>");
}

#[test]
fn loopback_tcp_telnet_end_to_end() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();

    // Mock MUD server thread.
    let server_handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        // Send Telnet negotiation + colored greeting that triggers client action.
        let mut greeting = vec![IAC, DO, TEL_TTYPE, IAC, WILL, TEL_ECHO];
        greeting.extend_from_slice(b"\x1b[32mWelcome to LoopbackMUD!\r\n");
        greeting.extend_from_slice(&[IAC, WONT, TEL_ECHO]);
        greeting.extend_from_slice(b"A goblin attacks you!\r\n");
        stream.write_all(&greeting).unwrap();
        stream.flush().unwrap();

        let mut received = Vec::new();
        let mut buf = [0u8; 512];
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    received.extend_from_slice(&buf[..n]);
                    if String::from_utf8_lossy(&received).contains("kill goblin") {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        received
    });

    let mut engine = WinTinEngine::new();
    engine.submit_input("#action {A %0 attacks you!} {kill %0}");
    engine.drain_events();

    let (tx, rx) = net_channel();
    engine.create_session("loop", "127.0.0.1", addr.port()).unwrap();
    let mut transport = TcpTransport::connect("loop".into(), "127.0.0.1", addr.port(), tx, None).unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut triggered = false;
    while Instant::now() < deadline && !triggered {
        if let Ok(msg) = rx.recv_timeout(Duration::from_millis(50)) {
            if let NetMessage::Data { session_name, bytes } = msg {
                engine.feed_mud_bytes(&session_name, &bytes);
                for ev in engine.drain_events() {
                    match ev {
                        EngineEvent::SendRaw { bytes, .. } => {
                            transport.send_raw(&bytes).unwrap();
                        }
                        EngineEvent::SendLine { line, .. } => {
                            transport.send_line(&line).unwrap();
                            if line == "kill goblin" {
                                triggered = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    transport.close();
    let server_received = server_handle.join().unwrap();
    assert!(triggered, "client action should have fired over TCP");
    assert!(String::from_utf8_lossy(&server_received).contains("kill goblin"));
    assert!(engine.windows[WIN_MAIN]
        .buffer
        .lines()
        .iter()
        .any(|l| l.plain.contains("Welcome to LoopbackMUD!")));
}
