//! Per-peer breakdown of one scenario: `cargo run --release -p seedpipe-testkit --example sim_peers -- seq_download [seed]`.

use seedpipe_testkit::{run, scenarios};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seed = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut scn = match args.first().map_or("seq_download", String::as_str) {
        "seek_storm" => scenarios::seek_storm(seed),
        "dup_mixed" => scenarios::dup_mixed(seed),
        "parallel_download" => scenarios::parallel_download_small_pieces(seed),
        _ => scenarios::seq_download_small_pieces(seed),
    };
    scn.limits.strict = false;
    let secs = scn.duration as f64 / 1e6;
    let rates: Vec<u64> = scn.peers.iter().map(|p| p.rate).collect();
    let rtts: Vec<u64> = scn.peers.iter().map(|p| p.rtt / 1000).collect();
    let rep = if std::env::var_os("TRACE").is_some() {
        seedpipe_testkit::run_with(&scn, |g, c| Tracing {
            s: seedpipe_sched::Scheduler::new(g, c),
            next: 0,
        })
    } else {
        run(&scn)
    };
    print!("{}", rep.summary());
    println!(
        "read {:.1} MB in {secs:.0} s = {:.2} MB/s",
        rep.bytes.read_by_players as f64 / 1e6,
        rep.bytes.read_by_players as f64 / 1e6 / secs
    );
    println!("slot  offered_MBs  rtt_ms  got_MBs  util%  requests  refused  overflow");
    for (i, p) in rep.peers.iter().enumerate() {
        let got = p.bytes_sent as f64 / secs / 1e6;
        let offered = rates.get(i).copied().unwrap_or(0) as f64 / 1e6;
        println!(
            "{:>4}  {:>11.2}  {:>6}  {:>7.2}  {:>5.0}  {:>8}  {:>7}  {:>8}",
            i,
            offered,
            rtts.get(i).copied().unwrap_or(0),
            got,
            if offered > 0.0 {
                got / offered * 100.0
            } else {
                0.0
            },
            p.requests_received,
            p.refused,
            p.queue_overflow
        );
    }
}

/// Wraps the scheduler and prints its state every 2 simulated seconds.
pub struct Tracing {
    pub s: seedpipe_sched::Scheduler,
    pub next: u64,
}

impl seedpipe_testkit::driver::Driver for Tracing {
    fn on(
        &mut self,
        ev: seedpipe_sched::Event,
        now: u64,
        budget: &mut dyn seedpipe_types::SlabBudget,
        out: &mut Vec<seedpipe_sched::Command>,
    ) {
        self.s.on(ev, now, budget, out);
        if now >= self.next {
            self.next = now + 2_000_000;
            let (partials, resident) = self.s.piece_counts();
            let r = self
                .s
                .reader_info(seedpipe_types::ReaderId(0))
                .or_else(|| self.s.reader_info(seedpipe_types::ReaderId(1)));
            let pl = self.s.geometry().piece_len() as u64;
            let mut fast = String::new();
            for slot in [0u32, 1, 8] {
                if let Some(p) = self.s.peer_info(seedpipe_types::PeerSlot(slot)) {
                    fast.push_str(&format!(
                        " p{slot}:d{}w{}r{:.1}b{}t{}{}{}",
                        p.depth,
                        p.on_wire,
                        p.rate / 1e6,
                        p.base_lat.unwrap_or(0) / 1000,
                        p.rtt.unwrap_or(0) / 1000,
                        if p.slow_start { "ss" } else { "" },
                        if p.choked { "C" } else { "" }
                    ));
                }
            }
            let mut det = self.s.partial_detail();
            det.sort_unstable();
            let det: Vec<String> = det
                .iter()
                .take(6)
                .map(|(p, r, q, s)| format!("{p}:{r}/{q}/{s}"))
                .collect();
            let dbg = r.as_ref().map(|r| self.s.resident_debug(r.pos));
            println!("   resident(total,behind,protected,victims)={dbg:?}");
            println!(
                "t={:>5.1}s held={} partials={} resident={} {}{} | {}",
                now as f64 / 1e6,
                self.s.reserved_slabs(),
                partials,
                resident,
                r.map_or(String::new(), |r| format!(
                    "pos={} win={}MiB rate={:.1} crit{:?} urg{:?} ra{:?}",
                    r.pos / pl,
                    r.window >> 20,
                    r.rate_play / 1e6,
                    r.critical,
                    r.urgent,
                    r.readahead
                )),
                fast,
                det.join(" ")
            );
        }
    }
    fn next_wakeup(&self) -> Option<u64> {
        self.s.next_wakeup()
    }
    fn check_invariants(
        &self,
        budget: &dyn seedpipe_types::SlabBudget,
    ) -> Result<(), seedpipe_sched::Violation> {
        self.s.check_invariants(budget)
    }
}
