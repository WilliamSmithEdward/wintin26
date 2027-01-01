use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::net::TcpListener;
use std::path::PathBuf;
use wintin_core::ansi::AnsiColor;
use wintin_gui::dialogs::{ActiveModal, ProfileSelection};
use wintin_gui::panels::{DefCategory, InspectorTab};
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
}

#[test]
fn gui_renders_charcoal_chrome_inspector_modals_and_uia_nodes() {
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
    assert!(harness.query_by_label("Send").is_some());
    assert!(harness.query_by_label("+ Connect").is_some());
    assert!(harness.query_by_label("Inspector").is_none());
    assert!(harness.query_by_label("Command input (arctic)").is_some());
    assert!(harness.query_by_label("Session status (arctic)").is_some());
    assert!(harness.query_by_label("Terminal output (arctic)").is_some());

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

    harness.set_size(Vec2::new(820.0, 540.0));
    harness.run_steps(3);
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
fn gui_unified_connect_modal_launches_custom_mud_profile() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let local_port = listener.local_addr().unwrap().port();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let accept_handle = std::thread::spawn(move || {
        let mut sockets = Vec::new();
        if let Ok((stream, _)) = listener.accept() {
            sockets.push(stream);
        }
        let _ = stop_rx.recv();
        drop(sockets);
    });

    let mut app = WinTinApp::new_headless();
    app.settings.profiles.push(MudProfile {
        name: "MyMUD".to_string(),
        host: "127.0.0.1".to_string(),
        port: local_port,
        layer: ScriptLayer::default(),
        characters: vec![CharacterProfile {
            name: "Payne".to_string(),
            layer: ScriptLayer::default(),
        }],
    });

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    // Open unified Connect modal via Ctrl+K; no Quick Connect or Demo MUD clutter.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::K);
    harness.run_steps(2);
    assert_eq!(
        harness.state().modal_state.active,
        Some(ActiveModal::Connect)
    );
    assert!(harness.query_by_label("Demo MUD").is_none());
    assert!(harness.query_by_label("Quick Connect").is_none());

    // Select MyMUD -> Payne and launch!
    harness.state_mut().modal_state.profile_sel = Some(ProfileSelection::Character(1, 0));
    harness.run_steps(2);
    let spec = harness.state().settings.profiles[1].resolve_launch(
        &harness.state().settings.global,
        Some(0),
        false,
    );
    harness.state_mut().launch_spec(spec);
    harness.run_steps(2);

    let ses = harness
        .state()
        .engine
        .active_session()
        .expect("custom session should be active");
    assert_eq!(ses.name, "Payne");
    assert_eq!(ses.host, "127.0.0.1");
    assert_eq!(ses.port, local_port);
    assert_eq!(
        harness.state().session_titles.get(&ses.id).map(String::as_str),
        Some("MyMUD -> Payne")
    );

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
    assert_eq!(spec.display_title, "Arctic -> Lucia");
    assert_eq!(spec.script_files, vec!["arctic_base.tin", "lucia.tin"]);
    assert_eq!(
        spec.inline_commands,
        vec![
            "#alias {VK_NUMPAD8} {north}",
            "#alias {VK_NUMPAD2} {south}",
            "#alias {VK_NUMPAD4} {west}",
            "#alias {VK_NUMPAD6} {east}",
            "#alias {VK_ADD} {down}",
            "#alias {VK_SUBTRACT} {up}",
            "#alias {ga} {get all corpse}",
            "#var {role} {base}",
            "#var {role} {healer}",
            "#alias {ga} {get coins corpse}",
            "#alias {VK_NUMPAD8} {sneak;north}",
        ]
    );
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

    app.engine.submit_input_for_session(Some("lucia"), "cast cure");
    assert_eq!(app.engine.active_session_name(), Some("payne"));

    let lucia = &app.engine.sessions[app.engine.find_session_index("lucia").unwrap()];
    let payne = &app.engine.sessions[app.engine.find_session_index("payne").unwrap()];
    assert!(lucia.buffer.lines().iter().any(|l| l.plain == "cast cure"));
    assert!(!payne.buffer.lines().iter().any(|l| l.plain == "cast cure"));

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    let input_id = egui::Id::unique(("main_window", "wintin_command_input"));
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
}

#[test]
fn gui_inspector_priority_can_be_cleared_and_charcoal_visuals_are_consistent() {
    let vis = ThemePalette::charcoal().to_egui_visuals();
    assert_ne!(vis.widgets.inactive.fg_stroke.color, vis.weak_text_color());
    assert_eq!(vis.interact_cursor, Some(egui::CursorIcon::PointingHand));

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

    harness.state_mut().inspector_state.edit_priority.clear();
    harness.run_steps(4);
    assert_eq!(harness.state().inspector_state.edit_priority, "");
}

/// Optional visual inspection render test into `WINTIN_RENDER_DIR`.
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

    // Welcome screen (no active session, no Console tab)
    {
        let app = WinTinApp::new_headless();
        let mut harness = Harness::builder()
            .with_size(Vec2::new(1200.0, 760.0))
            .wgpu()
            .build_ui_state(
                |ui, state: &mut WinTinApp| {
                    state.render_ui(ui);
                },
                app,
            );
        harness.run_steps(4);
        assert!(harness.query_by_label("Console").is_none());
        let img = harness.render().expect("wgpu headless render should succeed");
        img.save(out_dir.join("00_welcome_charcoal.png"))
            .expect("should save PNG render");
    }

    render_case("01_main_charcoal.png", Vec2::new(1200.0, 760.0), &|_| {});

    render_case("03_connect_unified.png", Vec2::new(1200.0, 760.0), &|app| {
        app.settings.profiles.push(MudProfile {
            name: "Arctic".to_string(),
            host: "mud.arctic.org".to_string(),
            port: 2700,
            layer: ScriptLayer {
                script_file: "arctic.tin".to_string(),
                commands: "#alias {ga} {get all corpse}".to_string(),
            },
            characters: vec![
                CharacterProfile {
                    name: "Payne".to_string(),
                    layer: ScriptLayer {
                        script_file: String::new(),
                        commands: "#var {role} {tank}".to_string(),
                    },
                },
                CharacterProfile {
                    name: "Lucia".to_string(),
                    layer: ScriptLayer {
                        script_file: "lucia.tin".to_string(),
                        commands: "#var {role} {healer}".to_string(),
                    },
                },
            ],
        });
        app.modal_state.open_connect(&app.settings);
        app.modal_state.profile_sel = Some(ProfileSelection::Character(1, 1));
    });
}
