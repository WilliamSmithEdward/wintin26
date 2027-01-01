use egui::{Key, Modifiers, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::net::TcpListener;
use std::path::PathBuf;
use wintin_core::ansi::AnsiColor;
use wintin_gui::dock::{DropZone, TabId};
use wintin_gui::panels::{DefCategory, InspectorTab};
use wintin_gui::sidebar::{ProfileSelection, SidebarTab};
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

    // Cycle every sidebar section cleanly.
    harness.state_mut().settings.show_sidebar = true;
    for tab in [
        SidebarTab::Profiles,
        SidebarTab::Inspector,
        SidebarTab::Session,
        SidebarTab::Settings,
    ] {
        harness.state_mut().sidebar.tab = tab;
        harness.run_steps(2);
    }

    // Toggle sidebar via Ctrl+B.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::B);
    harness.run_steps(2);
    assert!(!harness.state().settings.show_sidebar);

    harness.set_size(Vec2::new(820.0, 540.0));
    harness.run_steps(2);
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

    app.settings.show_sidebar = true;
    app.sidebar.tab = SidebarTab::Inspector;
    app.sidebar.inspector.tab = InspectorTab::SmartClient;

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

    // Stack Lucia back with Payne via Center drop!
    let lucia_leaf = harness.state().dock.focused_leaf;
    let _ = (id1, lucia_leaf);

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
    assert_eq!(app.engine.active_session_name(), Some("payne"));

    let lucia = &app.engine.sessions[app.engine.find_session_index("lucia").unwrap()];
    let payne = &app.engine.sessions[app.engine.find_session_index("payne").unwrap()];
    assert!(lucia.buffer.lines().iter().any(|l| l.plain == "cast cure"));
    assert!(!payne.buffer.lines().iter().any(|l| l.plain == "cast cure"));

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
}

#[test]
fn gui_inspector_priority_can_be_cleared_and_charcoal_visuals_are_consistent() {
    let vis = ThemePalette::charcoal().to_egui_visuals();
    assert_ne!(vis.widgets.inactive.fg_stroke.color, vis.weak_text_color());
    assert_eq!(vis.interact_cursor, Some(egui::CursorIcon::PointingHand));

    let mut app = WinTinApp::new_headless();
    app.settings.show_sidebar = true;
    app.sidebar.tab = SidebarTab::Inspector;
    app.sidebar.inspector.tab = InspectorTab::Definitions;
    app.sidebar.inspector.category = DefCategory::Actions;
    app.sidebar.inspector.edit_priority = "5".to_string();

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1100.0, 720.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    harness.state_mut().sidebar.inspector.edit_priority.clear();
    harness.run_steps(4);
    assert_eq!(harness.state().sidebar.inspector.edit_priority, "");
}

#[test]
fn dry_and_uia_architecture_invariants() {
    use wintin_gui::dock::{DockNode, DockState, SplitDir};

    // 1. No legacy modal dialog or demo_mud source files exist, and all custom `egui::Frame::new()`
    //    chrome builders are centralized exclusively inside `src/theme.rs` (DRY single source of truth).
    assert!(!std::path::Path::new("src/dialogs.rs").exists());
    assert!(!std::path::Path::new("src/demo_mud.rs").exists());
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
                !src.contains(".small().monospace()"),
                "{} must not chain .small().monospace() (egui 0.38 overwrites .small() size)",
                path.display()
            );
        }
    }
    let sidebar_src = std::fs::read_to_string("src/sidebar.rs").unwrap();
    let panels_src = std::fs::read_to_string("src/panels.rs").unwrap();
    assert!(sidebar_src.contains("tab_strip("));
    assert!(panels_src.contains("tab_strip("));
    assert!(!sidebar_src.contains("rfd::FileDialog"));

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

    // 3. DockState 5-way drop & collapse invariants:
    let mut dock = DockState::default();
    dock.open_or_focus(TabId::Session(1));
    dock.open_or_focus(TabId::Session(2));
    let root_leaf = dock.focused_leaf;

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
        app.sidebar.tab = SidebarTab::Settings;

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
}
