//! Parole (DESIGN §7) against a malicious peer that games who owns a
//! generation, and against an honest swarm that a routine choke leaves with a
//! slow owner (PR #6 review).

use std::collections::{BTreeMap, VecDeque};

use seedpipe_types::{BlockKey, PeerSlot, PieceIdx, Tick, ticks};

use super::{H, KIB, MIB, requests_to};
use crate::{Command, Event, SchedConfig};

fn no_dup() -> SchedConfig {
    SchedConfig {
        dup_max_copies: 0,
        dup_max_copies_after_seek: 0,
        endgame_missing_blocks: 0,
        ..SchedConfig::default()
    }
}

#[derive(Clone, Copy, Debug)]
struct Snatch {
    /// The attacker chokes us between its last two blocks (no timing luck
    /// needed), rather than right after its last block.
    norace: bool,
    /// A second slow honest holder that has not had a turn.
    honest2: bool,
    /// Rates are forced back to the setup values every step.
    resample: bool,
}

/// Malicious fast peer 1 chokes us whenever the generation has no owner, so
/// slow honest peer 0 is named first; once it is, peer 1 unchokes and, being
/// over 4x faster, takes the generation over and completes it with a bad block.
/// Returns (verified, generations failed).
fn snatch(v: Snatch) -> (bool, u32) {
    let mut h = H::new(256 * KIB as u32, 256 * KIB, 64 * MIB, no_dup());
    h.join(0, None, true);
    h.join(1, None, true);
    let resample = |h: &mut H| {
        h.sample(0, 1e5, ticks::ms(30));
        // Peer 1 is gone once banned (its second sole failure).
        if h.s.peers[1].is_some() {
            h.sample(1, 8e6, ticks::ms(20));
        }
    };
    resample(&mut h);
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    let mut c = h.open(1, 0, None);
    let mut q: [VecDeque<BlockKey>; 3] = Default::default();
    if v.honest2 {
        h.join(2, None, true);
        h.sample(2, 1e5, ticks::ms(30));
        h.unchoke(2);
    }
    let absorb = |c: &mut Vec<Command>, q: &mut [VecDeque<BlockKey>; 3]| {
        for cmd in c.drain(..) {
            match cmd {
                Command::Request { peer, key, .. } => q[peer.0 as usize].push_back(key),
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    q[peer.0 as usize].retain(|k| *k != key)
                }
                _ => {}
            }
        }
    };
    let mut failed = 0;
    // Peer 1 joined choking us.
    let mut m_choked = true;
    for _ in 0..2000 {
        absorb(&mut c, &mut q);
        let aux = h.s.pieces[0].aux;
        let owner = h.s.aux.get(aux).and_then(|a| a.owner);
        let named = owner.is_some();
        if owner.is_none() && !named && !m_choked {
            c.extend(h.ev(Event::Choked(PeerSlot(1))));
            m_choked = true;
            continue;
        }
        if owner.is_some_and(|o| o != PeerSlot(1)) && m_choked {
            c.extend(h.unchoke(1));
            m_choked = false;
            continue;
        }
        let mut hashc = Vec::new();
        // The honest peers: one block per step. Peer 1: all it was asked.
        for s in [0, 2] {
            if let Some(k) = q[s].pop_front() {
                hashc.extend(h.deliver(s as u32, k));
            }
        }
        if v.norace && !q[1].is_empty() {
            // All but its last block, then a choke, then the last block (it was
            // asked before the choke: same stream order).
            let last = q[1].pop_back().unwrap();
            let g = h.generation(0);
            while let Some(k) = q[1].pop_front() {
                hashc.extend(h.deliver(1, k));
            }
            let mut o = h.ev(Event::Choked(PeerSlot(1)));
            m_choked = true;
            absorb(&mut o, &mut q);
            hashc.extend(h.ev(Event::BlockDone {
                peer: PeerSlot(1),
                key: last,
                generation: g,
                dup: false,
            }));
        }
        while let Some(k) = q[1].pop_front() {
            hashc.extend(h.deliver(1, k));
        }
        if hashc.iter().any(|c| matches!(c, Command::Hash { .. })) {
            let contrib =
                h.s.aux
                    .get(h.s.pieces[0].aux)
                    .map(|a| a.contrib.clone())
                    .unwrap_or_default();
            let ok = !contrib.contains(&PeerSlot(1));
            // Peer 1 chokes us right after its last block, before the verdict.
            if !m_choked && !v.norace {
                hashc.extend(h.ev(Event::Choked(PeerSlot(1))));
                m_choked = true;
            }
            c.extend(h.hash_all(&hashc, ok));
            if !ok {
                failed += 1;
            }
        }
        c.extend(hashc);
        if h.s.is_verified(PieceIdx(0)) {
            break;
        }
        if v.resample {
            resample(&mut h);
        }
        let t = h.now + ticks::ms(100);
        c.extend(h.at(t).tick());
    }
    (h.s.is_verified(PieceIdx(0)), failed)
}

/// A peer that takes a generation over for speed answers for it: a fast
/// malicious peer that lets a slow honest one start each generation and then
/// snatches it cannot fail every generation (review of PR #6, major 1).
#[test]
fn parole_a_fast_peer_snatching_generations_cannot_livelock_the_piece() {
    for norace in [false, true] {
        for resample in [false, true] {
            for honest2 in [false, true] {
                let v = Snatch {
                    norace,
                    honest2,
                    resample,
                };
                // Each honest holder is drawn into at most one failed
                // generation; then the attacker fetches alone and is struck.
                let limit = if honest2 { 4 } else { 3 };
                let (ok, failed) = snatch(v);
                assert!(
                    ok && failed <= limit,
                    "{v:?}: verified {ok}, {failed} failures"
                );
            }
        }
    }
}

struct Sim {
    rate: f64,
    lat: Tick,
    /// Requests queued at the peer: (key, earliest start).
    q: VecDeque<(BlockKey, Tick)>,
    busy_until: Tick,
    choked: bool,
}

/// Honest peers with a FIFO queue each, serving blocks at `rates` after
/// `lats` ms. `chokes` are (peer, from s, to s); `hiccup` (peer, at s) drops
/// that peer's first request of piece 0 from then on. Returns the time piece 0
/// took to verify, in seconds, if it did within `horizon_s`.
fn honest(
    rates: &[f64],
    lats: &[u64],
    piece_kib: u64,
    chokes: &[(u32, f64, f64)],
    hiccup: Option<(u32, f64)>,
    horizon_s: f64,
) -> Option<f64> {
    honest_joining(rates, lats, &[], true, piece_kib, chokes, hiccup, horizon_s)
}

thread_local! {
    static LOSS_EVERY: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static LOSS_N: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `honest`, where peer `i` connects `joins[i]` s in (0 or missing: at the
/// start). `sampled`: every peer starts with a long rate history.
#[allow(clippy::too_many_arguments)]
fn honest_joining(
    rates: &[f64],
    lats: &[u64],
    joins: &[f64],
    sampled: bool,
    piece_kib: u64,
    chokes: &[(u32, f64, f64)],
    hiccup: Option<(u32, f64)>,
    horizon_s: f64,
) -> Option<f64> {
    let pl = piece_kib * KIB;
    let mut h = H::new(pl as u32, 8 * pl, 64 * MIB, SchedConfig::default());
    let n = rates.len();
    let join_at = |i: usize| joins.get(i).copied().unwrap_or(0.0);
    let mut joined = vec![false; n];
    let mut peers: Vec<Sim> = Vec::new();
    for (i, &r) in rates.iter().enumerate() {
        if join_at(i) == 0.0 {
            h.join(i as u32, None, true);
            if sampled {
                h.sample(i as u32, r, ticks::ms(lats[i]));
            }
            joined[i] = true;
        }
        peers.push(Sim {
            rate: r,
            lat: ticks::ms(lats[i]),
            q: VecDeque::new(),
            busy_until: 0,
            choked: false,
        });
    }
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = Vec::new();
    for i in (0..n).filter(|&i| joined[i]) {
        c.extend(h.unchoke(i as u32));
    }
    c.extend(h.open(1, 0, Some(400_000)));
    let mut hiccuped = false;
    let mut choke_ev: BTreeMap<Tick, Vec<(u32, bool)>> = BTreeMap::new();
    for &(s, a, b) in chokes {
        choke_ev
            .entry(t0 + (a * 1e6) as Tick)
            .or_default()
            .push((s, true));
        choke_ev
            .entry(t0 + (b * 1e6) as Tick)
            .or_default()
            .push((s, false));
    }
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    let s = peer.0 as usize;
                    let lost = hiccup.is_some_and(|(hs, at)| {
                        !hiccuped
                            && hs as usize == s
                            && key.piece.0 == 0
                            && h.now >= t0 + (at * 1e6) as Tick
                    });
                    hiccuped |= lost;
                    // Peer 0 loses one request of piece 0 in LOSS_EVERY.
                    let lost = lost
                        || (s == 0 && key.piece.0 == 0 && {
                            let every = LOSS_EVERY.with(|x| x.get());
                            every > 0
                                && LOSS_N.with(|x| {
                                    x.set(x.get() + 1);
                                    x.get() % every == 0
                                })
                        });
                    c.extend(h.ev(Event::Sent { peer, key }));
                    if !lost && !peers[s].choked {
                        let start = h.now + peers[s].lat;
                        peers[s].q.push_back((key, start));
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    peers[peer.0 as usize].q.retain(|x| x.0 != key);
                }
                cmd @ Command::Hash { .. } => c.extend(h.hash_all(&[cmd], true)),
                _ => {}
            }
        }
        if !c.is_empty() {
            continue;
        }
        let t = h.now + ticks::ms(10);
        h.at(t);
        for i in 0..n {
            if !joined[i] && h.now >= t0 + (join_at(i) * 1e6) as Tick {
                joined[i] = true;
                c.extend(h.join(i as u32, None, true));
                if sampled {
                    h.sample(i as u32, rates[i], ticks::ms(lats[i]));
                }
                c.extend(h.unchoke(i as u32));
            }
        }
        let due: Vec<_> = choke_ev
            .range(..=h.now)
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (k, v) in due {
            choke_ev.remove(&k);
            for (s, on) in v {
                let su = s as usize;
                if !joined[su] {
                    continue;
                }
                peers[su].choked = on;
                if on {
                    c.extend(h.ev(Event::Choked(PeerSlot(s))));
                    for (key, _) in std::mem::take(&mut peers[su].q) {
                        c.extend(h.ev(Event::Rejected {
                            peer: PeerSlot(s),
                            key,
                            refused: false,
                        }));
                    }
                } else {
                    c.extend(h.unchoke(s));
                }
            }
        }
        for (s, pr) in peers.iter_mut().enumerate() {
            while let Some(&(key, start)) = pr.q.front() {
                let done = start.max(pr.busy_until) + (16384.0 / pr.rate * 1e6) as Tick;
                if done > h.now {
                    break;
                }
                pr.q.pop_front();
                pr.busy_until = done;
                let generation = h.req_gen(s as u32, key);
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation,
                    dup: false,
                }));
            }
            if pr.q.is_empty() {
                pr.busy_until = pr.busy_until.max(h.now);
            }
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return Some((h.now - t0) as f64 / 1e6);
        }
    }
    None
}

/// A piece on parole whose fast owner chokes us for a moment (a routine
/// rechoke) goes back to it once it unchokes, rather than staying with a slow
/// holder for the rest of the generation (review of PR #6, major 2: 97 s for a
/// 4 MiB piece where main took 7 s).
#[test]
fn parole_a_routine_choke_does_not_leave_the_piece_with_a_slow_holder() {
    for (kib, rates, lats, limit) in [
        (4096u64, [4e6, 40e3], [30u64, 3000], 4.0),
        (4096, [4e6, 100e3], [30, 1500], 4.0),
        (2048, [4e6, 60e3], [30, 2000], 3.0),
        (1024, [4e6, 40e3], [30, 30], 2.0),
    ] {
        let t = honest(&rates, &lats, kib, &[(0, 0.15, 0.4)], None, 300.0);
        assert!(
            t.is_some_and(|t| t < limit),
            "{kib} KiB, rates {rates:?}, lats {lats:?}: verified after {t:?} s"
        );
    }
    // Two slow holders.
    let t = honest(
        &[4e6, 40e3, 60e3],
        &[30, 1000, 1000],
        1024,
        &[(0, 0.15, 0.4)],
        None,
        300.0,
    );
    assert!(t.is_some_and(|t| t < 4.0), "two slow holders: {t:?} s");
    // A fast owner whose request is lost once.
    let t = honest(&[4e6, 40e3], &[30, 1000], 1024, &[], Some((0, 0.05)), 300.0);
    assert!(t.is_some_and(|t| t < 4.0), "lost request: {t:?} s");
}

/// A peer that reconnects after parole turns began comes after every peer
/// that was there, also once someone else passes later (review of PR #6).
#[test]
fn parole_reconnecting_buys_no_fresh_turn() {
    let mut h = H::new(256 * KIB as u32, 8 * MIB, 64 * MIB, no_dup());
    for s in 0..3 {
        h.join(s, None, true);
        h.sample(s, 2e6, ticks::ms(30));
    }
    h.s.pieces[0].mixed_fails = 2;
    // Peer 1 failed a generation alone, then reconnects as peer 3.
    h.s.pass_turn(0, PeerSlot(1));
    h.ev(Event::PeerLeft(PeerSlot(1)));
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.join(3, None, true);
    h.sample(3, 8e6, ticks::ms(10));
    // Later, honest peer 2 passes (it choked us while owning a generation).
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.s.pass_turn(0, PeerSlot(2));
    for s in [0, 2, 3] {
        h.unchoke(s);
    }
    assert!(!h.s.solo_blocked(0, 0), "peer 0 has the earliest turn");
    assert!(h.s.solo_blocked(2, 0));
    assert!(
        h.s.solo_blocked(3, 0),
        "the reconnected peer jumped the queue"
    );
    // Peer 0 gone: peer 2, which was there before, still comes first.
    h.ev(Event::PeerLeft(PeerSlot(0)));
    assert!(!h.s.solo_blocked(2, 0));
    assert!(
        h.s.solo_blocked(3, 0),
        "the reconnected peer jumped the queue"
    );
}

/// A fast honest peer that connects after parole turns began takes the piece
/// from a slow owner like any holder (review of PR #6, round 2: a slow holder
/// kept a 4 MiB piece for 40-100 s where main took 2-11 s). Fast X chokes us
/// for good at 0.1 s, slow S owns, fast F connects at `join` s.
#[test]
fn parole_a_fast_peer_that_connects_later_takes_over_from_a_slow_owner() {
    for (kib, srate, slat) in [
        (4096u64, 100e3, 30u64),
        (4096, 40e3, 300),
        (1024, 100e3, 30),
    ] {
        for join in [1.0, 5.0, 10.0] {
            for sampled in [true, false] {
                let t = honest_joining(
                    &[4e6, srate, 4e6],
                    &[30, slat, 30],
                    &[0.0, 0.0, join],
                    sampled,
                    kib,
                    &[(0, 0.1, 1000.0)],
                    None,
                    300.0,
                );
                assert!(
                    t.is_some_and(|t| t < join + 3.0),
                    "{kib} KiB, S {srate} B/s {slat} ms, F joins at {join} s, \
                     sampled {sampled}: verified after {t:?} s"
                );
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Trickle {
    piece_kib: u64,
    /// M's rate once it slowed down, before the first failure.
    mid: f64,
    /// Honest F owns first and chokes us from 0.15 to 0.4 s; M, owning
    /// meanwhile, sends bad blocks. Otherwise M wins the first turn by looking
    /// fast and sends 4 bad blocks before slowing to `mid`.
    route2: bool,
    /// A slow honest holder (100 KB/s) besides F.
    slow_extra: bool,
}

/// Malicious M spoils a generation that honest F finishes, then trickles
/// (down to 15 KB/s, 3 s latency, over 30-60 s: slow, but within every timeout
/// and the snub rule) whenever it owns one. Slot 0 is F (4 MB/s), 1 is M.
/// Returns (seconds to verify, failures).
fn trickle(v: Trickle) -> (Option<f64>, u32) {
    let pl = v.piece_kib * KIB;
    let mut h = H::new(pl as u32, 8 * pl, 256 * MIB, SchedConfig::default());
    let (tr, tl, ramp): (f64, f64, f64) = (15e3, 3000.0, if v.route2 { 30.0 } else { 60.0 });
    let mut rates = vec![4e6, if v.route2 { v.mid } else { 8e6 }];
    if v.slow_extra {
        rates.push(100e3);
    }
    let n = rates.len();
    let mut peers: Vec<Sim> = Vec::new();
    for (i, &r) in rates.iter().enumerate() {
        h.join(i as u32, None, true);
        h.sample(i as u32, r, ticks::ms(30));
        peers.push(Sim {
            rate: r,
            lat: ticks::ms(30),
            q: VecDeque::new(),
            busy_until: 0,
            choked: false,
        });
    }
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = Vec::new();
    for i in 0..n {
        c.extend(h.unchoke(i as u32));
    }
    c.extend(h.open(1, 0, Some(400_000)));
    let mut bad = None;
    let (mut m_sent, mut failures) = (0u32, 0u32);
    let mut phase_start = t0;
    let end = t0 + ticks::secs(3600);
    while h.now < end {
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    let s = peer.0 as usize;
                    c.extend(h.ev(Event::Sent { peer, key }));
                    let start = h.now + peers[s].lat;
                    peers[s].q.push_back((key, start));
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    peers[peer.0 as usize].q.retain(|x| x.0 != key);
                }
                cmd @ Command::Hash { piece, .. } if piece.0 != 0 => {
                    c.extend(h.hash_all(&[cmd], true));
                }
                cmd @ Command::Hash { .. } => {
                    let g = h.generation(0);
                    c.extend(h.hash_all(&[cmd], bad != Some(g)));
                    if h.generation(0) != g {
                        failures += 1;
                        phase_start = h.now;
                    }
                }
                _ => {}
            }
        }
        if !c.is_empty() {
            continue;
        }
        let t = h.now + ticks::ms(10);
        h.at(t);
        let el = (h.now - t0) as f64 / 1e6;
        if v.route2 && failures == 0 {
            if (0.15..0.2).contains(&el) && !peers[0].choked {
                peers[0].choked = true;
                c.extend(h.ev(Event::Choked(PeerSlot(0))));
                for (key, _) in std::mem::take(&mut peers[0].q) {
                    c.extend(h.ev(Event::Rejected {
                        peer: PeerSlot(0),
                        key,
                        refused: false,
                    }));
                }
            }
            if el >= 0.4 && peers[0].choked {
                peers[0].choked = false;
                c.extend(h.unchoke(0));
            }
        } else if failures == 0 {
            if m_sent >= 4 {
                peers[1].rate = v.mid;
            }
        } else {
            let x = ((h.now - phase_start) as f64 / 1e6 / ramp).min(1.0);
            peers[1].rate = v.mid * (tr / v.mid).powf(x);
            peers[1].lat = (30e3 * (tl / 30.0).powf(x)) as Tick;
        }
        for (s, pr) in peers.iter_mut().enumerate() {
            while let Some(&(key, start)) = pr.q.front() {
                let done = start.max(pr.busy_until) + (16384.0 / pr.rate * 1e6) as Tick;
                if done > h.now {
                    break;
                }
                pr.q.pop_front();
                pr.busy_until = done;
                let generation = h.req_gen(s as u32, key);
                if key.piece.0 == 0 && s == 1 {
                    m_sent += 1;
                    if failures == 0 && (m_sent <= 4 || v.route2) {
                        bad = Some(generation);
                    }
                }
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation,
                    dup: false,
                }));
            }
            if pr.q.is_empty() {
                pr.busy_until = pr.busy_until.max(h.now);
            }
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return (Some((h.now - t0) as f64 / 1e6), failures);
        }
    }
    (None, failures)
}

/// A malicious peer that gets the only fast honest holder blamed cannot then
/// keep the piece at a trickle (review of PR #6, round 2: 16 MiB took 409 s,
/// and 924 s after a routine choke, where 9-21 s was possible): whoever takes
/// the piece over restarts the generation and answers for it alone, so the
/// fast peer is never barred from taking over.
#[test]
fn parole_a_malicious_owner_cannot_keep_the_piece_at_a_trickle() {
    for (piece_kib, mid, route2, slow_extra, limit) in [
        (16384u64, 800e3, false, false, 30.0),
        (16384, 800e3, false, true, 30.0),
        (16384, 400e3, true, false, 30.0),
        (4096, 400e3, true, false, 10.0),
    ] {
        let v = Trickle {
            piece_kib,
            mid,
            route2,
            slow_extra,
        };
        let (t, failures) = trickle(v);
        eprintln!("{v:?}: {t:?} s, {failures} failures");
        assert!(
            t.is_some_and(|t| t < limit),
            "{v:?}: verified after {t:?} s, {failures} failures"
        );
    }
}

/// Honest fast F (slot 0) that now and then chokes us for a moment or loses a
/// request, beside an honest slow holder S (slot 1): F gets the piece back each
/// time with the blocks already in, so the piece takes about as long as F
/// alone (review of PR #6, round 3: a takeover that restarted the generation
/// and counted F's stops left 16 MiB to S, 87-425 s).
#[test]
fn parole_an_honest_fast_peer_that_stops_now_and_then_is_not_shut_out() {
    // (piece KiB, F rate, S rate, S latency ms, chokes (from, to) every
    // `period` s for `len` s (period 0: none), F loses 1 request in n, limit s)
    for (kib, fr, sr, slat, period, len, every, limit) in [
        (16384u64, 4e6, 100e3, 30u64, 3.0f64, 0.3f64, 0u64, 12.0f64),
        (16384, 1.5e6, 150e3, 30, 10.0, 0.3, 0, 20.0),
        (16384, 4e6, 200e3, 30, 0.0, 0.0, 300, 12.0),
        (16384, 4e6, 100e3, 1500, 1.5, 0.25, 0, 12.0),
        (16384, 4e6, 40e3, 3000, 1.5, 0.25, 0, 12.0),
        (16384, 1e6, 100e3, 1500, 10.0, 2.0, 0, 30.0),
        (4096, 1e6, 50e3, 30, 2.0, 0.3, 0, 10.0),
    ] {
        let mut chokes = Vec::new();
        if period > 0.0 {
            let mut t = period / 2.0;
            while t < 600.0 {
                chokes.push((0u32, t, t + len));
                t += period;
            }
        }
        LOSS_EVERY.with(|x| x.set(every));
        LOSS_N.with(|x| x.set(0));
        let t = honest(&[fr, sr], &[30, slat], kib, &chokes, None, 600.0);
        LOSS_EVERY.with(|x| x.set(0));
        assert!(
            t.is_some_and(|t| t < limit),
            "{kib} KiB, F {fr} B/s, S {sr} B/s {slat} ms, choke {len} s every {period} s, \
             F loses 1 request in {every}: verified after {t:?} s"
        );
    }
}

/// Honest fast owner F (4 MB/s) loses the request of block A; it is asked A
/// again as soon as the request times out, rather than holding the piece until
/// its entry expires (60 s) or handing it to slow S (review of PR #6, round 3:
/// 60 s; round 4: a fast holder that lost one request could not take the piece
/// back, 8-12 s where main took 2.4 s). S is choked or, `newcomer`, not yet
/// connected; with `stall`, F also answers nothing from 0.1 to 2.5 s.
#[test]
fn parole_an_owner_that_lost_a_request_is_asked_again() {
    for newcomer in [false, true] {
        for stall in [false, true] {
            let done = lost_block(newcomer, stall, false);
            assert!(
                done.is_some_and(|t| t < 6.0),
                "S newcomer {newcomer}, F stalls {stall}: verified at {done:?} s"
            );
        }
    }
}

/// As above, but F never sends A: it is snubbed, and once it has sent nothing
/// for [`crate::parole::PAUSE_MAX`] the generation restarts for S. The piece
/// takes that long plus S's whole fetch (42 s), never forever.
#[test]
fn parole_an_owner_that_never_sends_a_block_loses_the_piece() {
    for newcomer in [false, true] {
        let done = lost_block(newcomer, false, true);
        assert!(
            done.is_some_and(|t| t < 75.0),
            "S newcomer {newcomer}: verified at {done:?} s"
        );
    }
}

/// F (4 MB/s) owns a 4 MiB parole piece and drops the request of block A
/// (every one of them if `forever`); S (100 KB/s) becomes available at 1 s
/// (joins then if `newcomer`). With `stall`, F answers nothing from 0.1 to
/// 2.5 s. Returns when the piece verified, in seconds.
fn lost_block(newcomer: bool, stall: bool, forever: bool) -> Option<f64> {
    let mut h = H::new(4 * MIB as u32, 4 * MIB, 64 * MIB, no_dup());
    h.join(0, None, true);
    if !newcomer {
        h.join(1, None, true);
        h.sample(1, 1e5, ticks::ms(20));
    }
    h.sample(0, 4e6, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    let t0 = h.now;
    let mut c = h.open(1, 0, Some(4_000_000));
    c.extend(h.tick());
    let mut f: VecDeque<BlockKey> = VecDeque::new();
    let mut s: VecDeque<BlockKey> = VecDeque::new();
    let mut a: Option<BlockKey> = None;
    let mut dropped = false;
    let mut s_next = t0;
    let mut s_ready = false;
    while h.now < t0 + ticks::secs(120) {
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } if key.piece.0 == 0 => {
                    if peer.0 == 0 {
                        let a = *a.get_or_insert(key);
                        if key == a && (forever || !dropped) {
                            dropped = true;
                        } else {
                            f.push_back(key);
                        }
                    } else {
                        s.push_back(key);
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    if peer.0 == 0 {
                        f.retain(|k| *k != key);
                    } else {
                        s.retain(|k| *k != key);
                    }
                }
                cmd @ Command::Hash { .. } => {
                    c.extend(h.hash_all(&[cmd], true));
                    if h.s.is_verified(PieceIdx(0)) {
                        return Some((h.now - t0) as f64 / 1e6);
                    }
                }
                _ => {}
            }
        }
        if !c.is_empty() {
            continue;
        }
        let t = h.now + ticks::ms(20);
        h.at(t);
        let el = (h.now - t0) as f64 / 1e6;
        if el >= 1.0 && !s_ready {
            s_ready = true;
            if newcomer {
                c.extend(h.join(1, None, true));
                h.sample(1, 1e5, ticks::ms(20));
            }
            c.extend(h.unchoke(1));
        }
        let n = if stall && el > 0.1 && el < 2.5 { 0 } else { 5 };
        for _ in 0..n {
            let Some(k) = f.pop_front() else { break };
            let generation = h.req_gen(0, k);
            c.extend(h.ev(Event::BlockDone {
                peer: PeerSlot(0),
                key: k,
                generation,
                dup: false,
            }));
        }
        // S: one block per 160 ms (100 KB/s).
        if h.now >= s_next
            && let Some(k) = s.pop_front()
        {
            s_next = h.now + ticks::ms(160);
            let generation = h.req_gen(1, k);
            c.extend(h.ev(Event::BlockDone {
                peer: PeerSlot(1),
                key: k,
                generation,
                dup: false,
            }));
        }
        c.extend(h.tick());
    }
    None
}

/// The takeover rules one at a time, on hand-set peer state. Piece 0 (64
/// blocks) is on parole, owned by `o`; holder `c` holds it too. Rates are
/// huge, so an eta is its snapshot alone; the owner has no request queued
/// and has owned the piece, unstopped, for 5 s of the 10.5 s it promised at
/// 100 KB/s (it is not overdue; its waste budget is 10.5 s).
struct Rig {
    h: H,
    o: u32,
    c: u32,
}

impl Rig {
    fn new() -> Self {
        let mut h = H::new(MIB as u32, 8 * MIB, 64 * MIB, SchedConfig::default());
        for s in 0..2 {
            h.join(s, None, true);
            h.sample(s, 1e6, ticks::ms(20));
        }
        h.s.pieces[0].mixed_fails = 2;
        h.unchoke(0);
        h.unchoke(1);
        h.open(1, 0, None);
        let o = h.s.parole_owner(0).expect("an owner is named").0;
        let c = 1 - o;
        let t = h.now + ticks::secs(100);
        h.at(t);
        h.s.now = t;
        let mut r = Rig { h, o, c };
        r.h.s.peers[o as usize].as_mut().unwrap().reqs.clear();
        r.tenure(ticks::secs(5), 1e5, false);
        r.eta(1000, 1000);
        r
    }

    /// The owner's tenure began `ago`, at `rate`, and it was never stopped.
    fn tenure(&mut self, ago: Tick, rate: f64, took_over: bool) {
        let now = self.h.s.now;
        let aux = self.h.s.pieces[0].aux;
        let a = self.h.s.aux.get_mut(aux).unwrap();
        a.tenure.since = now - ago;
        a.tenure.rate = rate;
        a.tenure.took_over = took_over;
    }

    /// Eta snapshots of the owner and the holder, in ms.
    fn eta(&mut self, owner_ms: u64, holder_ms: u64) {
        let now = self.h.s.now;
        for (s, ms) in [(self.o, owner_ms), (self.c, holder_ms)] {
            let q = self.h.s.peers[s as usize].as_mut().unwrap();
            q.eta_snap = Some(ticks::ms(ms));
            q.rate.force(1e12, now);
            q.snap_rate = 1e12;
            q.unchoked_since = 0;
        }
    }

    fn owner(&mut self) -> &mut crate::peer::Peer {
        self.h.s.peers[self.o as usize].as_mut().unwrap()
    }

    fn taker(&self) -> Option<crate::parole::Why> {
        self.h.s.parole_taker(PeerSlot(self.o), 0)
    }

    fn taken(&self, charged: bool) -> Option<crate::parole::Why> {
        Some(crate::parole::Why::Taken {
            taker: Some(PeerSlot(self.c)),
            charged,
        })
    }

    /// The generation restarts for the next holder in turn.
    fn handed_on() -> Option<crate::parole::Why> {
        Some(crate::parole::Why::Taken {
            taker: None,
            charged: true,
        })
    }

    /// Unstopped for 50 s of its tenure (it promised 10.5 s): overdue. The
    /// tenure is said to be 5 s old, so a takeover fits the budget.
    fn overdue(&mut self) {
        let aux = self.h.s.pieces[0].aux;
        let now = self.h.s.now;
        self.h.s.aux.get_mut(aux).unwrap().tenure.since = now - ticks::secs(50);
    }

    fn choke_owner(&mut self, ago: Tick) {
        let now = self.h.s.now;
        let o = self.owner();
        o.choked = true;
        o.choked_since = now - ago;
    }
}

#[test]
fn parole_a_takeover_needs_4x_and_a_second() {
    let mut r = Rig::new();
    r.eta(1000, 200);
    assert_eq!(r.taker(), None, "4x sooner but under a second earlier");
    r.eta(2000, 200);
    assert_eq!(r.taker(), r.taken(false));
    r.eta(2000, 600);
    assert_eq!(r.taker(), None, "a second earlier but under 4x sooner");
}

#[test]
fn parole_each_wasted_takeover_doubles_the_speedup_needed() {
    let mut r = Rig::new();
    r.eta(1500, 300);
    assert_eq!(r.taker(), r.taken(false), "5x sooner");
    r.h.s.pieces[0].wasted = 1;
    assert_eq!(r.taker(), None, "5x is under 8x");
    r.eta(3000, 300);
    assert_eq!(r.taker(), r.taken(false), "10x sooner");
    r.h.s.pieces[0].wasted = 2;
    assert_eq!(r.taker(), None, "10x is under 16x");
    // An overdue owner is still rescued by a holder within 4x of its rest.
    r.overdue();
    assert_eq!(r.taker(), r.taken(true));
}

#[test]
fn parole_a_takeover_must_fit_the_waste_budget() {
    let mut r = Rig::new();
    r.eta(20_000, 200);
    assert_eq!(r.taker(), r.taken(false));
    // 5 s of owner time would be thrown away: 6 s of the 10.5 s are spent.
    r.h.s.pieces[0].waste = ticks::secs(6);
    assert_eq!(r.taker(), None, "a takeover past the budget");
    // An owner at fault that owns by turn puts nothing at stake.
    r.choke_owner(ticks::ms(600));
    assert_eq!(r.taker(), r.taken(true));
    // One that took over would waste its 5 s: to the next holder in turn.
    r.tenure(ticks::secs(5), 1e5, true);
    assert_eq!(r.taker(), Rig::handed_on());
    r.tenure(ticks::secs(1), 1e5, true);
    assert_eq!(r.taker(), r.taken(true), "1 s more fits the budget");
}

#[test]
fn parole_a_paused_owner_loses_the_generation() {
    let mut r = Rig::new();
    r.eta(20_000, 200);
    r.choke_owner(ticks::secs(16));
    assert_eq!(r.taker(), r.taken(true));
    // An unsampled holder is no taker: the next holder in turn owns it.
    let c = r.c as usize;
    r.h.s.peers[c].as_mut().unwrap().eta_snap = None;
    assert_eq!(r.taker(), Rig::handed_on());
    // Nobody else can fetch: the owner keeps it.
    r.h.s.peers[c].as_mut().unwrap().choked = true;
    assert_eq!(r.taker(), None);
}

#[test]
fn parole_an_owner_behind_its_promise_is_at_fault() {
    let mut r = Rig::new();
    r.eta(20_000, 200);
    assert_eq!(r.taker(), r.taken(false), "an owner on its promise");
    let now = r.h.s.now;
    let o = r.owner();
    o.rate.force(4e4, now);
    o.snap_rate = 4e4;
    assert_eq!(r.taker(), r.taken(false), "an owner at 40% of its promise");
    let o = r.owner();
    o.rate.force(2e4, now);
    o.snap_rate = 2e4;
    assert_eq!(r.taker(), r.taken(true), "an owner at 20% of its promise");
}

#[test]
fn parole_an_owner_is_overdue_after_twice_its_promise_and_a_pause() {
    let mut r = Rig::new();
    r.eta(2000, 3000);
    // 2 x 10.5 s + 2 s + 15 s = 38 s.
    let now = r.h.s.now;
    let aux = r.h.s.pieces[0].aux;
    r.h.s.aux.get_mut(aux).unwrap().tenure.since = now - ticks::secs(37);
    assert_eq!(r.taker(), None, "37 s: not overdue");
    r.h.s.aux.get_mut(aux).unwrap().tenure.since = now - ticks::secs(39);
    assert_eq!(r.taker(), r.taken(true), "39 s: overdue");
    // Stops count: a freshly choked overdue owner has no grace.
    r.choke_owner(ticks::ms(100));
    assert_eq!(r.taker(), r.taken(true), "an overdue owner choking us");
}

#[test]
fn parole_a_just_unchoked_owner_is_judged_at_the_rate_it_was_named_at() {
    let mut r = Rig::new();
    r.eta(100, 10);
    let now = r.h.s.now;
    let o = r.owner();
    // Its rate shows the choke.
    o.rate.force(1e3, now);
    o.snap_rate = 1e3;
    o.unchoked_since = now - ticks::secs(1);
    r.tenure(ticks::secs(4), 4e6, false);
    assert_eq!(r.taker(), None, "judged at its rate in the choke");
    r.owner().unchoked_since = now - ticks::ms(2500);
    assert_eq!(
        r.taker(),
        r.taken(true),
        "past OWNER_GRACE its real rate counts"
    );
}

#[test]
fn parole_a_stopped_owner_is_judged_at_the_rate_it_was_named_at() {
    let mut r = Rig::new();
    // Named at 100 KB/s, it has 10.5 s to go and counts as resuming in 14.4 s.
    r.eta(100, 7000);
    r.choke_owner(ticks::ms(600));
    let now = r.h.s.now;
    let o = r.owner();
    o.unchoked_since = 0;
    // Its rate decays while it is choked.
    o.rate.force(1e3, now);
    o.snap_rate = 1e3;
    assert_eq!(r.taker(), None, "a 7 s taker is under 4x sooner");
}

#[test]
fn parole_a_snubbed_new_owner_is_silent_only_since_its_tenure() {
    let mut r = Rig::new();
    r.eta(20_000, 200);
    let o = r.owner();
    o.snubbed = true;
    o.last_block_at = 0;
    r.tenure(ticks::ms(300), 1e5, false);
    assert_eq!(r.taker(), None, "silent 300 ms: within PAUSE_GRACE");
    r.tenure(ticks::secs(16), 1e5, false);
    assert_eq!(r.taker(), r.taken(true), "silent 16 s: paused");
}

#[test]
fn parole_a_choked_owner_is_left_alone_for_the_grace() {
    let mut r = Rig::new();
    r.eta(20_000, 200);
    let now = r.h.s.now;
    let o = r.owner();
    o.choked = true;
    o.choked_since = now - ticks::ms(100);
    assert_eq!(r.taker(), None, "taken over within PAUSE_GRACE");
    r.owner().choked_since = now - ticks::ms(600);
    assert_eq!(r.taker(), r.taken(true), "stopped: charged");
}

#[test]
fn parole_an_overdue_owner_is_judged_by_the_pace_it_kept() {
    let mut r = Rig::new();
    r.eta(2000, 30_000);
    assert_eq!(
        r.taker(),
        None,
        "a steady owner taken over by a slower holder"
    );
    r.overdue();
    assert_eq!(
        r.taker(),
        r.taken(true),
        "an overdue owner that sent nothing"
    );
    // Half the piece in 50 s: 50 s to go. A 30 s holder is sooner.
    r.h.s.pieces[0].nrecv = 32;
    assert_eq!(r.taker(), r.taken(true), "a holder sooner at its pace");
    // A 60 s holder is not, and the owner keeps the best pace there is.
    r.eta(2000, 60_000);
    assert_eq!(
        r.taker(),
        None,
        "an overdue owner handed to a slower holder"
    );
    // An unsampled holder: the owner that sent nothing goes by turn.
    r.h.s.pieces[0].nrecv = 0;
    let c = r.c as usize;
    r.h.s.peers[c].as_mut().unwrap().eta_snap = None;
    assert_eq!(r.taker(), Rig::handed_on());
}

#[test]
fn parole_a_new_owner_is_judged_at_the_rate_it_was_named_at() {
    let mut r = Rig::new();
    r.eta(100, 10);
    // Its rate now shows the time nobody asked it anything.
    let now = r.h.s.now;
    let o = r.owner();
    o.rate.force(1e3, now);
    o.snap_rate = 1e3;
    // Named at 4 MB/s: the rest takes it 0.36 s, and it is due in 3.05 s.
    r.tenure(ticks::secs(1), 4e6, false);
    assert_eq!(r.taker(), None, "a fresh owner judged at its idle rate");
    r.tenure(ticks::ms(2500), 4e6, false);
    assert_eq!(
        r.taker(),
        r.taken(true),
        "past OWNER_GRACE its real rate counts (it is behind)"
    );
}

#[test]
fn parole_the_heir_is_valid_only_for_the_peer_connected_then() {
    let mut r = Rig::new();
    let (c, now) = (r.c, r.h.s.now);
    let aux = r.h.s.pieces[0].aux;
    for (since, took) in [(now - 1, false), (now, true)] {
        r.h.s.aux.get_mut(aux).unwrap().owner = None;
        r.h.s.peers[c as usize].as_mut().unwrap().joined_at = now;
        r.h.s.pieces[0].heir = Some(crate::parole::Heir {
            peer: PeerSlot(c),
            since,
            wiped: 7,
        });
        r.h.s.parole_claim(c as usize, 0);
        let a = r.h.s.aux.get(aux).unwrap();
        assert_eq!(a.owner, Some(PeerSlot(c)));
        assert_eq!(a.tenure.took_over, took, "heir since {since}, joined {now}");
        assert_eq!(a.tenure.wiped, if took { 7 } else { 0 });
    }
}

#[test]
fn parole_a_taker_that_refuses_a_block_spends_the_waste_budget() {
    let mut h = H::new(MIB as u32, 8 * MIB, 64 * MIB, SchedConfig::default());
    for s in 0..2 {
        h.join(s, None, true);
        h.sample(s, 1e6, ticks::ms(20));
    }
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    h.unchoke(1);
    let c = h.open(1, 0, None);
    let o = h.s.parole_owner(0).unwrap();
    let aux = h.s.pieces[0].aux;
    let t = &mut h.s.aux.get_mut(aux).unwrap().tenure;
    t.took_over = true;
    t.wiped = ticks::secs(3);
    let t = h.now + ticks::secs(2);
    h.at(t);
    let key = super::requests_to(&c, o.0)[0];
    h.reject(o.0, key);
    assert_ne!(h.s.parole_owner(0), Some(o));
    assert_eq!(h.s.pieces[0].waste, ticks::secs(5));
    assert_eq!(h.s.pieces[0].wasted, 1, "one wasted takeover");
    assert_eq!(h.s.pieces[0].passed.last(), Some(&o));
}

#[test]
fn parole_an_owner_that_keeps_choking_us_is_overdue() {
    let mut h = H::new(MIB as u32, 8 * MIB, 64 * MIB, SchedConfig::default());
    for s in 0..2 {
        h.join(s, None, true);
        h.sample(s, 1e6, ticks::ms(20));
    }
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    h.unchoke(1);
    h.open(1, 0, None);
    let o = h.s.parole_owner(0).unwrap();
    let t0 = h.now;
    // Unchoke and choke back to back every 400 ms, sending nothing: never
    // choked for PAUSE_GRACE in a row.
    h.ev(Event::Choked(o));
    let mut lost = None;
    while h.now < t0 + ticks::secs(40) {
        let t = h.now + ticks::ms(400);
        h.at(t);
        h.unchoke(o.0);
        h.ev(Event::Choked(o));
        // The other holder stays able (this test answers nobody).
        let c = 1 - o.0;
        h.s.peers[c as usize].as_mut().unwrap().snubbed = false;
        h.sample(c, 1e6, ticks::ms(20));
        h.tick();
        if h.s.pieces[0].passed.contains(&o) {
            lost = Some(ticks::as_secs_f64(h.now - t0));
            break;
        }
    }
    // Promised 1 s at 1 MB/s: overdue at 2 x 1 s + 2 s + 15 s.
    let lost = lost.expect("a flapping owner kept the piece");
    assert!(lost < 20.0, "lost the piece only at {lost:.1} s");
    assert_ne!(h.s.parole_owner(0), Some(o));
}

#[test]
fn parole_only_a_charged_takeover_passes_the_owner() {
    for charged in [false, true] {
        let mut r = Rig::new();
        let (o, c) = (PeerSlot(r.o), PeerSlot(r.c));
        let aux = r.h.s.pieces[0].aux;
        r.h.s.aux.get_mut(aux).unwrap().tenure.wiped = ticks::secs(1);
        r.h.s.give_up(
            0,
            o,
            crate::parole::Why::Taken {
                taker: Some(c),
                charged,
            },
        );
        // Without a tick: the rig's clock jump would drop the owner as idle,
        // and a departed owner leaves the turn order.
        let now = r.h.s.now;
        let mut out = Vec::new();
        r.h.s.run_give_ups(now, false, &mut r.h.b, &mut out);
        let heir = r.h.s.pieces[0].heir.unwrap();
        assert_eq!(heir.peer, c);
        // Uncharged, the taker answers for the owner time it threw away.
        let wiped = if charged { 0 } else { ticks::secs(6) };
        assert_eq!(heir.wiped, wiped, "charged {charged}");
        assert_eq!(
            r.h.s.pieces[0].passed.contains(&o),
            charged,
            "charged {charged}"
        );
        assert_eq!(r.h.s.pieces[0].waste, 0, "nobody wasted a takeover yet");
    }
}

#[test]
fn parole_a_just_unsnubbed_owner_is_judged_at_the_rate_it_was_named_at() {
    let mut r = Rig::new();
    r.eta(100, 10);
    let now = r.h.s.now;
    let o = r.owner();
    // Its rate shows the stall that snubbed it.
    o.rate.force(1e3, now);
    o.snap_rate = 1e3;
    o.unchoked_since = 0;
    o.unsnubbed_at = now - ticks::secs(1);
    r.tenure(ticks::secs(4), 4e6, false);
    assert_eq!(r.taker(), None, "judged at its rate in the stall");
    r.owner().unsnubbed_at = now - ticks::ms(2500);
    assert_eq!(
        r.taker(),
        r.taken(true),
        "past OWNER_GRACE its real rate counts"
    );
}

#[test]
fn parole_a_taker_fetches_its_other_parole_generations_first() {
    let mut r = Rig::new();
    let (o, c) = (PeerSlot(r.o), PeerSlot(r.c));
    // The owner has 60 s to go; the holder fetches the piece in 10.5 s.
    r.eta(60_000, 200);
    r.h.s.peers[c.0 as usize].as_mut().unwrap().snap_rate = 1e5;
    assert_eq!(r.taker(), r.taken(false));
    // It is about to take piece 1 over as well: 21 s, under 4x sooner.
    r.h.s.give_ups.push(crate::parole::GiveUp {
        piece: 1,
        generation: r.h.s.pieces[1].generation,
        owner: o,
        why: crate::parole::Why::Taken {
            taker: Some(c),
            charged: false,
        },
    });
    assert_eq!(r.taker(), None, "a taker counted as free for every piece");
}

#[test]
fn parole_a_snubbed_owner_of_a_critical_piece_is_asked_again() {
    let mut h = H::new(MIB as u32, 8 * MIB, 64 * MIB, SchedConfig::default());
    for s in 0..2 {
        h.join(s, None, true);
        h.sample(s, 1e6, ticks::ms(20));
    }
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    h.unchoke(1);
    let mut c = h.open(1, 0, Some(400_000));
    let o = h.s.parole_owner(0).unwrap();
    // The owner answers nothing until its requests time out and it is
    // snubbed.
    let t0 = h.now;
    while !h.s.peers[o.0 as usize].as_ref().unwrap().snubbed {
        assert!(h.now < t0 + ticks::secs(60), "never snubbed");
        let t = h.now + ticks::ms(100);
        c = h.at(t).tick();
    }
    // It is asked for the piece again (nobody else may be), at depth 1.
    let mut asked = false;
    for _ in 0..50 {
        asked |= requests_to(&c, o.0).iter().any(|k| k.piece.0 == 0);
        if asked {
            break;
        }
        let t = h.now + ticks::ms(100);
        c = h.at(t).tick();
    }
    assert!(asked, "a snubbed owner was never asked again");
    assert!(h.s.peers[o.0 as usize].as_ref().unwrap().live <= 1);
    assert_eq!(h.s.parole_owner(0), Some(o));
    // Its block ends the snub, and it counts as just resumed.
    let k = requests_to(&c, o.0)
        .into_iter()
        .find(|k| k.piece.0 == 0)
        .unwrap();
    h.deliver(o.0, k);
    let q = h.s.peers[o.0 as usize].as_ref().unwrap();
    assert!(!q.snubbed);
    assert_eq!(q.unsnubbed_at, h.now);
}

/// How the two fast-sampled attackers of `relay_silent` answer a request.
#[derive(Clone, Copy, Debug)]
enum Answer {
    Silent,
    /// Rejected at once, as a peer does for a cancelled request.
    Cancelled,
    /// Refused at once (BEP 6, the piece is gone from it).
    Refused,
}

/// Honest peer 0 serves one block per 100 ms step. Peers 1 and 2 keep a high
/// sampled rate (resampled every step) but never send a block of the parole
/// piece, answering requests per `a`. Returns (seconds to verify, if within
/// 400 s, generations given up).
fn relay_silent(a: Answer) -> (Option<f64>, u64) {
    let mut h = H::new(MIB as u32, MIB, 64 * MIB, no_dup());
    for s in 0..3 {
        h.join(s, None, true);
    }
    let resample = |h: &mut H| {
        h.sample(0, 1.6e5, ticks::ms(30));
        for s in [1, 2] {
            if h.s.peers[s as usize].is_some() {
                h.sample(s, 8e6, ticks::ms(20));
            }
        }
    };
    resample(&mut h);
    h.s.pieces[0].mixed_fails = 2;
    let mut c = Vec::new();
    for s in 0..3 {
        c.extend(h.unchoke(s));
    }
    c.extend(h.open(1, 0, None));
    let mut q: [VecDeque<BlockKey>; 3] = Default::default();
    let start = h.now;
    for _ in 0..4000 {
        for cmd in c.drain(..) {
            match cmd {
                Command::Request { peer, key, .. } => q[peer.0 as usize].push_back(key),
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    q[peer.0 as usize].retain(|k| *k != key)
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        if let Some(k) = q[0].pop_front() {
            out.extend(h.deliver(0, k));
        }
        for s in [1u32, 2] {
            let keys: Vec<_> = q[s as usize].drain(..).collect();
            for k in keys {
                match a {
                    Answer::Silent => q[s as usize].push_back(k),
                    Answer::Cancelled => out.extend(h.ev(Event::Rejected {
                        peer: PeerSlot(s),
                        key: k,
                        refused: false,
                    })),
                    Answer::Refused => out.extend(h.reject(s, k)),
                }
            }
            if matches!(a, Answer::Silent) {
                break;
            }
        }
        if out.iter().any(|c| matches!(c, Command::Hash { .. })) {
            out.extend(h.hash_all(&out.clone(), true));
        }
        c.extend(out);
        if h.s.is_verified(PieceIdx(0)) {
            return (
                Some(ticks::as_secs_f64(h.now - start)),
                h.s.stats.parole_given_up,
            );
        }
        resample(&mut h);
        let t = h.now + ticks::ms(100);
        c.extend(h.at(t).tick());
    }
    (None, h.s.stats.parole_given_up)
}

/// Two holders that keep a high sampled rate but send nothing of the parole
/// piece cannot keep taking it over from each other: a takeover of an owner
/// behind its promise is charged, and the waste budget and the doubling bound
/// the chain, so the honest holder finishes (Codex review of c22b55d, P1).
#[test]
fn parole_fast_sampled_holders_cannot_relay_the_piece_forever() {
    // 1 MiB at 160 kB/s: about 6.6 s alone.
    for a in [Answer::Silent, Answer::Cancelled, Answer::Refused] {
        let (t, given_up) = relay_silent(a);
        assert!(
            t.is_some_and(|t| t < 2.0 * 6.6 + 60.0),
            "{a:?}: verified after {t:?} s, {given_up} give-ups"
        );
    }
}

/// A peer that reuses a departed peer's slot inherits neither its place in the
/// turn order nor the blame for a generation the departed peer owned and
/// finished before it left, whose hash fails only after the reuse (Codex review
/// of c22b55d, P2).
#[test]
fn parole_a_reused_slot_inherits_no_turn() {
    let mut h = H::new(256 * KIB as u32, 8 * MIB, 64 * MIB, no_dup());
    for s in 0..2 {
        h.join(s, None, true);
        h.sample(s, 2e6, ticks::ms(30));
    }
    h.s.pieces[0].mixed_fails = 2;
    // Peer 1 was at fault on piece 1, then leaves; a new peer takes slot 1.
    h.s.pass_turn(1, PeerSlot(1));
    h.ev(Event::PeerLeft(PeerSlot(1)));
    assert!(h.s.pieces[1].passed.is_empty());
    assert!(h.s.turn_pieces.is_empty());
    assert_ne!(h.s.pieces[1].turns_since, 0, "the first turn has ended");
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.join(1, None, true);
    h.sample(1, 2e6, ticks::ms(30));
    // Peer 0 owns piece 0's generation and sends every block, then leaves
    // before the verdict; slot 0 is reused before the hash fails.
    let mut c = h.unchoke(0);
    c.extend(h.open(1, 0, None));
    let mut hashc = Vec::new();
    for _ in 0..4 {
        let keys: Vec<_> = requests_to(&c, 0)
            .into_iter()
            .filter(|k| k.piece.0 == 0)
            .collect();
        c.clear();
        for k in keys {
            hashc.extend(h.deliver(0, k));
        }
        c.extend(hashc.iter().cloned());
        if hashc.iter().any(|c| matches!(c, Command::Hash { .. })) {
            break;
        }
        let t = h.now + ticks::ms(100);
        c.extend(h.at(t).tick());
    }
    assert!(
        hashc.iter().any(|c| matches!(c, Command::Hash { .. })),
        "peer 0 sent the whole piece"
    );
    h.ev(Event::PeerLeft(PeerSlot(0)));
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.join(0, None, true);
    h.hash_all(&hashc, false);
    assert!(
        !h.s.pieces[0].passed.contains(&PeerSlot(0)),
        "the new peer in slot 0 took the blame: {:?}",
        h.s.pieces[0].passed
    );
    assert_ne!(h.s.pieces[0].turns_since, 0, "the first turn has ended");
    let q = h.s.peers[0].as_ref().unwrap();
    assert_eq!(q.strikes_sole, 0, "the new peer in slot 0 was struck");
}

/// An owner that has owed us a block of the generation for a pause window is
/// paused, whether or not it is choking us right now: choking and unchoking
/// us does not reset what it owes (round-7 review of PR #8, majors 1 and 4).
#[test]
fn parole_an_owner_that_owes_a_block_for_a_pause_window_is_paused() {
    let mut r = Rig::new();
    let now = r.h.s.now;
    let aux = r.h.s.pieces[0].aux;
    r.h.s.aux.get_mut(aux).unwrap().tenure.owed = now - ticks::secs(14);
    assert_eq!(r.taker(), None, "owed for 14 s");
    r.h.s.aux.get_mut(aux).unwrap().tenure.owed = now - ticks::secs(15);
    assert_eq!(r.taker(), r.taken(true), "owed for a pause window");
    // Just choked again: no grace for an owner that owes a pause window.
    r.choke_owner(ticks::ms(100));
    assert_eq!(r.taker(), r.taken(true), "owed, and choking us again");
}

/// What an owner owes starts when it chokes us while asked for blocks of the
/// generation or one of its requests times out, survives an unchoke and the
/// next choke, and ends with its next block of the generation.
#[test]
fn parole_a_choke_or_a_timeout_starts_what_an_owner_owes() {
    let mut h = H::new(256 * KIB as u32, 8 * MIB, 64 * MIB, no_dup());
    for s in 0..2 {
        h.join(s, None, true);
        h.sample(s, 2e6, ticks::ms(30));
    }
    h.s.pieces[0].mixed_fails = 2;
    let mut c = h.unchoke(0);
    c.extend(h.open(1, 0, None));
    assert_eq!(h.s.parole_owner(0), Some(PeerSlot(0)));
    let keys: Vec<_> = requests_to(&c, 0)
        .into_iter()
        .filter(|k| k.piece.0 == 0)
        .collect();
    assert!(keys.len() >= 2, "peer 0 is asked blocks of piece 0");
    let owed = |h: &H| h.s.aux.get(h.s.pieces[0].aux).unwrap().tenure.owed;
    assert_eq!(owed(&h), 0);
    let t0 = h.now + ticks::secs(1);
    h.at(t0);
    // A Fast peer keeps its requests on a choke.
    h.ev(Event::Choked(PeerSlot(0)));
    assert_eq!(owed(&h), t0, "a choke while asked");
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.unchoke(0);
    let t = h.now + ticks::ms(10);
    h.at(t);
    h.ev(Event::Choked(PeerSlot(0)));
    assert_eq!(owed(&h), t0, "a choke does not restart what it owes");
    h.deliver(0, keys[0]);
    assert_eq!(owed(&h), 0, "a block of the generation pays it");
    // A timeout of one of its requests starts it again.
    let now = h.now;
    h.s.give_up(0, PeerSlot(0), crate::parole::Why::TimedOut);
    let mut out = Vec::new();
    h.s.run_give_ups(now, false, &mut h.b, &mut out);
    assert_eq!(owed(&h), now, "a timeout");
}

/// An owner named before it was sampled is judged at the fastest sampled
/// holder's rate until it has a snapshot of its own, or at
/// `parole::RATE_FLOOR` if no holder is sampled: not at 1 B/s, which promised
/// it the piece for weeks (never overdue) and let any holder outpace it
/// (round-7 review of PR #8, majors 2 and 5 and a minor).
#[test]
fn parole_an_owner_named_unsampled_is_judged_at_the_best_holders_rate() {
    let mut r = Rig::new();
    r.eta(1000, 1000);
    // The holder: sampled at 100 KB/s, so the whole MiB takes it 11 s.
    let c = r.c as usize;
    r.h.s.peers[c].as_mut().unwrap().snap_rate = 1e5;
    r.tenure(ticks::secs(1), 0.0, false);
    let now = r.h.s.now;
    let o = r.owner();
    o.blocks_recv = 0;
    o.rate.force(1.0, now);
    o.snap_rate = 1.0;
    assert!(!o.sampled());
    assert_eq!(r.taker(), None, "a new owner is judged at 100 KB/s");
    // Past its grace it delivers nothing: at 1 B/s it is behind 100 KB/s.
    r.tenure(ticks::secs(3), 0.0, false);
    assert_eq!(r.taker(), r.taken(true), "behind the holder's rate");
    // Sampled at last, at 400 KB/s: judged at that, so overdue after
    // 2 x 2.6 s + 17 s, not after 2 x 10.5 s + 17 s at the holder's rate.
    let o = r.owner();
    o.blocks_recv = 64;
    o.rate.force(4e5, now);
    o.snap_rate = 4e5;
    assert!(o.sampled());
    r.tenure(ticks::secs(25), 0.0, false);
    assert_eq!(
        r.taker(),
        r.taken(true),
        "overdue at its own first snapshot"
    );
    let o = r.owner();
    o.blocks_recv = 0;
    o.rate.force(1.0, now);
    o.snap_rate = 1.0;
    // Nobody sampled: a block a second, 64 s for the MiB, overdue after
    // 2 x 64 s + 17 s = 145 s (it sent nothing: handed on).
    let h = &mut r.h.s.peers[c].as_mut().unwrap();
    h.blocks_recv = 0;
    h.eta_snap = None;
    r.tenure(ticks::secs(144), 0.0, false);
    assert_eq!(r.taker(), None, "144 s");
    r.tenure(ticks::secs(146), 0.0, false);
    assert_eq!(r.taker(), Rig::handed_on(), "146 s: overdue");
}

/// A peer named owner before it was sampled has no rate of its own to be
/// promised at (`Tenure::rate` 0), not the 1 B/s placeholder.
#[test]
fn parole_an_unsampled_peer_is_named_without_a_rate() {
    let mut h = H::new(256 * KIB as u32, 8 * MIB, 64 * MIB, no_dup());
    h.join(0, None, true);
    h.join(1, None, true);
    h.sample(1, 2e6, ticks::ms(30));
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    h.open(1, 0, None);
    assert_eq!(h.s.parole_owner(0), Some(PeerSlot(0)));
    let t = h.s.aux.get(h.s.pieces[0].aux).unwrap().tenure;
    assert_eq!(t.rate, 0.0, "{t:?}");
}
