//! Run one preset scenario and print its report:
//! `cargo run --release -p seedpipe-testkit --example sim_run -- seek_storm [seed] [check_every] [--json] [--legacy]`
//!
//! `--legacy` turns the fast-seeder behaviours off (`scenarios::legacy`), which
//! reproduces the 0.7.0 scheduler; `--no-seek-fixes` turns only the seek
//! switches off (`scenarios::without_seek_fixes`, the 6b0135a scheduler).
//!
//! `SEEK_OFF=rearm,rescue,crit,end,own` turns single seek switches off, `SEEK_ON=carry`
//! turns `seek_rate_carry` on.
//! `CAP_MIB=<n>` and `DUR=<secs>` in the environment override the preset's
//! cache cap and duration; `BURST_MIB=<n>` lets the cap burst up to n MiB
//! while a reader is download-bound (`Scenario::burst`), and
//! `BURST_SECS=<s>` sets the burst's readahead target in seconds.
//!
//! Presets: seek_storm, dup_mixed, large_pieces_small_cap, fifo_ignore_cancel,
//! zero_holders, dead_holder, random_mix, seq_download, hol_connected, hol_desktop,
//! hol_tv, uniform_slow_capped, burst_shrink, slow_swarm (64 MiB), seek_tv, seek_tv_open,
//! seek_desktop, seek_desktop_open.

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
    let make: fn(u64) -> seedpipe_testkit::Scenario = match name {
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
        "slow_swarm" => |s| scenarios::slow_swarm(s, 64 * 1024 * 1024),
        "seek_tv" => |s| scenarios::seek_tv(s, true),
        "seek_tv_open" => |s| scenarios::seek_tv(s, false),
        "seek_desktop" => |s| scenarios::seek_desktop(s, true),
        "seek_desktop_open" => |s| scenarios::seek_desktop(s, false),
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
    if args.iter().any(|a| a == "--no-seek-fixes") {
        scn = scenarios::without_seek_fixes(scn);
    }
    if let Some(m) = env_u64("CRIT_KIB") {
        scn.sched.critical_bytes = m * 1024;
    }
    if let Some(r) = std::env::var("OWN_RATIO").ok().and_then(|s| s.parse().ok()) {
        scn.sched.slow_eta_own = r;
    }
    // `SEEK_OFF=rearm,rescue,crit,end,own`: turn single seek switches off;
    // `SEEK_ON=carry` turns `seek_rate_carry` on.
    if std::env::var("SEEK_ON").is_ok_and(|v| v.split(',').any(|x| x == "carry")) {
        scn.sched.seek_rate_carry = true;
    }
    for off in std::env::var("SEEK_OFF").unwrap_or_default().split(',') {
        match off {
            "rearm" => scn.sched.urgent_rearm = false,
            "rescue" => scn.sched.seek_rescue = 0,
            "crit" => scn.sched.seek_critical_bytes = 0,
            "carry" => scn.sched.seek_rate_carry = false,
            "end" => scn.sched.range_end = false,
            "own" => scn.sched.slow_eta_own = 0.0,
            _ => {}
        }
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
