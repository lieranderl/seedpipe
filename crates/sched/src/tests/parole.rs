//! Parole (DESIGN §7) against a malicious peer that games who owns a
//! generation, and against an honest swarm that a routine choke leaves with a
//! slow owner (PR #6 review).

use std::collections::{BTreeMap, VecDeque};

use seedpipe_types::{BlockKey, PeerSlot, PieceIdx, Tick, ticks};

use super::{H, KIB, MIB};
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
        let named = h.s.aux.get(aux).is_some_and(|a| !a.owners.is_empty());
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
                let generation = h.generation(key.piece.0);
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
                let generation = h.generation(key.piece.0);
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

/// A holder whose own timed-out requests cover every block still missing
/// cannot be asked for any of them (I7), so it does not hold the generation
/// back from one that can (Codex review of PR #6). Fast peer 0 times out on
/// the last block and hands it to slow peer 1; peer 1 chokes us for a moment,
/// which puts peer 0's turn first again, yet peer 1 gets the block back once
/// it unchokes rather than after peer 0's entry expires (60 s).
#[test]
fn parole_a_holder_stuck_on_its_own_timed_out_blocks_gives_way() {
    let mut h = H::new(256 * KIB as u32, 256 * KIB, 64 * MIB, no_dup());
    h.join(0, None, true);
    h.join(1, None, true);
    h.sample(0, 4e6, ticks::ms(20));
    h.sample(1, 1e5, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    let mut c = h.open(1, 0, Some(4_000_000));
    c.extend(h.tick());
    let to0: Vec<BlockKey> = super::requests_to(&c, 0)
        .into_iter()
        .filter(|k| k.piece.0 == 0)
        .collect();
    assert_eq!(to0.len(), 16);
    h.unchoke(1);
    for k in &to0[..15] {
        h.deliver(0, *k);
    }
    let last = to0[15];
    let mut asked = false;
    for _ in 0..100 {
        let t = h.now + ticks::ms(100);
        if super::requests_to(&h.at(t).tick(), 1).contains(&last) {
            asked = true;
            break;
        }
    }
    assert!(asked, "the timed-out block never went to peer 1");
    // A routine rechoke by peer 1: it stops owning and passes its turn.
    h.ev(Event::Choked(PeerSlot(1)));
    let t = h.now + ticks::ms(200);
    h.at(t).tick();
    let mut c = h.unchoke(1);
    for i in 0..50 {
        c.extend(h.tick());
        if super::requests_to(&c, 1).contains(&last) {
            return;
        }
        c.clear();
        assert!(i < 49, "peer 1 was not asked again within 5 s");
        let t = h.now + ticks::ms(100);
        h.at(t);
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

/// An owner whose own timed-out request covers a block still missing cannot
/// be asked for it again, so once it has every other block it hands the
/// generation on rather than holding every other holder off until its entry
/// expires (review of PR #6, round 3: 60 s).
#[test]
fn parole_an_owner_stuck_on_its_own_timed_out_block_hands_it_on() {
    let mut h = H::new(4 * MIB as u32, 4 * MIB, 64 * MIB, no_dup());
    h.join(0, None, true);
    h.join(1, None, true);
    h.sample(0, 4e6, ticks::ms(20));
    h.sample(1, 1e5, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    let t0 = h.now;
    let mut c = h.open(1, 0, Some(4_000_000));
    c.extend(h.tick());
    let x: Vec<BlockKey> = super::requests_to(&c, 0)
        .into_iter()
        .filter(|k| k.piece.0 == 0)
        .collect();
    let a = x[0];
    let t = h.now + ticks::ms(100);
    h.at(t);
    let mut pending: Vec<BlockKey> = Vec::new();
    for k in &x[1..] {
        let cc = h.deliver(0, *k);
        pending.extend(
            super::requests_to(&cc, 0)
                .into_iter()
                .filter(|k| k.piece.0 == 0),
        );
    }
    pending.extend(
        super::requests_to(&h.tick(), 0)
            .into_iter()
            .filter(|k| k.piece.0 == 0),
    );
    // F answers every request but A's, from 2.5 s on (A times out meanwhile,
    // while S is choked); S unchokes at 4 s.
    let mut asked_s = None;
    let mut s_unchoked = false;
    while h.now < t0 + ticks::secs(70) && asked_s.is_none() {
        let t = h.now + ticks::ms(50);
        h.at(t);
        let el = (h.now - t0) as f64 / 1e6;
        let mut cc = Vec::new();
        if el >= 4.0 && !s_unchoked {
            s_unchoked = true;
            cc.extend(h.unchoke(1));
        }
        cc.extend(h.tick());
        pending.extend(
            super::requests_to(&cc, 0)
                .into_iter()
                .filter(|k| k.piece.0 == 0),
        );
        if super::requests_to(&cc, 1).contains(&a) {
            asked_s = Some(el);
        }
        if el >= 2.5 {
            for k in std::mem::take(&mut pending) {
                if k == a {
                    continue;
                }
                let r = h.deliver(0, k);
                pending.extend(super::requests_to(&r, 0).into_iter().filter(|k| k.piece.0 == 0));
                if super::requests_to(&r, 1).contains(&a) {
                    asked_s = Some(el);
                }
            }
        }
    }
    assert!(
        asked_s.is_some_and(|t| t < 10.0),
        "A waited for F's timed-out entry: asked S at {asked_s:?} s"
    );
}

/// As above, with S choked or not yet connected when A times out, and F
/// stalling or not before it: the piece verifies within seconds of S being
/// available (review of PR #6, round 3, verifier cases).
#[test]
fn parole_a_block_only_the_owner_timed_out_on_goes_to_the_next_holder() {
    for newcomer in [false, true] {
        for stall in [false, true] {
            let done = owner_times_out_on_one_block(newcomer, stall);
            assert!(
                done.is_some_and(|t| t < 15.0),
                "S newcomer {newcomer}, F stalls {stall}: verified at {done:?} s"
            );
        }
    }
}

/// F owns a 4 MiB parole piece and answers all but block A; A times out
/// while S is choked (or, `newcomer`, not connected); S becomes available 1 s
/// later. With `stall`, F answers nothing from 0.1 to 2.5 s. Returns when the
/// piece was complete, in seconds.
fn owner_times_out_on_one_block(newcomer: bool, stall: bool) -> Option<f64> {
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
    let mut pending: VecDeque<BlockKey> = super::requests_to(&c, 0)
        .into_iter()
        .filter(|k| k.piece.0 == 0)
        .collect();
    let a = pending[0];
    let mut gave_up: Option<f64> = None;
    let mut s_ready = false;
    let mut asked_s = false;
    while h.now < t0 + ticks::secs(90) {
        let t = h.now + ticks::ms(20);
        h.at(t);
        let el = (h.now - t0) as f64 / 1e6;
        let mut cc = h.tick();
        if gave_up.is_none() && h.s.pieces[0].passed.contains(&PeerSlot(0)) {
            gave_up = Some(el);
        }
        if let Some(x) = gave_up
            && !s_ready
            && el >= x + 1.0
        {
            s_ready = true;
            if newcomer {
                h.join(1, None, true);
                h.sample(1, 1e5, ticks::ms(20));
            }
            cc.extend(h.unchoke(1));
        }
        pending.extend(super::requests_to(&cc, 0).into_iter().filter(|k| k.piece.0 == 0));
        asked_s |= super::requests_to(&cc, 1).contains(&a);
        let n = if stall && el > 0.1 && el < 2.5 { 0 } else { 5 };
        for _ in 0..n {
            let Some(k) = pending.pop_front() else { break };
            if k == a {
                continue;
            }
            let r = h.deliver(0, k);
            pending.extend(super::requests_to(&r, 0).into_iter().filter(|k| k.piece.0 == 0));
            asked_s |= super::requests_to(&r, 1).contains(&a);
            if r.iter().any(|c| matches!(c, Command::Hash { .. })) {
                return Some(el);
            }
        }
        if asked_s {
            let r = h.deliver(1, a);
            if r.iter().any(|c| matches!(c, Command::Hash { .. })) {
                return Some(el);
            }
        }
    }
    None
}

/// A tainted peer that takes a generation over from a tainted owner fetches
/// it alone (it is sealed): if it stops partway, its blocks are dropped and
/// the generation restarts rather than passing on with them, and it lost the
/// takeover. Otherwise it could take over, send bad blocks, stop, and leave
/// the next owner a mixed generation that fails with nobody struck (review of
/// PR #6, round 3: no sched test covered this).
#[test]
fn parole_a_tainted_taker_that_stops_leaves_nothing_behind() {
    let mut h = H::new(256 * KIB as u32, 8 * MIB, 64 * MIB, no_dup());
    h.join(0, None, true);
    h.join(1, None, true);
    h.sample(0, 1e5, ticks::ms(30));
    h.sample(1, 8e6, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    // Both owned a failed generation of the piece.
    for s in [0, 1] {
        h.s.pieces[0].marks.push(crate::parole::Mark {
            peer: PeerSlot(s),
            since: h.now,
            tainted: true,
            losses: 0,
        });
    }
    h.unchoke(0);
    let mut c = h.open(1, 0, Some(4_000_000));
    c.extend(h.tick());
    let to0: Vec<BlockKey> = super::requests_to(&c, 0)
        .into_iter()
        .filter(|k| k.piece.0 == 0)
        .collect();
    assert!(!to0.is_empty(), "slow peer 0 owns the first generation");
    for k in &to0[..2] {
        h.deliver(0, *k);
    }
    let g0 = h.generation(0);
    h.unchoke(1);
    let mut to1 = Vec::new();
    for _ in 0..20 {
        let t = h.now + ticks::ms(100);
        to1.extend(
            super::requests_to(&h.at(t).tick(), 1)
                .into_iter()
                .filter(|k| k.piece.0 == 0),
        );
        if !to1.is_empty() {
            break;
        }
    }
    assert!(!to1.is_empty(), "fast peer 1 never took the piece over");
    let g1 = h.generation(0);
    assert_ne!(g1, g0, "a tainted taker restarts the generation");
    assert_eq!(h.s.pieces[0].nrecv, 0);
    for k in &to1[..3] {
        h.deliver(1, *k);
    }
    assert_eq!(h.s.pieces[0].nrecv, 3);
    h.ev(Event::Choked(PeerSlot(1)));
    let t = h.now + ticks::ms(10);
    h.at(t).tick();
    assert_ne!(h.generation(0), g1, "the taker's blocks stayed in");
    assert_eq!(h.s.pieces[0].nrecv, 0);
    let losses = h.s.pieces[0]
        .marks
        .iter()
        .find(|m| m.peer == PeerSlot(1))
        .map_or(0, |m| m.losses);
    assert_eq!(losses, 1, "the taker lost its takeover");
}
