use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::net::TcpListener;
use std::path::PathBuf;
use wintin_core::WIN_MAIN;
use wintin_gui::dialogs::{derive_default_session_name, parse_connect_host_port, ActiveModal};
use wintin_gui::panels::{DefCategory, InspectorTab};
use wintin_gui::theme::ThemePreset;
use wintin_gui::WinTinApp;

fn populate_rich_mud_session(app: &mut WinTinApp) {
    app.engine
        .create_local_session("sloth", "slothmud.org", 6101)
        .unwrap();
    app.engine.submit_input("#openwin {1} {Chat}");
    app.engine.submit_input("#action {^%0 hits you for %1 damage!} {say Ouch %1!}");
    app.engine.submit_input("#alias {heal} {cast 'cure critical' self}");
    app.engine.submit_input("#alias {VK_F1} {cast heal}");
    app.engine.submit_input("#highlight {yellow} {DRAGON}");
    app.engine.submit_input("#highlight {light cyan, b blue} {CRITICAL}");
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
        "sloth",
        concat!(
            "\x1b[1;36m============================================================\x1b[0m\r\n",
            "\x1b[1;32mThe Obsidian Citadel Courtyard\x1b[0m\r\n",
            "Lanterns cast warm amber pools across ancient flagstones.\r\n",
            "A massive crimson DRAGON coils atop the north battlements!\r\n",
            "CRITICAL strike deals \x1b[1;31m145 damage\x1b[0m to the frost wyrm.\r\n",
            "\x1b[36m[Exits: \x1b[1;37mnorth east south west\x1b[0;36m]\x1b[0m\r\n",
            "\x1b[44;37m Blue Banner \x1b[0m  \x1b[42;30m Emerald Crest \x1b[0m  \x1b[38;2;255;140;80m24-bit TrueColor Ember\x1b[0m\r\n",
            "[CHAT] Aurelia: Ready for the raid north?\r\n",
            "\x1b[32m<420hp 310m 180mv>\x1b[0m \r\n"
        ),
    );
    app.process_engine_events();
}

#[test]
fn gui_renders_and_handles_tabs_inspector_modals_search_and_themes() {
    let mut app = WinTinApp::new_headless();
    populate_rich_mud_session(&mut app);

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1200.0, 760.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );

    harness.run_steps(3);
    assert!(harness.query_by_label("Send").is_some());
    assert!(harness.query_by_label("+ Connect").is_some());
    assert!(harness.query_by_label("Inspector").is_some());

    // Open Inspector drawer and test every tab.
    harness.state_mut().settings.show_inspector = true;
    for tab in [
        InspectorTab::Definitions,
        InspectorTab::SmartClient,
        InspectorTab::DebugAndMap,
        InspectorTab::Path,
    ] {
        harness.state_mut().inspector_state.tab = tab;
        harness.run_steps(2);
    }

    // Test Live Trigger Tester inside Definitions tab.
    harness.state_mut().inspector_state.tab = InspectorTab::Definitions;
    harness.state_mut().inspector_state.test_line = "Goblin hits you for 18 damage!".to_string();
    harness.run_steps(2);

    // Open and close every modal dialog cleanly.
    for modal in [
        ActiveModal::Connect,
        ActiveModal::Settings,
        ActiveModal::MspOptions,
        ActiveModal::Shortcuts,
        ActiveModal::About,
    ] {
        harness.state_mut().modal_state.active = Some(modal);
        harness.run_steps(2);
    }
    harness.state_mut().modal_state.close();
    harness.run_steps(2);

    // Cycle every theme preset without errors.
    for &preset in ThemePreset::ALL {
        harness.state_mut().settings.theme = preset;
        harness.state_mut().palette = harness.state().settings.effective_palette();
        harness.run_steps(2);
    }

    // Verify search overlay + scroll lock + compact resize (820x540).
    harness.state_mut().terminal_states[WIN_MAIN].open_search();
    harness.state_mut().terminal_states[WIN_MAIN].search_query = "DRAGON".to_string();
    harness.state_mut().terminal_states[WIN_MAIN].search_dirty = true;
    harness.state_mut().terminal_states[WIN_MAIN].follow_tail = false;
    harness.state_mut().terminal_states[WIN_MAIN].unread_while_scrolled = 7;
    harness.set_size(Vec2::new(820.0, 540.0));
    harness.run_steps(3);
    assert!(!harness.state().terminal_states[WIN_MAIN].search_matches.is_empty());
}

#[test]
fn gui_password_masking_and_bpp_smart_client_rendering() {
    let mut app = WinTinApp::new_headless();
    app.engine
        .create_local_session("demo", "127.0.0.1", 4000)
        .unwrap();
    app.engine.submit_input("#bpp");
    app.engine.feed_mud_text(
        "demo",
        concat!(
            "BPP\r\nConfig\r\n1\r\nInventory\r\n2\r\nWear\r\nwear $1\r\nDrop\r\ndrop $1\r\nBPP\r\n",
            "BPP\r\nContent\r\nInventory\r\n2\r\nDragon Helmet\r\nhelmet\r\n3\r\nIron Rations\r\nrations\r\n2\r\nBPP\r\n",
            "Password: "
        ),
    );
    app.process_engine_events();
    assert!(app.engine.is_password_mode());

    app.settings.show_inspector = true;
    app.inspector_state.tab = InspectorTab::SmartClient;

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1120.0, 700.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(3);
    assert!(harness.query_by_label("Wear").is_some());
    assert_eq!(harness.query_all_by_label("Drop").count(), 2);
}

#[test]
fn gui_connect_modal_focus_typing_replace_and_custom_mud_connection() {
    // Bind a real loopback listener and keep accepted sockets alive until the test ends.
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

    // 1. Fresh install: last_host is empty, last_port is None (no slothmud pre-filled!).
    let mut app = WinTinApp::new_headless();
    app.input_state.request_focus = true;
    assert!(app.settings.last_host.is_empty());
    assert!(app.settings.last_port.is_none());

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    // Open Connect modal via Ctrl+K while bottom command bar had focus!
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run_steps(3);
    assert_eq!(
        harness.state().modal_state.active,
        Some(ActiveModal::Connect)
    );
    // Only ONE button labeled "Connect" should exist (Saved Profiles uses "Launch").
    assert_eq!(harness.query_all_by_label("Connect").count(), 1);
    assert_eq!(harness.query_all_by_label("Launch").count(), 1);

    // Immediately type custom host without clicking first -> must go to MUD Host, NOT bottom bar!
    harness.input_mut().events.push(egui::Event::Text("127.0.0.1".to_string()));
    harness.run_steps(2);
    assert_eq!(harness.state().modal_state.connect_host, "127.0.0.1");
    assert!(
        harness.state().input_state.text.is_empty(),
        "keystrokes must not leak into bottom command bar while Connect modal is open"
    );

    // Press Tab to move to Port, type local_port, press Enter to connect!
    harness.key_press(Key::Tab);
    harness.run_steps(2);
    harness
        .input_mut()
        .events
        .push(egui::Event::Text(local_port.to_string()));
    harness.run_steps(2);
    assert_eq!(
        harness.state().modal_state.connect_port,
        local_port.to_string()
    );

    harness.key_press(Key::Enter);
    harness.run_steps(3);

    // Must have closed modal and connected to 127.0.0.1:local_port (NEVER slothmud.org!).
    assert_eq!(harness.state().modal_state.active, None);
    let ses = harness
        .state()
        .engine
        .active_session()
        .expect("should have created custom session");
    assert_eq!(ses.host, "127.0.0.1");
    assert_eq!(ses.port, local_port);
    assert_ne!(ses.host, "slothmud.org");

    // 2. Simulate an existing config that previously had last_host = "slothmud.org" & port 6101:
    // Opening Connect should auto-select the old host so typing `127.0.0.1:<port>` replaces it immediately!
    harness.state_mut().settings.last_host = "slothmud.org".to_string();
    harness.state_mut().settings.last_port = Some(6101);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run_steps(3);
    assert_eq!(harness.state().modal_state.connect_host, "slothmud.org");

    let replacement = format!("127.0.0.1:{local_port}");
    harness
        .input_mut()
        .events
        .push(egui::Event::Text(replacement));
    harness.run_steps(2);
    assert_eq!(
        harness.state().modal_state.connect_host,
        format!("127.0.0.1:{local_port}"),
        "typing right after opening Connect must replace the auto-selected previous host"
    );

    harness.key_press(Key::Enter);
    harness.run_steps(3);
    assert_eq!(harness.state().modal_state.active, None);
    let ses2 = harness
        .state()
        .engine
        .active_session()
        .expect("second custom session should be active");
    assert_eq!(ses2.host, "127.0.0.1");
    assert_eq!(ses2.port, local_port);
    assert_eq!(harness.state().engine.sessions.len(), 2);

    drop(harness);
    let _ = stop_tx.send(());
    let _ = accept_handle.join();
}

#[test]
fn gui_inspector_priority_can_be_cleared_and_theme_input_contrast_is_distinct() {
    // Verify host:port parsing and auto-session naming helpers.
    assert_eq!(
        parse_connect_host_port("aardmud.org:23", "6101"),
        ("aardmud.org".to_string(), "23".to_string())
    );
    assert_eq!(
        parse_connect_host_port("play.mymud.net 4000", ""),
        ("play.mymud.net".to_string(), "4000".to_string())
    );
    assert_eq!(
        derive_default_session_name("", "aardmud.org", 1),
        "aardmud".to_string()
    );
    assert_eq!(
        derive_default_session_name("", "play.mymud.net", 1),
        "mymud".to_string()
    );
    assert_eq!(
        derive_default_session_name("", "127.0.0.1", 3),
        "ses3".to_string()
    );

    // Verify every theme preset gives real input text a brighter/distinct color from placeholder hint text.
    for &preset in ThemePreset::ALL {
        let vis = preset.palette().to_egui_visuals();
        assert_ne!(
            vis.widgets.inactive.fg_stroke.color,
            vis.weak_text_color(),
            "Theme {:?} must distinguish real TextEdit text from placeholder hint text",
            preset
        );
    }

    // Verify Priority (0-9) input in Inspector -> Definitions -> Actions can be cleared without snapping back to "5"!
    let mut app = WinTinApp::new_headless();
    app.settings.show_inspector = true;
    app.inspector_state.tab = InspectorTab::Definitions;
    app.inspector_state.category = DefCategory::Actions;
    app.inspector_state.edit_priority = "5".to_string();

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    // Clearing edit_priority must STAY empty across subsequent frames!
    harness.state_mut().inspector_state.edit_priority.clear();
    harness.run_steps(4);
    assert_eq!(
        harness.state().inspector_state.edit_priority,
        "",
        "Clearing Priority field must not immediately re-fill '5' on the next frame"
    );
}

/// Optional visual inspection render test: renders 6 key GUI states via headless
/// `wgpu` WARP software rasterizer into `WINTIN_RENDER_DIR` (if set) for pixel inspection.
#[test]
fn gui_render_visual_verification_pngs() {
    let out_dir = match std::env::var("WINTIN_RENDER_DIR") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => return,
    };
    std::fs::create_dir_all(&out_dir).unwrap();

    let render_case = |filename: &str, size: Vec2, setup: &dyn Fn(&mut WinTinApp)| {
        let mut app = WinTinApp::new_headless();
        populate_rich_mud_session(&mut app);
        setup(&mut app);

        let mut harness = Harness::builder()
            .with_size(size)
            .wgpu()
            .build_ui_state(
                |ui, state: &mut WinTinApp| {
                    state.render_ui(ui);
                },
                app,
            );

        harness.run_steps(4);
        let img = harness.render().expect("wgpu headless render should succeed");
        img.save(out_dir.join(filename))
            .expect("should save PNG render");
    };

    // 1. Main Midnight Obsidian workspace with ANSI colors, highlights, panels, tick & child tab
    render_case("01_main_dark_ansi.png", Vec2::new(1200.0, 760.0), &|_| {});

    // 2. Inspector drawer open on Definitions with Live Trigger Tester matching!
    render_case(
        "02_inspector_definitions.png",
        Vec2::new(1200.0, 760.0),
        &|app| {
            app.settings.show_inspector = true;
            app.inspector_state.tab = InspectorTab::Definitions;
            app.inspector_state.category = DefCategory::Actions;
            app.inspector_state.test_line = "Frost Wyrm hits you for 42 damage!".to_string();
        },
    );

    // 3. Quick Connect & Saved Profiles modal
    render_case("03_connect_modal.png", Vec2::new(1200.0, 760.0), &|app| {
        app.modal_state.open_connect(&app.settings);
    });

    // 4. Settings: Themes & 16-Color ANSI Palette modal
    render_case("04_settings_themes.png", Vec2::new(1200.0, 760.0), &|app| {
        app.modal_state.active = Some(ActiveModal::Settings);
    });

    // 5. Daylight Paper Light Theme + Ctrl+F Search Overlay + Scroll-Lock Pill
    render_case(
        "05_light_theme_search_scrolllock.png",
        Vec2::new(1200.0, 760.0),
        &|app| {
            app.settings.theme = ThemePreset::DaylightPaper;
            app.palette = app.settings.effective_palette();
            app.terminal_states[WIN_MAIN].open_search();
            app.terminal_states[WIN_MAIN].search_query = "DRAGON".to_string();
            app.terminal_states[WIN_MAIN].search_dirty = true;
            app.terminal_states[WIN_MAIN].follow_tail = false;
            app.terminal_states[WIN_MAIN].unread_while_scrolled = 12;
        },
    );

    // 6. Compact 860x580 window + Split Input Window + BPP Smart Client Inspector
    render_case(
        "06_compact_split_bpp.png",
        Vec2::new(860.0, 580.0),
        &|app| {
            app.engine.submit_input("#split");
            app.engine.submit_input("#bpp");
            app.engine.feed_mud_text(
                "sloth",
                "BPP\r\nConfig\r\n1\r\nInventory\r\n2\r\nWear\r\nwear $1\r\nExamine\r\nexamine $1\r\nBPP\r\n\
                 BPP\r\nContent\r\nInventory\r\n2\r\nDragon-Crested Helmet\r\nhelmet\r\n3\r\nScroll of Recall\r\nrecall\r\n2\r\nBPP\r\n",
            );
            app.process_engine_events();
            app.settings.show_inspector = true;
            app.inspector_state.tab = InspectorTab::SmartClient;
        },
    );
}
