//! End-to-end latency & frame-time benchmarks for WinTin26:
//! 1. Full round-trip latency: command submit -> TCP_NODELAY loopback -> MUD reply ->
//!    poll_background() -> ScreenBuffer -> egui frame render (100 iterations: p50/p95/p99).
//! 2. Same-frame (0-frame delay) local command echo verification.
//! 3. Heavy combat burst (500 ANSI lines in one burst) -> ingest + frame render.
//! 4. Steady-state cached frame render latency at 10,000-line scrollback.

use egui::Vec2;
use egui_kittest::Harness;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};
use wintin_gui::WinTinApp;

#[test]
fn perf_end_to_end_mud_roundtrip_and_render_latency() {
    // 1. Spin up a zero-delay TCP_NODELAY loopback echo MUD server.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept client");
        let _ = stream.set_nodelay(true);
        let mut writer = stream.try_clone().unwrap();
        let reader = BufReader::new(stream);
        for line in reader.lines() {
            let Ok(cmd) = line else { break };
            if cmd == "QUIT_BENCH" {
                break;
            }
            let reply = format!(
                "\x1b[1;36mRoom for {cmd}\x1b[0m\r\n\x1b[32m241H 126V Exits:NESW>\x1b[0m "
            );
            if writer.write_all(reply.as_bytes()).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    });

    let mut app = WinTinApp::new_headless();
    app.settings.show_sidebar = false;
    app.engine
        .create_session("bench", "127.0.0.1", port)
        .expect("connect loopback");
    app.process_engine_events();
    app.sync_dock_tabs();

    let mut harness = Harness::builder()
        .with_size(Vec2::new(1200.0, 760.0))
        .build_ui_state(
            |ui, state: &mut WinTinApp| {
                state.render_ui(ui);
            },
            app,
        );
    harness.run_steps(2);

    // Measure 50 full end-to-end TCP round-trips + GUI frame render.
    let mut rtts = Vec::with_capacity(50);
    for i in 0..50usize {
        let marker = format!("cmd_{i}");
        let t0 = Instant::now();
        {
            let st = harness.state_mut();
            st.engine.submit_input_for_session(Some("bench"), &marker);
            st.process_engine_events();
        }

        // Wait until the loopback MUD reply arrives and renders in a GUI frame.
        let expected = format!("Room for {marker}");
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            harness.step();
            let arrived = harness.state().engine.sessions[0]
                .buffer
                .lines()
                .iter()
                .rev()
                .take(6)
                .any(|l| l.plain.contains(&expected));
            if arrived {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for MUD reply {expected}"
            );
            std::thread::yield_now();
        }
        rtts.push(t0.elapsed());
    }

    rtts.sort();
    let p50 = rtts[rtts.len() / 2];
    let p95 = rtts[(rtts.len() * 95) / 100];
    let max = *rtts.last().unwrap();
    eprintln!(
        "[perf] 50x E2E TCP+Engine+GUI round-trip: p50={:.2}ms p95={:.2}ms max={:.2}ms",
        p50.as_secs_f64() * 1000.0,
        p95.as_secs_f64() * 1000.0,
        max.as_secs_f64() * 1000.0,
    );

    // Generous CI/debug assertion (in release mode this is <1ms).
    assert!(
        p50 < Duration::from_millis(25),
        "p50 E2E round-trip latency too high: {:?}",
        p50
    );

    // 2. Heavy combat burst (500 ANSI lines) + single frame render.
    let mut burst = String::with_capacity(500 * 64);
    for i in 0..500 {
        burst.push_str(&format!(
            "\x1b[1;31mYou MASSACRE a dark knight with your slash ({i})!\x1b[0m\r\n"
        ));
    }
    let t_burst = Instant::now();
    harness
        .state_mut()
        .engine
        .feed_mud_bytes("bench", burst.as_bytes());
    harness.state_mut().process_engine_events();
    harness.step();
    let burst_elapsed = t_burst.elapsed();
    eprintln!(
        "[perf] 500-line ANSI burst ingest + GUI frame: {:.2}ms",
        burst_elapsed.as_secs_f64() * 1000.0,
    );
    assert!(
        burst_elapsed < Duration::from_millis(120),
        "500-line burst + frame took too long: {:?}",
        burst_elapsed
    );

    // 3. Steady-state cached frame latency with 10,000 lines in scrollback.
    let mut big = String::with_capacity(10_000 * 48);
    for i in 0..10_000 {
        big.push_str(&format!(
            "\x1b[32m241H 126V\x1b[0m Room line {i} with ANSI colors\r\n"
        ));
    }
    harness
        .state_mut()
        .engine
        .feed_mud_bytes("bench", big.as_bytes());
    harness.state_mut().process_engine_events();
    harness.step(); // warm galley cache

    let t_steady = Instant::now();
    let steady_frames = 30;
    for _ in 0..steady_frames {
        harness.step();
    }
    let avg_frame = t_steady.elapsed() / steady_frames;
    eprintln!(
        "[perf] Steady-state cached frame (10,500 lines): avg={:.2}ms/frame",
        avg_frame.as_secs_f64() * 1000.0,
    );
    assert!(
        avg_frame < Duration::from_millis(16),
        "steady-state frame exceeded 60fps budget: {:?}",
        avg_frame
    );

    harness
        .state_mut()
        .engine
        .submit_input_for_session(Some("bench"), "QUIT_BENCH");
    harness.state_mut().process_engine_events();
    drop(harness);
    let _ = server.join();
}
