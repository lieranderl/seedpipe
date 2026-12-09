//! Multi-seed randomized simulation (DESIGN §13.3: many seeds per PR, more nightly).
//!
//! - `SEEDPIPE_SIM_SEEDS=n`      number of seeds (default 50)
//! - `SEEDPIPE_SIM_SEED_BASE=b`  first seed (default 0)
//! - `SEEDPIPE_SIM_SEED=s`       run only seed `s` (reproduce a failure)
//! - `SEEDPIPE_SIM_THREADS=t`    seeds run at once (default: the CPU count)
//!
//! Seeds listed in `tests/golden/regression_seeds.txt` always run too: add every
//! seed that ever failed there.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use seedpipe_testkit::check::{apply_env, dump_json};
use seedpipe_testkit::{Checks, SimReport, run, scenarios};
use seedpipe_types::ticks;

const MAX_WAIT_SECS: u64 = 19;

/// Stop starting new seeds after this many scheduler panics.
const MAX_PANICS: usize = 3;

/// Run every seed, `threads` at a time (each simulation is single-threaded and
/// independent). Results come back in seed order; a seed not run (after
/// `MAX_PANICS`) is `None`.
fn run_seeds(seeds: &[u64], threads: usize) -> Vec<Option<Result<SimReport, String>>> {
    let next = AtomicUsize::new(0);
    let panics = AtomicUsize::new(0);
    let mut out: Vec<Option<Result<SimReport, String>>> = (0..seeds.len()).map(|_| None).collect();
    let done = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads.clamp(1, seeds.len().max(1)))
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= seeds.len() || panics.load(Ordering::Relaxed) >= MAX_PANICS {
                            return mine;
                        }
                        let scn = apply_env(scenarios::random_mix(seeds[i]));
                        let result = catch_unwind(AssertUnwindSafe(|| run(&scn))).map_err(|p| {
                            panics.fetch_add(1, Ordering::Relaxed);
                            p.downcast_ref::<&str>()
                                .map(|s| s.to_string())
                                .or_else(|| p.downcast_ref::<String>().cloned())
                                .unwrap_or_default()
                        });
                        mine.push((i, result));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().expect("seed worker"))
            .collect::<Vec<_>>()
    });
    for (i, result) in done {
        out[i] = Some(result);
    }
    out
}

fn env_u64(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok())
}

fn regression_seeds() -> Vec<u64> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join("regression_seeds.txt");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .filter_map(|l| l.parse().ok())
        .collect()
}

#[test]
fn sim_random_seeds() {
    let seeds: Vec<u64> = match env_u64("SEEDPIPE_SIM_SEED") {
        Some(s) => vec![s],
        None => {
            let n = env_u64("SEEDPIPE_SIM_SEEDS").unwrap_or(50);
            let base = env_u64("SEEDPIPE_SIM_SEED_BASE").unwrap_or(0);
            let mut v: Vec<u64> = (base..base + n).collect();
            for s in regression_seeds() {
                if !v.contains(&s) {
                    v.push(s);
                }
            }
            v
        }
    };
    let threads = env_u64("SEEDPIPE_SIM_THREADS")
        .and_then(|t| usize::try_from(t).ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let results = run_seeds(&seeds, threads);
    let mut c = Checks::new("sim_random_seeds");
    let mut failed: Vec<u64> = Vec::new();
    let mut ran = 0;
    for (&seed, result) in seeds.iter().zip(results) {
        let Some(result) = result else {
            continue;
        };
        ran += 1;
        let rep = match result {
            Ok(rep) => rep,
            Err(msg) => {
                c.require(false, format!("seed {seed}: scheduler panicked: {msg}"));
                failed.push(seed);
                continue;
            }
        };
        dump_json(&rep);
        let before = rep.correctness_failures().len();
        c.clean(&rep);
        // M0 randomized gate (§12): peer 0 is a healthy holder.
        let too_long = rep.readers.max_wait > ticks::secs(MAX_WAIT_SECS);
        c.target(
            rep.fails.is_empty(),
            format!(
                "[seed {seed}] TARGET: {} Fail(s) with a healthy holder present",
                rep.fails.len()
            ),
        );
        c.target(
            !too_long,
            format!("[seed {seed}] TARGET: a reader waited {:.3} s (> {MAX_WAIT_SECS} s) with a healthy holder", rep.readers.max_wait as f64 / 1e6),
        );
        if before > 0 || !rep.fails.is_empty() || too_long {
            eprintln!("{}", rep.summary());
            failed.push(seed);
        }
    }
    if !failed.is_empty() {
        eprintln!(
            "failing seeds: {failed:?}\nreproduce: SEEDPIPE_SIM_SEED=<seed> cargo test -p seedpipe-testkit --test sim_seeds -- --nocapture\nand add the seed to tests/golden/regression_seeds.txt"
        );
    }
    if ran < seeds.len() {
        c.note(format!(
            "stopped after {MAX_PANICS} panics: {} seed(s) not run",
            seeds.len() - ran
        ));
    }
    eprintln!(
        "ran {ran} of {} seed(s) on {} thread(s)",
        seeds.len(),
        threads.clamp(1, seeds.len().max(1))
    );
    c.finish();
}
