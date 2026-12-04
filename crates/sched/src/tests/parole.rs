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
        h.sample(1, 8e6, ticks::ms(20));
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
                let (ok, failed) = snatch(v);
                assert!(ok && failed <= 3, "{v:?}: verified {ok}, {failed} failures");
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
    let pl = piece_kib * KIB;
    let mut h = H::new(pl as u32, 8 * pl, 64 * MIB, SchedConfig::default());
    let n = rates.len();
    let mut peers: Vec<Sim> = Vec::new();
    for (i, &r) in rates.iter().enumerate() {
        h.join(i as u32, None, true);
        h.sample(i as u32, r, ticks::ms(lats[i]));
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
    for i in 0..n {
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
        let due: Vec<_> = choke_ev
            .range(..=h.now)
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (k, v) in due {
            choke_ev.remove(&k);
            for (s, on) in v {
                let su = s as usize;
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
