//! Scenario tests from DESIGN §13.3, run against the real scheduler.
//!
//! Each test separates correctness checks (always fatal) from DESIGN targets
//! (marked `TARGET`; fatal unless `SEEDPIPE_SIM_TARGETS=warn`). Reports are printed
//! to stderr (`--nocapture` to see them). Golden values live in `tests/golden/`;
//! `SEEDPIPE_SIM_BLESS=1` records them, `SEEDPIPE_SIM_SEED=n` runs another seed
//! (golden checks then skipped), `SEEDPIPE_SIM_JSON_DIR=dir` writes JSON reports.

use std::path::PathBuf;

use seedpipe_testkit::check::{apply_env, dump_json, scenario_seed};
use seedpipe_testkit::{
    Action, Checks, LatencyStats, PlaySpec, Scenario, SimReport, run, scenarios,
};
use seedpipe_types::{Tick, ticks};

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{name}.json"))
}

fn ms(t: Tick) -> f64 {
    t as f64 / 1000.0
}

fn show(rep: &SimReport) {
    eprintln!("{}", rep.summary());
    dump_json(rep);
}

/// Checks every scenario shares.
fn common(c: &mut Checks, rep: &SimReport, expect_no_fail: bool) {
    c.clean(rep);
    if expect_no_fail {
        c.require(
            rep.fails.is_empty(),
            format!(
                "{} Fail command(s) although every piece has healthy holders",
                rep.fails.len()
            ),
        );
    }
}

#[test]
fn sim_seek_storm() {
    let (seed, use_golden) = scenario_seed();
    let rep = run(&apply_env(scenarios::seek_storm(seed)));
    show(&rep);
    let mut c = Checks::new("sim_seek_storm");
    common(&mut c, &rep, true);
    let s = rep.seek_stats();
    c.require(
        rep.seek_count() >= 20,
        format!("only {} seeks issued", rep.seek_count()),
    );
    c.target(
        s.count >= 20,
        format!(
            "TARGET: {} of {} seeks completed before the next one (want >= 20)",
            s.count,
            rep.seek_count()
        ),
    );
    c.target(
        rep.incomplete_seeks(false) == 0,
        format!(
            "TARGET: {} seek(s) never completed",
            rep.incomplete_seeks(false)
        ),
    );
    // Two absent pieces require 4 MiB over a 40 MB/s swarm plus 50 ms RTT.
    for (two_cold, limit_ms) in [(false, 150), (true, 200)] {
        let group = if two_cold {
            "two cold pieces"
        } else {
            "other seeks"
        };
        let stats = LatencyStats::from_samples(
            rep.seeks
                .iter()
                .filter(|sample| !sample.initial && (sample.cold_pieces == 2) == two_cold)
                .filter_map(|sample| sample.latency)
                .collect(),
        );
        if use_golden {
            c.require(stats.count > 0, format!("no completed samples for {group}"));
        }
        if stats.count > 0 {
            c.note(format!(
                "{group}: p50 {:.0} ms over {} seeks",
                ms(stats.p50),
                stats.count
            ));
            c.target(
                stats.p50 <= ticks::ms(limit_ms),
                format!(
                    "TARGET: {group} p50 {:.0} ms > {limit_ms} ms",
                    ms(stats.p50)
                ),
            );
        }
    }
    c.target(
        s.p90 <= ticks::ms(250),
        format!("TARGET: seek p90 {:.0} ms > 250 ms", ms(s.p90)),
    );
    // TARGET (§12 Waste): duplicates <= 5% in the seek storm.
    c.target(
        rep.dup_pct() <= 5.0,
        format!("TARGET: dup {:.2}% > 5% in the seek storm", rep.dup_pct()),
    );
    if use_golden {
        c.golden(&golden("sim_seek_storm"), &rep.golden_metrics(), 0.10);
    }
    c.finish();
}

#[test]
fn sim_dup_pct() {
    let (seed, use_golden) = scenario_seed();
    let rep = run(&apply_env(scenarios::dup_mixed(seed)));
    show(&rep);
    let mut c = Checks::new("sim_dup_pct");
    common(&mut c, &rep, true);
    // TARGET (§12 Waste): duplicates <= 3% of all bytes, cancelled-but-arrived <= 2%.
    c.target(
        rep.dup_pct() <= 3.0,
        format!("TARGET: dup {:.2}% > 3%", rep.dup_pct()),
    );
    c.target(
        rep.cancelled_arrived_pct() <= 2.0,
        format!(
            "TARGET: cancelled-but-arrived {:.2}% > 2%",
            rep.cancelled_arrived_pct()
        ),
    );
    c.target(
        rep.incomplete_seeks(false) == 0,
        format!(
            "TARGET: {} seek(s) never completed",
            rep.incomplete_seeks(false)
        ),
    );
    if use_golden {
        c.golden(&golden("sim_dup_pct"), &rep.golden_metrics(), 0.10);
    }
    c.finish();
}

#[test]
fn sim_large_pieces_small_cap() {
    let (seed, use_golden) = scenario_seed();
    let scn = apply_env(scenarios::large_pieces_small_cap(seed));
    let rep = run(&scn);
    show(&rep);
    let mut c = Checks::new("sim_large_pieces_small_cap");
    // `clean` includes the cap: payload <= 32 MiB, plus one 16 MiB piece for Critical.
    common(&mut c, &rep, true);
    // Progress: the 2 MB/s player must get most of its bytes (it plays ~60 s).
    let mib = rep.bytes.read_by_players / (1024 * 1024);
    c.target(mib >= 64, format!("TARGET: player read only {mib} MiB"));
    c.target(
        rep.incomplete_seeks(false) == 0,
        format!(
            "TARGET: {} seek(s) never completed",
            rep.incomplete_seeks(false)
        ),
    );
    // A closed reader that lingers must not starve the next one (regression: it
    // held its window and a seek waited out the 3 s linger).
    c.target(
        rep.readers.stalls == 0,
        format!("TARGET: {} stall(s) with 16 MiB pieces", rep.readers.stalls),
    );
    // TARGET (§12): 16 MiB-piece torrent seek p50 <= 0.8 s.
    let s = rep.seek_stats();
    c.target(
        s.p50 <= ticks::ms(800),
        format!(
            "TARGET: seek p50 {:.0} ms > 800 ms with 16 MiB pieces",
            ms(s.p50)
        ),
    );
    c.note(format!(
        "peak reservation {} MiB of a {} MiB cap",
        rep.peak_held_bytes() >> 20,
        rep.cap_bytes() >> 20
    ));
    if use_golden {
        c.golden(
            &golden("sim_large_pieces_small_cap"),
            &rep.golden_metrics(),
            0.10,
        );
    }
    c.finish();
}

#[test]
fn sim_parallel_large_pieces_small_cap() {
    const PIECE_BYTES: u64 = 16 * 1024 * 1024;
    let (seed, _) = scenario_seed();
    let mut scn = scenarios::reference_seeders(
        Scenario::new(
            "sim_parallel_large_pieces_small_cap",
            seed,
            PIECE_BYTES as u32,
            &[PIECE_BYTES; 4],
        )
        .cap(2 * PIECE_BYTES)
        .duration(ticks::secs(16)),
        8,
    );
    for player in 0..4 {
        scn = scn.player(PlaySpec::download()).at(
            ticks::secs(1) + ticks::ms(10 * u64::from(player)),
            Action::Open {
                player,
                file: player,
                off: 0,
            },
        );
    }
    let rep = run(&apply_env(scn));
    show(&rep);
    let mut c = Checks::new("sim_parallel_large_pieces_small_cap");
    common(&mut c, &rep, true);
    c.require(
        rep.memory.peak_partials >= 4,
        format!("peak {} parallel partials < 4", rep.memory.peak_partials),
    );
    c.require(
        rep.bytes.read_by_players == 4 * PIECE_BYTES,
        format!(
            "read {} of {} bytes",
            rep.bytes.read_by_players,
            4 * PIECE_BYTES
        ),
    );
    c.finish();
}

#[test]
fn sim_fifo_peers_ignore_cancel() {
    let (seed, use_golden) = scenario_seed();
    let rep = run(&apply_env(scenarios::fifo_ignore_cancel(seed)));
    show(&rep);
    let mut c = Checks::new("sim_fifo_peers_ignore_cancel");
    common(&mut c, &rep, true);
    // TARGET (§13.3): waste (dup + stale + abandoned) <= 5% of all bytes downloaded.
    c.target(
        rep.waste_pct() <= 5.0,
        format!("TARGET: waste {:.2}% > 5%", rep.waste_pct()),
    );
    c.target(
        rep.incomplete_seeks(false) == 0,
        format!(
            "TARGET: {} seek(s) never completed",
            rep.incomplete_seeks(false)
        ),
    );
    c.note(format!(
        "cancelled-but-arrived {:.2}%, seek p50 {:.0} ms",
        rep.cancelled_arrived_pct(),
        ms(rep.seek_stats().p50)
    ));
    if use_golden {
        c.golden(
            &golden("sim_fifo_peers_ignore_cancel"),
            &rep.golden_metrics(),
            0.10,
        );
    }
    c.finish();
}

/// The hole readers: a Fail for the reader that seeked into the hole within
/// stall_timeout + 1 s, and none for the reader in the healthy region.
fn hole_checks(name: &str, scn: &seedpipe_testkit::Scenario) {
    let rep = run(scn);
    show(&rep);
    let mut c = Checks::new(name);
    c.clean(&rep);
    let hole = rep
        .seeks
        .iter()
        .find(|s| !s.initial && s.opened_at == scenarios::HOLE_SEEK_AT);
    c.require(hole.is_some(), "the seek into the hole was not issued");
    let Some(hole) = hole else {
        c.finish();
        return;
    };
    let bound = scn.stall_timeout() + ticks::secs(1);
    let fail = rep.fails.iter().find(|f| f.reader == hole.reader);
    // TARGET (§10, §13.3): Fail within stall_timeout + 1 s of the reader's wait.
    match fail {
        Some(f) => {
            let after = f.at - hole.opened_at;
            c.target(
                after <= bound,
                format!(
                    "TARGET: Fail after {:.2} s > stall_timeout + 1 s = {:.2} s",
                    ms(after) / 1e3,
                    ms(bound) / 1e3
                ),
            );
            c.note(format!(
                "Fail {:?} {:.2} s after the seek",
                f.err,
                ms(after) / 1e3
            ));
        }
        None => c.target(
            false,
            format!(
                "TARGET: no Fail for the reader stuck in the hole within {:.1} s",
                ms(rep.sim_end - hole.opened_at) / 1e3
            ),
        ),
    }
    let others = rep.fails.iter().filter(|f| f.reader != hole.reader).count();
    c.target(
        others == 0,
        format!("TARGET: {others} Fail(s) for readers that had holders"),
    );
    // TARGET (§10 ladder): discovery is poked after 3 s of waiting.
    c.target(
        rep.commands.discovers > 0,
        "TARGET: no Discover while a reader waited with no holders",
    );
    c.finish();
}

#[test]
fn sim_zero_holders_fails_in_bound() {
    let (seed, _) = scenario_seed();
    hole_checks(
        "sim_zero_holders_fails_in_bound",
        &apply_env(scenarios::zero_holders(seed)),
    );
}

#[test]
fn sim_dead_holder_fails_in_bound() {
    let (seed, _) = scenario_seed();
    hole_checks(
        "sim_dead_holder_fails_in_bound",
        &apply_env(scenarios::dead_holder(seed)),
    );
}

/// A flat-out download on a real-swarm mix (one 25 MB/s peer, one 7 MB/s, many slow
/// ones with long RTTs), 256 KiB pieces, 64 MiB cap. Regression guard for the M3
/// fixes: deadlines at the real consumption rate, a deadline-aware slow rule, depth
/// from the windowed-max bandwidth, and in-flight cancels not counted as ignored.
#[test]
fn sim_seq_download() {
    let (seed, _) = scenario_seed();
    let mut scn = apply_env(scenarios::seq_download_small_pieces(seed));
    // 300k events: check invariants every 32nd to keep the suite fast.
    scn.limits.check_every = scn.limits.check_every.max(32);
    let secs = ticks::as_secs_f64(scn.duration);
    let rep = run(&scn);
    show(&rep);
    let mut c = Checks::new("sim_seq_download");
    common(&mut c, &rep, true);
    let mbs = rep.bytes.read_by_players as f64 / 1e6 / secs;
    c.note(format!("download {mbs:.1} MB/s of ~38 MB/s offered"));
    // Before the fixes this swarm gave about 6 MB/s; now 22-24 MB/s.
    c.target(
        mbs >= 15.0,
        format!("TARGET: download {mbs:.1} MB/s < 15 MB/s"),
    );
    c.finish();
}
