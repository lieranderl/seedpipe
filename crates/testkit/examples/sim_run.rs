//! Run one preset scenario and print its report:
//! `cargo run --release -p seedpipe-testkit --example sim_run -- seek_storm [seed] [check_every] [--json] [--legacy]`
//!
//! `--legacy` turns the fast-seeder behaviours off (`scenarios::legacy`), which
//! reproduces the 0.7.0 scheduler.
//!
//! `CAP_MIB=<n>` and `DUR=<secs>` in the environment override the preset's
//! cache cap and duration; `BURST_MIB=<n>` lets the cap burst up to n MiB
//! while a reader is download-bound (`Scenario::burst`), and
//! `BURST_SECS=<s>` sets the burst's readahead target in seconds.
//!
//! Presets: seek_storm, dup_mixed, large_pieces_small_cap, fifo_ignore_cancel,
//! zero_holders, dead_holder, random_mix, seq_download, hol_connected, hol_desktop,
//! hol_tv, uniform_slow_capped, burst_shrink.

use std::time::Instant;

use seedpipe_testkit::{run, scenarios};
use seedpipe_types::ticks;

/// A whole-number environment override, for sweeping a preset.
fn env_u64(key: &str) -> Option<u64> {
    std::env::var(key).ok()?.parse().ok()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let name = args.first().map_or("seek_storm", String::as_str);
    let seed = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let make = match name {
        "seek_storm" => scenarios::seek_storm,
        "dup_mixed" => scenarios::dup_mixed,
        "large_pieces_small_cap" => scenarios::large_pieces_small_cap,
        "fifo_ignore_cancel" => scenarios::fifo_ignore_cancel,
        "zero_holders" => scenarios::zero_holders,
        "dead_holder" => scenarios::dead_holder,
        "random_mix" => scenarios::random_mix,
        "seq_download" => scenarios::seq_download_small_pieces,
        "hol_connected" => scenarios::hol_connected,
        "hol_desktop" => scenarios::hol_desktop,
        "hol_tv" => scenarios::hol_tv,
        "uniform_slow_capped" => scenarios::uniform_slow_capped,
        "burst_shrink" => scenarios::burst_shrink,
        other => {
            eprintln!("unknown scenario {other}");
            std::process::exit(2);
        }
    };
    let mut scn = make(seed);
    if let Some(n) = args.get(2).and_then(|s| s.parse().ok()) {
        scn.limits.check_every = n;
    }
    scn.limits.strict = false;
    if let Some(mib) = env_u64("CAP_MIB") {
        scn = scn.cap(mib * 1024 * 1024);
    }
    if let Some(secs) = env_u64("DUR") {
        scn = scn.duration(ticks::secs(secs));
    }
    if let Some(mib) = env_u64("BURST_MIB") {
        scn = scn.burst(mib * 1024 * 1024);
    }
    if let (Some(b), Some(secs)) = (&mut scn.burst, env_u64("BURST_SECS")) {
        b.cfg.target_secs = secs as f64;
    }
    if args.iter().any(|a| a == "--legacy") {
        scn = scenarios::legacy(scn);
    }
    let t = Instant::now();
    let rep = run(&scn);
    let wall = t.elapsed();
    if args.iter().any(|a| a == "--json") {
        println!("{}", rep.to_json());
    } else {
        print!("{}", rep.summary());
        println!(
            "   wall {:.2}s, {:.2} µs/event",
            wall.as_secs_f64(),
            wall.as_secs_f64() * 1e6 / rep.events.max(1) as f64
        );
    }
}
