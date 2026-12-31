use std::time::Instant;
use wintin_core::screen::ScreenBuffer;
use wintin_core::WinTinEngine;

/// Heavy throughput stress test (run with `--release -- --nocapture` to inspect timings).
#[test]
fn perf_heavy_mud_stream_and_scrollback() {
    let mut engine = WinTinEngine::new();
    engine.create_local_session("mud", "localhost", 4000).unwrap();

    // Populate realistic power-user ruleset: 100 actions, 50 highlights, 30 subs, 20 antisubs.
    for i in 0..100 {
        engine.submit_input(&format!(
            "#action {{Trigger pattern {i} hits %0 for %1 damage}} {{#nop}}"
        ));
    }
    for i in 0..50 {
        engine.submit_input(&format!("#highlight {{yellow}} {{SPECIAL_TOKEN_{i}}}"));
    }
    for i in 0..30 {
        engine.submit_input(&format!("#sub {{obsolete_{i} %0}} {{modern_{i} %0}}"));
    }
    for i in 0..20 {
        engine.submit_input(&format!("#antisub {{protected_{i}}}"));
    }
    engine.drain_events();

    // Prepare 10,000 realistic ANSI lines (mix of normal, matching actions, highlights, subs).
    let mut payload = String::with_capacity(10_000 * 70);
    for i in 0..10_000 {
        if i % 50 == 0 {
            payload.push_str("\x1b[31mTrigger pattern 42 hits Dragon for 99 damage SPECIAL_TOKEN_7\r\n");
        } else if i % 37 == 0 {
            payload.push_str("\x1b[32mobsolete_12 sword glints in the dark\r\n");
        } else {
            payload.push_str("\x1b[37mYou walk along the mossy cavern corridor heading north.\r\n");
        }
    }

    let t0 = Instant::now();
    // Feed in realistic 2048-byte TCP chunks.
    for chunk in payload.as_bytes().chunks(2048) {
        engine.feed_mud_bytes("mud", chunk);
        engine.drain_events();
    }
    let stream_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t1 = Instant::now();
    let mut sb = ScreenBuffer::with_max_lines(200_000);
    for i in 0..50_000 {
        sb.append_str(&format!("\x1b[36m[{i:05}] \x1b[0mThe ancient dragon roars loudly!\r\n"));
    }
    let scroll_ms = t1.elapsed().as_secs_f64() * 1000.0;

    let t2 = Instant::now();
    let hits = sb.search("dragon", false);
    let search_ms = t2.elapsed().as_secs_f64() * 1000.0;

    assert_eq!(hits.len(), 50_000);
    eprintln!(
        "[PERF] 10k ANSI MUD lines (200 rules): {stream_ms:.2} ms | 50k ScreenBuffer append: {scroll_ms:.2} ms | 50k search: {search_ms:.2} ms"
    );
}
