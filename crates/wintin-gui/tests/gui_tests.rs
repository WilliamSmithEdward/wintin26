use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use std::net::TcpListener;
use std::path::PathBuf;
use wintin_core::ansi::AnsiColor;
use wintin_gui::dock::{DropZone, TabId};
use wintin_gui::sidebar::ProfileSelection;
use wintin_gui::storage::{CharacterProfile, MudProfile, ScriptLayer};
use wintin_gui::theme::ThemePalette;
use wintin_gui::WinTinApp;

fn populate_rich_mud_session(app: &mut WinTinApp) {
    app.engine
        .create_local_session("arctic", "mud.arctic.org", 2700)
        .unwrap();
    app.engine.submit_input("#openwin {1} {Chat}");
    app.engine
        .submit_input("#action {^%0 hits you for %1 damage!} {say Ouch %1!}");
    app.engine
        .submit_input("#alias {heal} {cast 'cure critical' self}");
    app.engine.submit_input("#alias {VK_F1} {cast heal}");
    app.engine.submit_input("#highlight {yellow} {DRAGON}");
    app.engine
        .submit_input("#highlight {light cyan, b blue} {CRITICAL}");
    app.engine.submit_input("#highlight {51} {[CHAT] %0}");
    app.engine.submit_input("#var {target} {dragon}");
    app.engine.submit_input("#pathdir {n} {s}");
    app.engine.submit_input("#pathdir {e} {w}");
    app.engine.submit_input("#panel {1} {HP: 420/420}");
    app.engine.submit_input("#panel {2} {Mana: 310/310}");
    app.engine.submit_input("#ticksize 30");
    app.engine.submit_input("#tickon");
    app.engine.sec_to_tick = 14;
    app.engine.drain_events();

    app.engine.feed_mud_text(
        "arctic",
        concat!(
            "\x1b[1;36m============================================================\x1b[0m\r\n",
            "\x1b[1;32mThe Obsidian Citadel Courtyard\x1b[0m\r\n",
            "Lanterns cast warm amber pools across ancient flagstones.\r\n",
            "A massive crimson DRAGON coils atop the north battlements!\r\n",
            "CRITICAL strike deals \x1b[1;31m145 damage\x1b[0m to the frost wyrm.\r\n",
            "\x1b[36m[Exits: \x1b[1;37mnorth east south west\x1b[0;36m]\x1b[0m\r\n",
            "\x1b[44;37m Blue Banner \x1b[0m  \x1b[42;30m Emerald Crest \x1b[0m  \x1b[38;2;255;140;80m24-bit TrueColor Ember\x1b[0m\r\n",
            "[CHAT] Aurelia: Ready for the raid north?\r\n",
            "\x1b[32m233H 125V 53751X 0.00% 143C [Payne:V.Good] [a merchant:\x1b[1;33mGood\x1b[0;32m] T:40 Exits:ES>\x1b[0m \r\n"
        ),
    );
    app.engine.submit_input("get all corpse");
    app.process_engine_events();
    app.sync_dock_tabs();
}

#[test]
fn gui_renders_single_top_row_sidebar_tabs_and_uia_nodes() {
    let mut app = WinTinApp::new_headless();
    populate_rich_mud_session(&mut app);

    let ses = app.engine.active_session().unwrap();
    let echoed = ses
        .buffer
        .lines()
        .iter()
        .find(|l| l.plain == "get all corpse")
        .expect("sent command should be echoed in session buffer");
    assert!(
        echoed
            .spans
            .iter()
            .any(|s| s.style.fg == AnsiColor::Rgb(242, 229, 168)),
        "local command echo should be colored pale yellow"
    );

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1200.0, 760.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );

    harness.run_steps(3);
    // Old-school menu bar and + Connect button are gone!
    assert!(harness.query_by_label("File").is_none());
    assert!(harness.query_by_label("+ Connect").is_none());
    // UIA telemetry & command nodes are exposed for Cubit!
    assert!(harness.query_by_label("Command input (arctic)").is_some());
    assert!(harness.query_by_label("Session status (arctic)").is_some());
    assert!(harness.query_by_label("Terminal output (arctic)").is_some());

    // Toggle pure Profiles sidebar via Ctrl+B.
    harness.state_mut().settings.show_sidebar = true;
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::B);
    harness.run_steps(2);
    assert!(!harness.state().settings.show_sidebar);

    harness.set_size(Vec2::new(820.0, 540.0));
    harness.run_steps(2);
}

#[test]
fn gui_password_masking_hides_input_and_reports_uia_state() {
    let mut app = WinTinApp::new_headless();
    app.engine
        .create_local_session("demo", "127.0.0.1", 4000)
        .unwrap();
    app.engine.feed_mud_text("demo", "Password: ");
    app.process_engine_events();
    app.sync_dock_tabs();
    assert!(app.engine.is_password_mode());

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1120.0, 700.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(3);
    assert!(harness.query_by_label("Password").is_none());
    let status = harness
        .query_by_label("Session status (demo)")
        .expect("Session status node must exist");
    assert!(
        status
            .value()
            .is_some_and(|v| v.contains("password_mode=true")),
        "UIA status should report password_mode=true"
    );
}

#[test]
fn gui_dock_five_way_splitting_stacking_and_profiles_modal() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let local_port = listener.local_addr().unwrap().port();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let accept_handle = std::thread::spawn(move || {
        let mut sockets = Vec::new();
        for _ in 0..2 {
            if let Ok((stream, _)) = listener.accept() {
                sockets.push(stream);
            }
        }
        let _ = stop_rx.recv();
        drop(sockets);
    });

    let mut app = WinTinApp::new_headless();
    app.settings.profiles.push(MudProfile {
        name: "Arctic".to_string(),
        host: "127.0.0.1".to_string(),
        port: local_port,
        layer: ScriptLayer::default(),
        characters: vec![
            CharacterProfile {
                name: "Payne".to_string(),
                layer: ScriptLayer::default(),
            },
            CharacterProfile {
                name: "Lucia".to_string(),
                layer: ScriptLayer::default(),
            },
        ],
    });

    let s1 = app.settings.profiles[1].resolve_launch(&app.settings.global, Some(0), false);
    let s2 = app.settings.profiles[1].resolve_launch(&app.settings.global, Some(1), false);
    app.launch_spec(s1);
    app.launch_spec(s2);

    let id1 = app.engine.sessions[0].id;
    let id2 = app.engine.sessions[1].id;
    let leaf = app.dock.focused_leaf;
    // Split Lucia to the Right pane via 5-way compass drop!
    app.dock
        .drop_tab(leaf, TabId::Session(id2), leaf, DropZone::Right);

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1200.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(3);

    // BOTH split panes expose independent UIA inputs & telemetry simultaneously!
    assert!(harness.query_by_label("Command input (Payne)").is_some());
    assert!(harness.query_by_label("Command input (Lucia)").is_some());
    assert!(harness.query_by_label("Session status (Payne)").is_some());
    assert!(harness.query_by_label("Session status (Lucia)").is_some());

    // Open Profiles modal via Ctrl+K, then close via Escape.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run_steps(2);
    assert!(harness.state().sidebar.show_profiles_modal);
    assert!(harness.query_by_label("Close").is_some());

    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(!harness.state().sidebar.show_profiles_modal);

    // Pressing Escape during a tab drag or detached-window drag cancels cleanly
    // without popping out or leaving stuck drag/drop state.
    let lucia_leaf = harness.state().dock.focused_leaf;
    harness.state_mut().dock.dragging_tab = Some((lucia_leaf, TabId::Session(id2)));
    harness.state_mut().detached_drag = Some((id2, egui::Pos2::new(200.0, 200.0), true));
    harness.state_mut().detached_drop_target = Some((leaf, DropZone::Right));
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(harness.state().dock.dragging_tab.is_none());
    assert!(harness.state().detached_drag.is_none());
    assert!(harness.state().detached_drop_target.is_none());
    assert!(!harness.state().detached_sessions.contains(&id2));
    let _ = id1;

    drop(harness);
    let _ = stop_tx.send(());
    let _ = accept_handle.join();
}

#[test]
fn gui_uia_automation_submission_profile_inheritance_and_session_isolation() {
    let global = ScriptLayer::default_global();
    let mud = MudProfile {
        name: "Arctic".to_string(),
        host: "mud.arctic.org".to_string(),
        port: 2700,
        layer: ScriptLayer {
            script_file: "arctic_base.tin".to_string(),
            commands: "#alias {ga} {get all corpse}\n#var {role} {base}".to_string(),
        },
        characters: vec![CharacterProfile {
            name: "Lucia".to_string(),
            layer: ScriptLayer {
                script_file: "lucia.tin".to_string(),
                commands: "#var {role} {healer}\n#alias {ga} {get coins corpse}\n#alias {VK_NUMPAD8} {sneak;north}".to_string(),
            },
        }],
    };
    let spec = mud.resolve_launch(&global, Some(0), true);
    assert_eq!(spec.session_name, "Lucia");
    assert_eq!(spec.display_title, "Arctic > Lucia");
    assert_eq!(spec.script_files, vec!["arctic_base.tin", "lucia.tin"]);
    assert_eq!(spec.inline_commands.len(), 11);
    assert!(spec.detached_window);

    let mut app = WinTinApp::new_headless();
    app.engine
        .create_local_session("payne", "mud.arctic.org", 2700)
        .unwrap();
    app.engine
        .create_local_session("lucia", "mud.arctic.org", 2700)
        .unwrap();
    app.engine.activate_session("payne");
    app.engine.drain_events();
    app.sync_dock_tabs();

    app.engine.submit_input_for_session(Some("lucia"), "cast cure");
    app.engine
        .submit_input_for_session(Some("lucia"), "#alias bl {c 'bless'}");
    app.engine.submit_input_for_session(Some("lucia"), "#al");
    assert_eq!(app.engine.active_session_name(), Some("payne"));

    let lucia = &app.engine.sessions[app.engine.find_session_index("lucia").unwrap()];
    let payne = &app.engine.sessions[app.engine.find_session_index("payne").unwrap()];
    assert!(lucia.buffer.lines().iter().any(|l| l.plain == "cast cure"));
    assert!(lucia
        .buffer
        .lines()
        .iter()
        .any(|l| l.plain.contains("{bl}={c 'bless'}")));
    assert!(!payne.buffer.lines().iter().any(|l| l.plain == "cast cure"));
    assert!(!payne
        .buffer
        .lines()
        .iter()
        .any(|l| l.plain.contains("{bl}={c 'bless'}")));

    let payne_id = payne.id;
    let leaf_id = app.dock.focused_leaf;
    app.dock.open_or_focus(TabId::Session(payne_id));

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    let salt = format!("pane_{leaf_id}_ses_{payne_id}");
    let input_id = egui::Id::unique((salt.as_str(), "wintin_command_input"));
    harness
        .input_mut()
        .events
        .push(egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: input_id.accesskit_id(),
                data: Some(egui::accesskit::ActionData::Value("look\n".into())),
            },
        ));
    harness.run_steps(2);

    let payne_after = &harness.state().engine.sessions
        [harness.state().engine.find_session_index("payne").unwrap()];
    assert!(payne_after.buffer.lines().iter().any(|l| l.plain == "look"));

    // Verify configurable UIA tail lines (default 300), incremental `since=<seq>` delta reads,
    // selective `find=` / `regex=` search (all lines & `last=X`), and `ver=`/`seq=`/`mode=` status fields.
    for n in 1..=20 {
        harness
            .state_mut()
            .engine
            .feed_mud_text("payne", &format!("room line {n}\r\n"));
    }
    harness.run_steps(2);
    let status_val = harness
        .get_by_label("Session status (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(status_val.contains("mode=tail:300;"), "status_val={status_val}");
    assert!(status_val.contains("ver="), "status_val={status_val}");
    assert!(status_val.contains("seq="), "status_val={status_val}");
    assert!(status_val.contains("aliases="), "status_val={status_val}");

    let tail_id = egui::Id::unique((salt.as_str(), "uia_tail_lines"));
    let set_query = |h: &mut Harness<'_, WinTinApp>, q: &str| {
        h.input_mut()
            .events
            .push(egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::SetValue,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: tail_id.accesskit_id(),
                    data: Some(egui::accesskit::ActionData::Value(q.into())),
                },
            ));
        h.run_steps(2);
    };

    // 1. Tail mode: last 5 lines
    set_query(&mut harness, "5");
    let status_after = harness
        .get_by_label("Session status (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(status_after.contains("mode=tail:5;"), "status_after={status_after}");
    let out_after = harness
        .get_by_label("Terminal output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert_eq!(out_after.split('\n').count(), 5, "out_after={out_after}");
    assert!(out_after.contains("room line 20"));
    assert!(!out_after.contains("room line 1\n"));

    // 2. Incremental delta mode (`since=<seq>`): only newly appended lines returned
    let cur_seq = {
        let ses = &harness.state().engine.sessions
            [harness.state().engine.find_session_index("payne").unwrap()];
        wintin_core::search::effective_seq(&ses.buffer)
    };
    set_query(&mut harness, &format!("since={cur_seq}"));
    harness
        .state_mut()
        .engine
        .feed_mud_text("payne", "A goblin tells you 'hello'\r\n");
    harness.run_steps(2);
    let delta_out = harness
        .get_by_label("Terminal output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(delta_out.contains("A goblin tells you 'hello'"), "delta_out={delta_out}");
    assert!(!delta_out.contains("room line 20"), "delta_out={delta_out}");

    // 3. Selective regex search across all lines (`regex=`) and scoped (`last=`)
    set_query(&mut harness, "regex=room line (18|20)$|tells you");
    let regex_out = harness
        .get_by_label("Terminal output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(regex_out.contains("room line 18"), "regex_out={regex_out}");
    assert!(regex_out.contains("room line 20"), "regex_out={regex_out}");
    assert!(regex_out.contains("A goblin tells you 'hello'"), "regex_out={regex_out}");
    assert!(!regex_out.contains("room line 19"), "regex_out={regex_out}");

    // Scoped substring search (`find=...; last=3`) excludes older lines
    set_query(&mut harness, "find=room line; last=3");
    let find_out = harness
        .get_by_label("Terminal output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(!find_out.contains("room line 1\n"), "find_out={find_out}");
    assert!(find_out.contains("room line 20"), "find_out={find_out}");

    // ReDoS safety sanity check on pathological pattern
    let re = wintin_core::search::MiniRegex::compile("(a+)+b", false).unwrap();
    assert!(!re.is_match(&"a".repeat(40)));

    // Clearing output must preserve monotonic `effective_seq` so `since=<seq>` never stalls.
    let seq_before_clear = {
        let ses = &harness.state().engine.sessions
            [harness.state().engine.find_session_index("payne").unwrap()];
        wintin_core::search::effective_seq(&ses.buffer)
    };
    set_query(&mut harness, &format!("since={seq_before_clear}"));
    {
        let idx = harness.state().engine.find_session_index("payne").unwrap();
        harness.state_mut().engine.sessions[idx].buffer.clear();
    }
    harness
        .state_mut()
        .engine
        .feed_mud_text("payne", "fresh line after clear\r\n");
    harness.run_steps(2);
    let post_clear_delta = harness
        .get_by_label("Terminal output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(
        post_clear_delta.contains("fresh line after clear"),
        "post_clear_delta={post_clear_delta}"
    );

    // 4. Coalescing rapid back-to-back single-line `SetValue` events in the same UI tick
    // must submit all queued commands in arrival order without dropping or leaking text.
    let input_id = egui::Id::unique((salt.as_str(), "wintin_command_input"));
    {
        let evs = &mut harness.input_mut().events;
        for cmd in ["#var {coalesce_a} {1}\n", "#var {coalesce_b} {2}\r\n", "#panel {Shamus tells the group 'heal me'}\n"] {
            evs.push(egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::SetValue,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: input_id.accesskit_id(),
                    data: Some(egui::accesskit::ActionData::Value(cmd.into())),
                },
            ));
        }
    }
    harness.run_steps(2);
    {
        let idx = harness.state().engine.find_session_index("payne").unwrap();
        let ses = &harness.state().engine.sessions[idx];
        assert!(
            ses.myvars.search_exact("coalesce_a").is_some(),
            "first coalesced SetValue command must execute"
        );
        assert!(
            ses.myvars.search_exact("coalesce_b").is_some(),
            "second coalesced SetValue command must execute in the same tick"
        );
    }

    // 5. Sticky `Panel output (<name>)` UIA node + `panel_seq` in `Session status (<name>)`
    // must survive heavy combat/speedwalk scrollback and clear on `#panel {clear}`.
    let panel_out = harness
        .get_by_label("Panel output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(
        panel_out.contains("Shamus tells the group 'heal me'"),
        "panel_out={panel_out}"
    );
    let status_panel = harness
        .get_by_label("Session status (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(
        status_panel.contains("panel_seq=1;"),
        "status_panel={status_panel}"
    );

    // Flood 400 lines of normal output; sticky panel entry must still be intact.
    for n in 1..=400 {
        harness
            .state_mut()
            .engine
            .feed_mud_text("payne", &format!("combat spam line {n}\r\n"));
    }
    harness.run_steps(2);
    let panel_after_flood = harness
        .get_by_label("Panel output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(
        panel_after_flood.contains("Shamus tells the group 'heal me'"),
        "sticky panel line must survive scrollback flood: {panel_after_flood}"
    );

    // `#panel {clear}` empties the sticky panel ring buffer and bumps `panel_seq`.
    harness
        .state_mut()
        .engine
        .submit_input_for_session(Some("payne"), "#panel {clear}");
    harness.state_mut().process_engine_events();
    harness.run_steps(2);
    let panel_cleared = harness
        .get_by_label("Panel output (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(
        panel_cleared.is_empty(),
        "panel should be empty after #panel {{clear}}, got: {panel_cleared}"
    );
    let status_cleared = harness
        .get_by_label("Session status (payne)")
        .value()
        .unwrap_or_default()
        .to_string();
    assert!(
        status_cleared.contains("panel_seq=2;"),
        "status_cleared={status_cleared}"
    );

    // 6. Verify stable, predictable UIA AutomationIds (`author_id`) on all 6 session nodes.
    assert_eq!(
        harness.get_by_label("Command input (payne)").accesskit_node().author_id(),
        Some("WinTin26.CommandInput.payne")
    );
    assert_eq!(
        harness.get_by_label("Send").accesskit_node().author_id(),
        Some("WinTin26.Send.payne")
    );
    assert_eq!(
        harness.get_by_label("Session status (payne)").accesskit_node().author_id(),
        Some("WinTin26.SessionStatus.payne")
    );
    assert_eq!(
        harness.get_by_label("Terminal output (payne)").accesskit_node().author_id(),
        Some("WinTin26.TerminalOutput.payne")
    );
    assert_eq!(
        harness.get_by_label("Output tail lines (payne)").accesskit_node().author_id(),
        Some("WinTin26.OutputTailLines.payne")
    );
    assert_eq!(
        harness.get_by_label("Panel output (payne)").accesskit_node().author_id(),
        Some("WinTin26.PanelOutput.payne")
    );
}

#[test]
fn gui_charcoal_visuals_are_consistent_and_buttons_never_expand() {
    let pal = ThemePalette::charcoal();
    let vis = pal.to_egui_visuals();
    assert_ne!(vis.widgets.inactive.fg_stroke.color, vis.weak_text_color());
    assert_eq!(vis.interact_cursor, Some(egui::CursorIcon::PointingHand));
    // Zero layout/size expansion on hover or click across all buttons and controls.
    assert_eq!(vis.widgets.inactive.expansion, 0.0);
    assert_eq!(vis.widgets.hovered.expansion, 0.0);
    assert_eq!(vis.widgets.active.expansion, 0.0);
    // Uniform corner radius and border stroke width across all widget states.
    for state in [
        &vis.widgets.noninteractive,
        &vis.widgets.inactive,
        &vis.widgets.hovered,
        &vis.widgets.active,
        &vis.widgets.open,
    ] {
        assert_eq!(state.corner_radius, egui::CornerRadius::same(5));
        assert_eq!(state.bg_stroke.width, 1.0);
    }
    // Unified highlight border color shared across hover, active, and dividers.
    assert_eq!(vis.widgets.hovered.bg_stroke.color, pal.highlight_border());
    assert_eq!(vis.widgets.active.bg_stroke.color, pal.highlight_border());
    // Selected text (TextEdit selection and selectable_label) stays high-contrast.
    assert_eq!(vis.selection.stroke.color, pal.terminal_fg());
    // High-contrast foreground text on inactive, hovered, active, and selected widgets (never dark-on-dark).
    for (name, fg, bg) in [
        ("inactive", vis.widgets.inactive.fg_stroke.color, vis.widgets.inactive.bg_fill),
        ("hovered", vis.widgets.hovered.fg_stroke.color, vis.widgets.hovered.bg_fill),
        ("active", vis.widgets.active.fg_stroke.color, vis.widgets.active.bg_fill),
        ("selection", vis.selection.stroke.color, vis.selection.bg_fill),
    ] {
        let fg_lum = (fg.r() as i32 + fg.g() as i32 + fg.b() as i32) / 3;
        let bg_lum = (bg.r() as i32 + bg.g() as i32 + bg.b() as i32) / 3;
        assert!(
            fg_lum - bg_lum >= 150,
            "{name} text contrast too low: fg={fg:?} bg={bg:?}"
        );
    }
    // Unified hover/active fills from ThemePalette.
    assert_eq!(vis.widgets.hovered.bg_fill, pal.hover_bg());
    assert_eq!(vis.widgets.active.bg_fill, pal.active_bg());
    assert_eq!(vis.selection.bg_fill, pal.hover_bg());

    // Live geometry check: command input sits cleanly inside viewport with symmetric
    // left/right padding and never clips against the bottom edge.
    let mut app = WinTinApp::new_headless();
    app.settings.show_sidebar = false;
    app.engine
        .create_local_session("demo", "127.0.0.1", 4000)
        .unwrap();
    app.process_engine_events();
    app.sync_dock_tabs();

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(3);
    let input_node = harness
        .query_by_label("Command input (demo)")
        .expect("Command input node must exist");
    let rect = input_node.rect();
    assert!(rect.min.x >= 12.0, "input left margin too tight: {rect:?}");
    assert!(
        (1100.0 - rect.max.x) >= 12.0,
        "input right margin too tight: {rect:?}"
    );
    assert!(
        (720.0 - rect.max.y) >= 8.0,
        "input bottom edge clipped: {rect:?}"
    );
    assert!(
        (rect.min.x - (1100.0 - rect.max.x)).abs() <= 4.0,
        "input left/right margins should be symmetric: {rect:?}"
    );
}

#[test]
fn dry_and_uia_architecture_invariants() {
    use wintin_gui::dock::{DockNode, DockState, SplitDir};

    // 1. No legacy modal dialog, demo_mud, or inspector panels files exist, and all custom
    //    `egui::Frame::new()` chrome builders are centralized exclusively inside `src/theme.rs`.
    assert!(!std::path::Path::new("src/dialogs.rs").exists());
    assert!(!std::path::Path::new("src/demo_mud.rs").exists());
    assert!(!std::path::Path::new("src/panels.rs").exists());
    for entry in std::fs::read_dir("src").expect("read crates/wintin-gui/src") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) == Some("rs")
            && path.file_name().and_then(|s| s.to_str()) != Some("theme.rs")
        {
            let src = std::fs::read_to_string(&path).unwrap();
            assert!(
                !src.contains("Frame::new("),
                "{} must reuse shared frame builders from theme.rs instead of ad-hoc Frame::new()",
                path.display()
            );
            assert!(
                !src.contains("Button::new(") && !src.contains(".small_button("),
                "{} must use theme::button / theme::compact_button (at most 2 unified button styles)",
                path.display()
            );
            assert!(
                !src.contains("Color32::"),
                "{} must not define colors outside ThemePalette in theme.rs",
                path.display()
            );
            assert!(
                !src.contains(".small().monospace()"),
                "{} must not chain .small().monospace() (egui 0.38 overwrites .small() size)",
                path.display()
            );
        }
    }
    let theme_src = std::fs::read_to_string("src/theme.rs").unwrap();
    let dock_src = std::fs::read_to_string("src/dock.rs").unwrap();
    let sidebar_src = std::fs::read_to_string("src/sidebar.rs").unwrap();
    let term_src = std::fs::read_to_string("src/terminal_view.rs").unwrap();

    // Even inside theme.rs, `to_egui_visuals` must read strictly from ThemePalette accessors.
    let visuals_start = theme_src
        .find("pub fn to_egui_visuals")
        .expect("to_egui_visuals present");
    let visuals_end = theme_src[visuals_start..]
        .find("pub fn apply_style")
        .expect("apply_style follows to_egui_visuals");
    let visuals_body = &theme_src[visuals_start..visuals_start + visuals_end];
    assert!(
        !visuals_body.contains("Color32::from_rgb") && !visuals_body.contains("Color32::from_rgba"),
        "to_egui_visuals must only reference ThemePalette accessors, not raw RGB literals"
    );

    // Every custom clickable chrome widget must set CursorIcon::PointingHand.
    assert!(theme_src.contains("on_hover_cursor(CursorIcon::PointingHand)"));
    assert!(dock_src.contains("CursorIcon::PointingHand"));
    assert!(sidebar_src.contains("on_hover_cursor(egui::CursorIcon::PointingHand)"));

    assert!(!sidebar_src.contains("rfd::FileDialog"));
    for (name, src) in [("sidebar.rs", &sidebar_src), ("terminal_view.rs", &term_src)] {
        assert!(
            !src.contains("TextEdit::singleline") && !src.contains("TextEdit::multiline"),
            "{name} must use theme::text_input for uniform input padding"
        );
    }

    // 2. End-to-end 3-level ScriptLayer inheritance execution in WinTinEngine:
    //    Global -> MUD (overrides Global) -> Character (overrides MUD and Global).
    let global = ScriptLayer::default_global();
    let mud = MudProfile {
        name: "Arctic".to_string(),
        host: "127.0.0.1".to_string(),
        port: 2700,
        layer: ScriptLayer {
            script_file: String::new(),
            commands: "#alias {VK_ADD} {look;down}\n#var {env} {mud}".to_string(),
        },
        characters: vec![CharacterProfile {
            name: "Lucia".to_string(),
            layer: ScriptLayer {
                script_file: String::new(),
                commands: "#alias {VK_NUMPAD8} {sneak;north}\n#var {env} {lucia}".to_string(),
            },
        }],
    };
    let spec = mud.resolve_launch(&global, Some(0), false);
    let mut app = WinTinApp::new_headless();
    app.engine
        .create_local_session(&spec.session_name, &spec.host, spec.port)
        .unwrap();
    for cmd in &spec.inline_commands {
        app.engine
            .submit_input_for_session(Some(&spec.session_name), cmd);
    }
    let ses_idx = app.engine.find_session_index("Lucia").unwrap();
    // Global untouched binding survives:
    assert_eq!(
        app.engine
            .list_aliases(Some(ses_idx))
            .search_begin("VK_NUMPAD2", wintin_core::ListMode::Alpha)
            .map(|n| n.right.as_str()),
        Some("south")
    );
    // MUD override over Global survives:
    assert_eq!(
        app.engine
            .list_aliases(Some(ses_idx))
            .search_begin("VK_ADD", wintin_core::ListMode::Alpha)
            .map(|n| n.right.as_str()),
        Some("look;down")
    );
    // Character override over both MUD and Global wins:
    assert_eq!(
        app.engine
            .list_aliases(Some(ses_idx))
            .search_begin("VK_NUMPAD8", wintin_core::ListMode::Alpha)
            .map(|n| n.right.as_str()),
        Some("sneak;north")
    );
    assert_eq!(
        app.engine
            .list_vars(Some(ses_idx))
            .search_begin("env", wintin_core::ListMode::Alpha)
            .map(|n| n.right.as_str()),
        Some("lucia")
    );

    // 3. Prompt script changes auto-save to the character's `.tin` script without duplicating
    // unchanged Global/MUD inherited definitions, and reload cleanly on next launch:
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let tmp_dir = std::env::temp_dir().join("wintin26_autosave_script_test");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let char_script = tmp_dir.join("arctic_payne.tin");

        let mud = MudProfile {
            name: "Arctic".to_string(),
            host: "127.0.0.1".to_string(),
            port,
            layer: ScriptLayer {
                script_file: String::new(),
                commands: "#alias {VK_ADD} {look;down}".to_string(),
            },
            characters: vec![CharacterProfile {
                name: "Payne".to_string(),
                layer: ScriptLayer {
                    script_file: char_script.to_string_lossy().to_string(),
                    commands: String::new(),
                },
            }],
        };

        let mut app = WinTinApp::new_headless();
        app.launch_spec(mud.resolve_launch(&global, Some(0), false));
        let payne_id = app.engine.sessions[app.engine.find_session_index("Payne").unwrap()].id;
        let leaf_id = app.dock.focused_leaf;
        let salt = format!("pane_{leaf_id}_ses_{payne_id}");
        let input_id = egui::Id::unique((salt.as_str(), "wintin_command_input"));

        let mut harness = Harness::builder()
            .with_size(Vec2::new(1100.0, 720.0))
            .build_ui_state(|ui, state: &mut WinTinApp| state.render_ui(ui), app);
        harness.run_steps(2);

        // Submit script edits via the live command prompt (UIA SetValue with newline).
        for cmd in [
            "#alias {ga} {get all corpse}\n",
            "#alias {VK_NUMPAD8} {charge north}\n",
            "#var {role} {healer}\n",
        ] {
            harness
                .input_mut()
                .events
                .push(egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::SetValue,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        target_node: input_id.accesskit_id(),
                        data: Some(egui::accesskit::ActionData::Value(cmd.into())),
                    },
                ));
            harness.run_steps(2);
        }

        let saved = std::fs::read_to_string(&char_script).unwrap();
        assert!(saved.contains("#alias {ga} {get all corpse}"), "saved={saved}");
        assert!(saved.contains("#alias {VK_NUMPAD8} {charge north}"), "saved={saved}");
        assert!(saved.contains("#variable {role} {healer}"), "saved={saved}");
        // Inherited unchanged Global/MUD aliases must NOT be duplicated into the character file.
        assert!(!saved.contains("VK_NUMPAD2"), "saved={saved}");
        assert!(!saved.contains("VK_ADD"), "saved={saved}");

        // Deleting a character alias updates the file immediately.
        harness
            .input_mut()
            .events
            .push(egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::SetValue,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: input_id.accesskit_id(),
                    data: Some(egui::accesskit::ActionData::Value("#unalias {ga}\n".into())),
                },
            ));
        harness.run_steps(2);
        let saved_after_del = std::fs::read_to_string(&char_script).unwrap();
        assert!(!saved_after_del.contains("{ga}"), "saved_after_del={saved_after_del}");
        assert!(saved_after_del.contains("#alias {VK_NUMPAD8} {charge north}"));

        // Re-launching a fresh app reloads the auto-saved character overrides over Global/MUD.
        let mut app2 = WinTinApp::new_headless();
        app2.launch_spec(mud.resolve_launch(&global, Some(0), false));
        let ses_idx2 = app2.engine.find_session_index("Payne").unwrap();
        assert_eq!(
            app2.engine
                .list_aliases(Some(ses_idx2))
                .search_begin("VK_NUMPAD8", wintin_core::ListMode::Alpha)
                .map(|n| n.right.as_str()),
            Some("charge north")
        );
        assert_eq!(
            app2.engine
                .list_aliases(Some(ses_idx2))
                .search_begin("VK_NUMPAD2", wintin_core::ListMode::Alpha)
                .map(|n| n.right.as_str()),
            Some("south")
        );
        assert_eq!(
            app2.engine
                .list_vars(Some(ses_idx2))
                .search_begin("role", wintin_core::ListMode::Alpha)
                .map(|n| n.right.as_str()),
            Some("healer")
        );
        assert!(app2
            .engine
            .list_aliases(Some(ses_idx2))
            .search_exact("ga")
            .is_none());

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    // 4. DockState 5-way drop, tab reordering & collapse invariants:
    let mut dock = DockState::default();
    dock.open_or_focus(TabId::Session(1));
    dock.open_or_focus(TabId::Session(2));
    dock.open_or_focus(TabId::Session(3));
    let root_leaf = dock.focused_leaf;
    // Reorder Session(3) to index 0: [3, 1, 2]
    dock.move_tab_to_index(root_leaf, TabId::Session(3), root_leaf, 0);
    assert_eq!(
        dock.all_tabs(),
        vec![TabId::Session(3), TabId::Session(1), TabId::Session(2)]
    );
    // Reorder Session(3) past Session(1): [1, 3, 2]
    dock.move_tab_to_index(root_leaf, TabId::Session(3), root_leaf, 2);
    assert_eq!(
        dock.all_tabs(),
        vec![TabId::Session(1), TabId::Session(3), TabId::Session(2)]
    );
    dock.remove_tab(&TabId::Session(3));

    // Horizontal split (Right)
    dock.drop_tab(root_leaf, TabId::Session(2), root_leaf, DropZone::Right);
    assert!(matches!(
        dock.root,
        DockNode::Split {
            dir: SplitDir::Horizontal,
            ..
        }
    ));

    // Vertical split (Bottom) inside right pane
    let right_leaf = dock.focused_leaf;
    dock.open_or_focus(TabId::ChildWindow(1));
    dock.drop_tab(
        right_leaf,
        TabId::ChildWindow(1),
        right_leaf,
        DropZone::Bottom,
    );
    assert_eq!(dock.all_tabs().len(), 3);

    // Removing tabs collapses splits cleanly back down to a single Leaf
    dock.remove_tab(&TabId::ChildWindow(1));
    dock.remove_tab(&TabId::Session(2));
    assert!(matches!(dock.root, DockNode::Leaf { .. }));
    assert_eq!(dock.all_tabs(), vec![TabId::Session(1)]);

    // 4. Default per-character Windows-safe script naming & deconfliction:
    use wintin_gui::storage::{
        default_character_script_path_in, detect_script_conflict, sanitize_windows_filename_part,
    };
    assert_eq!(
        sanitize_windows_filename_part("Arctic: MUD/2026*"),
        "arctic_mud_2026"
    );
    assert_eq!(sanitize_windows_filename_part("CON"), "_con");
    let tmp = std::env::temp_dir().join("wintin26_script_conflict_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let p1 = default_character_script_path_in(&tmp, "Arctic MUD", "Payne");
    assert_eq!(p1.file_name().unwrap(), "arctic_mud_payne.tin");
    assert_eq!(detect_script_conflict(&p1, &[]), None);
    // Conflict against another profile's assigned script:
    let suggested = detect_script_conflict(&p1, &[p1.to_string_lossy().to_string()]).unwrap();
    assert_eq!(suggested.file_name().unwrap(), "arctic_mud_payne_2.tin");
    // Conflict against an existing file on disk:
    std::fs::write(&p1, "#nop existing\n").unwrap();
    let suggested_disk = detect_script_conflict(&p1, &[]).unwrap();
    assert_eq!(suggested_disk.file_name().unwrap(), "arctic_mud_payne_2.tin");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Optional visual inspection render test into `WINTIN_RENDER_DIR`.
#[test]
fn gui_render_visual_verification_pngs() {
    let out_dir = match std::env::var("WINTIN_RENDER_DIR") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => return,
    };
    std::fs::create_dir_all(&out_dir).unwrap();

    // 1. Welcome screen + Left Sidebar open on Profiles
    {
        let mut app = WinTinApp::new_headless();
        app.settings.profiles.push(MudProfile {
            name: "Arctic".to_string(),
            host: "mud.arctic.org".to_string(),
            port: 2700,
            layer: ScriptLayer::default(),
            characters: vec![
                CharacterProfile {
                    name: "Payne".to_string(),
                    layer: ScriptLayer::default(),
                },
                CharacterProfile {
                    name: "Lucia".to_string(),
                    layer: ScriptLayer::default(),
                },
            ],
        });
        let mut harness = Harness::builder()
            .with_size(Vec2::new(1200.0, 760.0))
            .wgpu()
            .build_ui_state(|ui, state: &mut WinTinApp| state.render_ui(ui), app);
        harness.run_steps(4);
        harness
            .render()
            .unwrap()
            .save(out_dir.join("00_welcome_sidebar.png"))
            .unwrap();
    }

    // 2. Split dual-session view (Payne Left | Lucia Right) with sidebar collapsed
    {
        let mut app = WinTinApp::new_headless();
        populate_rich_mud_session(&mut app);
        app.engine
            .create_local_session("lucia", "mud.arctic.org", 2700)
            .unwrap();
        app.engine.feed_mud_text(
            "lucia",
            "\x1b[1;36mTemple of Healing\x1b[0m\r\nYou pray quietly at the marble altar.\r\n\x1b[32m180H 310V [Lucia:Perfect] Exits:S>\x1b[0m\r\n",
        );
        app.sync_dock_tabs();
        let ses2_id = app.engine.sessions[1].id;
        let leaf = app.dock.focused_leaf;
        app.dock
            .drop_tab(leaf, TabId::Session(ses2_id), leaf, DropZone::Right);
        app.settings.show_sidebar = false;

        let mut harness = Harness::builder()
            .with_size(Vec2::new(1200.0, 760.0))
            .wgpu()
            .build_ui_state(|ui, state: &mut WinTinApp| state.render_ui(ui), app);
        harness.run_steps(4);
        harness
            .render()
            .unwrap()
            .save(out_dir.join("01_split_sessions.png"))
            .unwrap();
    }

    // 3. Profiles editor as a centered modal + Settings in Sidebar
    {
        let mut app = WinTinApp::new_headless();
        app.settings.profiles.push(MudProfile {
            name: "Arctic".to_string(),
            host: "mud.arctic.org".to_string(),
            port: 2700,
            layer: ScriptLayer {
                script_file: "arctic.tin".to_string(),
                commands: "#alias {ga} {get all corpse}".to_string(),
            },
            characters: vec![CharacterProfile {
                name: "Lucia".to_string(),
                layer: ScriptLayer {
                    script_file: "lucia.tin".to_string(),
                    commands: "#var {role} {healer}".to_string(),
                },
            }],
        });
        app.open_profiles_modal(ProfileSelection::Character(1, 0));
        app.settings.show_sidebar = true;

        let mut harness = Harness::builder()
            .with_size(Vec2::new(1200.0, 760.0))
            .wgpu()
            .build_ui_state(|ui, state: &mut WinTinApp| state.render_ui(ui), app);
        harness.run_steps(4);
        harness
            .render()
            .unwrap()
            .save(out_dir.join("02_profiles_modal_and_settings_sidebar.png"))
            .unwrap();
    }

    // 4. Focused prompt with text and caret (`asdf|`) to verify exact vertical centering
    {
        let mut app = WinTinApp::new_headless();
        app.settings.show_sidebar = false;
        app.input_state.text = "asdf".to_string();
        app.input_state.request_focus = true;
        app.input_state.move_cursor_to_end = true;

        let mut harness = Harness::builder()
            .with_size(Vec2::new(400.0, 120.0))
            .wgpu()
            .build_ui_state(|ui, state: &mut WinTinApp| state.render_ui(ui), app);
        harness.run_steps(4);
        harness
            .render()
            .unwrap()
            .save(out_dir.join("03_focused_prompt_asdf.png"))
            .unwrap();
    }
}
