//! Adversarial probes of the round-3 parole rules.

use std::collections::VecDeque;

use seedpipe_types::{BlockKey, PeerSlot, PieceIdx, Tick, ticks};

use super::{H, KIB, MIB};
use crate::{Command, Event, SchedConfig};

#[derive(Clone, Copy, Debug)]
struct Restarter {
    piece_kib: u64,
    /// The attacker reconnects in a fresh slot once its slot is outpaced.
    reconnect: bool,
    /// Fraction of the piece the honest owner must have before the attacker
    /// strikes.
    at: f64,
}

/// Slot 0: slow honest S (100 KB/s). The attacker M (8 MB/s, sampled) stays
/// choked while S fetches; when S has `at` of the piece, M unchokes, takes the
/// piece over (the generation restarts), and chokes us as soon as it is asked
/// for a block of it. M never sends a block of piece 0, so it is never struck.
/// Returns (seconds to verify, restarts of piece 0, attacker slots used).
fn restarter(v: Restarter, horizon_s: f64) -> (Option<f64>, u32, u32) {
    let pl = v.piece_kib * KIB;
    let mut h = H::new(pl as u32, 8 * pl, 256 * MIB, SchedConfig::default());
    let s_rate = 100e3;
    h.join(0, None, true);
    h.sample(0, s_rate, ticks::ms(30));
    let mut m = 1u32;
    h.join(m, None, true);
    h.sample(m, 8e6, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = h.unchoke(0);
    c.extend(h.open(1, 0, Some(400_000)));
    let mut sq: VecDeque<(BlockKey, Tick)> = VecDeque::new();
    let mut busy: Tick = 0;
    let mut m_choked = true;
    let mut restarts = 0u32;
    let mut m_takes = 0u32;
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        let mut m_asked_p0 = false;
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    c.extend(h.ev(Event::Sent { peer, key }));
                    if peer.0 == 0 {
                        sq.push_back((key, h.now + ticks::ms(30)));
                    } else if peer.0 == m && key.piece.0 == 0 {
                        if !m_asked_p0 && !m_choked {
                            m_takes += 1;
                        }
                        m_asked_p0 = true;
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } if peer.0 == 0 => {
                    sq.retain(|x| x.0 != key);
                }
                Command::Reset { piece, .. } if piece.0 == 0 => restarts += 1,
                cmd @ Command::Hash { .. } => c.extend(h.hash_all(&[cmd], true)),
                _ => {}
            }
        }
        if m_asked_p0 && !m_choked {
            // M chokes us at once: its pending requests are rejected (BEP 6).
            m_choked = true;
            c.extend(h.ev(Event::Choked(PeerSlot(m))));
            let keys: Vec<BlockKey> = h.s.peers[m as usize]
                .as_ref()
                .map(|p| p.reqs.iter().map(|e| e.key).collect())
                .unwrap_or_default();
            for key in keys {
                c.extend(h.ev(Event::Rejected {
                    peer: PeerSlot(m),
                    key,
                    refused: false,
                }));
            }
        }
        if !c.is_empty() {
            continue;
        }
        let t = h.now + ticks::ms(10);
        h.at(t);
        if v.reconnect && m_takes >= 2 && m_choked {
            m_takes = 0;
            // A fresh connection: a new slot, and a few fast blocks elsewhere
            // make it sampled again.
            c.extend(h.ev(Event::PeerLeft(PeerSlot(m))));
            m += 1;
            c.extend(h.join(m, None, true));
            h.sample(m, 8e6, ticks::ms(20));
        }
        let pc = &h.s.pieces[0];
        let frac = pc.nrecv as f64 / pc.nblocks as f64;
        let owner = h.s.parole_owner(0);
        if m_choked && owner == Some(PeerSlot(0)) && frac >= v.at {
            m_choked = false;
            // M has kept its rate up serving other pieces (or other peers).
            h.sample(m, 8e6, ticks::ms(20));
            c.extend(h.unchoke(m));
        }
        while let Some(&(key, start)) = sq.front() {
            let done = start.max(busy) + (16384.0 / s_rate * 1e6) as Tick;
            if done > h.now {
                break;
            }
            sq.pop_front();
            busy = done;
            let generation = h.generation(key.piece.0);
            c.extend(h.ev(Event::BlockDone {
                peer: PeerSlot(0),
                key,
                generation,
                dup: false,
            }));
        }
        if sq.is_empty() {
            busy = busy.max(h.now);
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return (Some((h.now - t0) as f64 / 1e6), restarts, m);
        }
    }
    (None, restarts, m)
}

#[test]
fn adv_restarter_baseline_and_bounded() {
    // Honest S alone would take ~pl/100KB/s.
    for at in [0.0, 0.5, 0.8, 0.9] {
        let v = Restarter {
            piece_kib: 4096,
            reconnect: false,
            at,
        };
        let r = restarter(v, 600.0);
        eprintln!("{v:?}: {r:?}");
    }
}

/// A peer that takes the piece over and stops loses its takeovers after two
/// (`Piece::outpaced`), but the count is per slot: reconnecting in a new slot
/// resets it, so a slow honest owner's progress can be thrown away forever.
#[test]
fn adv_restarter_reconnecting_keeps_restarting_the_piece() {
    let v = Restarter {
        piece_kib: 4096,
        reconnect: true,
        at: 0.8,
    };
    let (t, restarts, slots) = restarter(v, 600.0);
    eprintln!("{v:?}: {t:?} s, {restarts} restarts, last slot {slots}");
    assert!(
        t.is_some_and(|t| t < 200.0),
        "{v:?}: verified after {t:?} s, {restarts} restarts, {slots} slots"
    );
}

/// Attacker M (slot 1) takes the piece over from slow honest S (slot 0) and
/// chokes us, twice, then leaves. Honest fast F (4 MB/s) then connects in
/// slot `f_slot` (the engine hands out the lowest free slot, so 1). Returns the
/// seconds from F's arrival to the piece verifying.
fn inherit(f_slot: u32, horizon_s: f64) -> Option<f64> {
    let pl = 4096 * KIB;
    let mut h = H::new(pl as u32, 8 * pl, 256 * MIB, SchedConfig::default());
    let rates = [100e3, 8e6, 4e6];
    h.join(0, None, true);
    h.sample(0, rates[0], ticks::ms(30));
    h.join(1, None, true);
    h.sample(1, 8e6, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = h.unchoke(0);
    c.extend(h.open(1, 0, Some(400_000)));
    let mut q: [VecDeque<(BlockKey, Tick)>; 3] = Default::default();
    let mut busy: [Tick; 3] = [0; 3];
    let mut m_on = true; // M connected
    let mut m_choked = true;
    let mut m_takes = 0;
    let mut f_since: Option<Tick> = None;
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        let mut m_asked = false;
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    c.extend(h.ev(Event::Sent { peer, key }));
                    let s = peer.0;
                    if m_on && s == 1 {
                        if key.piece.0 == 0 && !m_choked {
                            m_asked = true;
                        }
                    } else {
                        let lat = if s == 0 { 30 } else { 20 };
                        q[s as usize].push_back((key, h.now + ticks::ms(lat)));
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    q[peer.0 as usize].retain(|x| x.0 != key);
                }
                cmd @ Command::Hash { .. } => c.extend(h.hash_all(&[cmd], true)),
                _ => {}
            }
        }
        if m_asked {
            m_takes += 1;
            m_choked = true;
            c.extend(h.ev(Event::Choked(PeerSlot(1))));
            let keys: Vec<BlockKey> = h.s.peers[1]
                .as_ref()
                .map(|p| p.reqs.iter().map(|e| e.key).collect())
                .unwrap_or_default();
            for key in keys {
                c.extend(h.ev(Event::Rejected {
                    peer: PeerSlot(1),
                    key,
                    refused: false,
                }));
            }
        }
        if !c.is_empty() {
            continue;
        }
        let t = h.now + ticks::ms(10);
        h.at(t);
        if m_on && m_takes >= 2 {
            m_on = false;
            c.extend(h.ev(Event::PeerLeft(PeerSlot(1))));
            c.extend(h.join(f_slot, None, true));
            h.sample(f_slot, rates[2], ticks::ms(20));
            c.extend(h.unchoke(f_slot));
            f_since = Some(h.now);
        }
        if m_on && m_choked && h.s.parole_owner(0) == Some(PeerSlot(0)) {
            m_choked = false;
            h.sample(1, 8e6, ticks::ms(20));
            c.extend(h.unchoke(1));
        }
        for s in 0..3 {
            if s == 1 && m_on {
                continue;
            }
            let rate = if s == 0 { rates[0] } else { rates[2] };
            while let Some(&(key, start)) = q[s].front() {
                let done = start.max(busy[s]) + (16384.0 / rate * 1e6) as Tick;
                if done > h.now {
                    break;
                }
                q[s].pop_front();
                busy[s] = done;
                let generation = h.generation(key.piece.0);
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation,
                    dup: false,
                }));
            }
            if q[s].is_empty() {
                busy[s] = busy[s].max(h.now);
            }
        }
        if let Some(f) = f_since {
            // F keeps showing its rate (it serves other pieces too).
            if (h.now - f) % ticks::secs(1) < ticks::ms(10) {
                h.sample(f_slot, rates[2], ticks::ms(20));
            }
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return f_since.map(|f| (h.now - f) as f64 / 1e6);
        }
    }
    None
}

/// `Piece::outpaced` is keyed by slot, and slots are reused: an honest fast
/// peer that connects in the slot a takeover-abusing peer left is barred from
/// taking the piece over from a slow owner.
#[test]
fn adv_an_honest_peer_in_a_reused_slot_inherits_outpaced() {
    let fresh = inherit(2, 300.0);
    let reused = inherit(1, 300.0);
    eprintln!("F in fresh slot 2: {fresh:?} s; F in reused slot 1: {reused:?} s");
    assert!(fresh.is_some_and(|t| t < 5.0), "fresh: {fresh:?}");
    assert!(reused.is_some_and(|t| t < 5.0), "reused slot: {reused:?}");
}

/// Honest F (slot 0, `f_rate`) and malicious M (slot 1, up to 8 MB/s), all
/// data honest. M owns first (it looks fastest), then trickles (ramping down
/// to 15 KB/s, 3 s latency over `ramp` s, within every timeout) until F takes
/// the piece over for speed; while F owns a generation it took over, M shows
/// its full speed and takes the piece back, so F "loses" a takeover. After F
/// lost `TAKEOVER_LOSSES` of them it takes over no more, and M trickles.
/// Returns (seconds to verify, F's losses, M's losses).
fn burn(piece_kib: u64, f_rate: f64, m_fast: f64, ramp: f64, horizon_s: f64) -> (Option<f64>, u8, u8) {
    let pl = piece_kib * KIB;
    let mut h = H::new(pl as u32, 32 * pl, 512 * MIB, SchedConfig::default());
    h.join(0, None, true);
    h.sample(0, f_rate, ticks::ms(30));
    h.join(1, None, true);
    h.sample(1, m_fast, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = h.unchoke(0);
    c.extend(h.unchoke(1));
    c.extend(h.open(1, 0, Some(400_000)));
    let mut q: [VecDeque<(BlockKey, Tick)>; 2] = Default::default();
    let mut busy: [Tick; 2] = [0; 2];
    let (mut m_rate, mut m_lat) = (m_fast, ticks::ms(20));
    let mut trickle_since: Option<Tick> = None;
    let loss = |h: &H, s: u32| {
        h.s.pieces[0]
            .marks
            .iter()
            .find(|x| x.peer == PeerSlot(s))
            .map_or(0, |x| x.losses)
    };
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    c.extend(h.ev(Event::Sent { peer, key }));
                    let s = peer.0 as usize;
                    let lat = if s == 0 { ticks::ms(30) } else { m_lat };
                    q[s].push_back((key, h.now + lat));
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    q[peer.0 as usize].retain(|x| x.0 != key);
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
        let owner = h.s.parole_owner(0);
        let f_took = h
            .s
            .aux
            .get(h.s.pieces[0].aux)
            .and_then(|a| a.owners.iter().find(|o| o.peer == PeerSlot(0)))
            .is_some_and(|o| o.took_over);
        let f_barred = loss(&h, 0) >= crate::parole::RESTART_LOSSES;
        if std::env::var("TRACE").is_ok() {
            let key = (owner, f_took, h.s.pieces[0].generation, h.s.pieces[0].heir);
            thread_local!(static LAST: std::cell::RefCell<String> = Default::default());
            let k = format!("{key:?}");
            LAST.with(|l| {
                if *l.borrow() != k {
                    eprintln!("{:8.2}s owner/f_took/gen/heir {k} nrecv {} passed {:?} out {:?} m_rate {m_rate:.0} stats to {}", (h.now - t0) as f64 / 1e6, h.s.pieces[0].nrecv, h.s.pieces[0].passed, h.s.pieces[0].marks, h.s.stats.timeouts);
                    *l.borrow_mut() = k;
                }
            });
        }
        if owner == Some(PeerSlot(0)) && f_took && !f_barred {
            // Show full speed (as when serving other pieces) to take it back.
            trickle_since = None;
            m_rate = m_fast;
            m_lat = ticks::ms(20);
            if std::env::var("NOFORCE").is_err() {
                h.sample(1, m_fast, ticks::ms(20));
            }
        } else if owner == Some(PeerSlot(1)) {
            let since = *trickle_since.get_or_insert(h.now);
            let x = ((h.now - since) as f64 / 1e6 / ramp).min(1.0);
            // Until F is barred, only slow enough for F to take over (and
            // still be asked for other pieces); then the real trickle.
            let (floor, lat): (f64, f64) = if f_barred {
                (15e3, 3000.0)
            } else {
                (
                    std::env::var("AFLOOR").ok().and_then(|v| v.parse().ok()).unwrap_or(15e3),
                    std::env::var("ALAT").ok().and_then(|v| v.parse().ok()).unwrap_or(3000.0),
                )
            };
            m_rate = 800e3 * (floor / 800e3).powf(x);
            m_lat = (20e3 * (lat / 20.0).powf(x)) as Tick;
        }
        if std::env::var("TRACE2").is_ok() && owner == Some(PeerSlot(0)) && (h.now - t0) % ticks::secs(1) < ticks::ms(10) {
            let m = h.s.peers[1].as_ref().unwrap();
            let f = h.s.peers[0].as_ref().unwrap();
            eprintln!("  t {:.1} M snap {:?} rate {:.0} base_lat {:?} live {} qlen {} | F snap {:?} rate {:.0} nrecv {}", (h.now-t0) as f64/1e6, m.eta_snap, m.snap_rate, m.base_lat, m.live, q[1].len(), f.eta_snap, f.snap_rate, h.s.pieces[0].nrecv);
        }
        for s in 0..2 {
            let rate = if s == 0 { f_rate } else { m_rate };
            while let Some(&(key, start)) = q[s].front() {
                let done = start.max(busy[s]) + (16384.0 / rate * 1e6) as Tick;
                if done > h.now {
                    break;
                }
                q[s].pop_front();
                busy[s] = done;
                let generation = h.generation(key.piece.0);
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation,
                    dup: false,
                }));
            }
            if q[s].is_empty() {
                busy[s] = busy[s].max(h.now);
            }
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return (Some((h.now - t0) as f64 / 1e6), loss(&h, 0), loss(&h, 1));
        }
    }
    (None, loss(&h, 0), loss(&h, 1))
}

/// A malicious peer can use up an honest fast peer's takeovers by taking the
/// piece back from it twice, then keep the piece at a trickle: round 2's
/// suspect-plus-trickle (409 s for 16 MiB) by another route.
#[test]
fn adv_takeovers_burned_then_trickle() {
    for (kib, f_rate, m_fast, ramp, limit) in [
        (16384u64, 4e6, 40e6, 30.0, 60.0),
        (16384, 1e6, 8e6, 30.0, 60.0),
    ] {
        let r = burn(kib, f_rate, m_fast, ramp, 3600.0);
        eprintln!("{kib} KiB, F {f_rate} B/s: {r:?}");
        assert!(
            r.0.is_some_and(|t| t < limit),
            "{kib} KiB, F {f_rate} B/s: verified after {:?} s; F lost {} takeovers, M {}",
            r.0,
            r.1,
            r.2
        );
    }
}

/// `restarter` without forced rate samples for M: after each (re)connect, M
/// is unchoked and earns its rate by serving blocks of other pieces at 8 MB/s
/// (`warm` of them); whenever it is asked for a block of piece 0 it chokes us
/// at once. Once warm it chokes and lurks until slow honest S (slot 0, 100
/// KB/s, always sampled) has `at` of the piece, then unchokes: its bandwidth
/// shown earlier still holds (`Peer::bw_max` does not age while idle). After
/// two takeovers it reconnects in a fresh slot (if `reconnect`).
/// Returns (seconds to verify, restarts of piece 0, attacker slots used).
fn restarter_real(piece_kib: u64, at: f64, warm: u32, reconnect: bool, horizon_s: f64) -> (Option<f64>, u32, u32) {
    let pl = piece_kib * KIB;
    let mut h = H::new(pl as u32, 32 * pl, 512 * MIB, SchedConfig::default());
    let s_rate = 100e3;
    h.join(0, None, true);
    h.sample(0, s_rate, ticks::ms(30));
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = h.unchoke(0);
    c.extend(h.open(1, 0, Some(400_000)));
    let mut m = 1u32;
    c.extend(h.join(m, None, true));
    c.extend(h.unchoke(m));
    let mut m_choked = false;
    let mut m_served = 0u32;
    let mut m_takes = 0u32;
    let mut q: Vec<VecDeque<(BlockKey, Tick)>> = vec![VecDeque::new(); 64];
    let mut busy: Vec<Tick> = vec![0; 64];
    let mut restarts = 0u32;
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        let mut m_asked_p0 = false;
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    c.extend(h.ev(Event::Sent { peer, key }));
                    if peer.0 == m && key.piece.0 == 0 {
                        m_asked_p0 = true;
                    } else {
                        let lat = if peer.0 == 0 { 30 } else { 20 };
                        q[peer.0 as usize].push_back((key, h.now + ticks::ms(lat)));
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    q[peer.0 as usize].retain(|x| x.0 != key);
                }
                Command::Reset { piece, .. } if piece.0 == 0 => restarts += 1,
                cmd @ Command::Hash { .. } => c.extend(h.hash_all(&[cmd], true)),
                _ => {}
            }
        }
        if m_asked_p0 && !m_choked {
            m_takes += 1;
            m_choked = true;
            c.extend(h.ev(Event::Choked(PeerSlot(m))));
            let keys: Vec<BlockKey> = h.s.peers[m as usize]
                .as_ref()
                .map(|p| p.reqs.iter().map(|e| e.key).collect())
                .unwrap_or_default();
            q[m as usize].clear();
            for key in keys {
                c.extend(h.ev(Event::Rejected {
                    peer: PeerSlot(m),
                    key,
                    refused: false,
                }));
            }
        }
        if !c.is_empty() {
            continue;
        }
        let t = h.now + ticks::ms(10);
        h.at(t);
        if reconnect && m_takes >= 2 && m_choked {
            m_takes = 0;
            c.extend(h.ev(Event::PeerLeft(PeerSlot(m))));
            q[m as usize].clear();
            m += 1;
            c.extend(h.join(m, None, true));
            c.extend(h.unchoke(m));
            m_choked = false;
            m_served = 0;
        }
        if !m_choked && m_served >= warm && h.s.parole_owner(0) != Some(PeerSlot(m)) {
            // Warm: lurk (choked) until S has made progress.
            let pc = &h.s.pieces[0];
            let frac = pc.nrecv as f64 / pc.nblocks as f64;
            if frac < at {
                m_choked = true;
                c.extend(h.ev(Event::Choked(PeerSlot(m))));
                let keys: Vec<BlockKey> = h.s.peers[m as usize]
                    .as_ref()
                    .map(|p| p.reqs.iter().map(|e| e.key).collect())
                    .unwrap_or_default();
                q[m as usize].clear();
                for key in keys {
                    c.extend(h.ev(Event::Rejected {
                        peer: PeerSlot(m),
                        key,
                        refused: false,
                    }));
                }
            }
        } else if m_choked && h.s.parole_owner(0) == Some(PeerSlot(0)) {
            let pc = &h.s.pieces[0];
            if pc.nrecv as f64 / pc.nblocks as f64 >= at {
                m_choked = false;
                c.extend(h.unchoke(m));
            }
        }
        for s in [0usize, m as usize] {
            let rate = if s == 0 { s_rate } else { 8e6 };
            while let Some(&(key, start)) = q[s].front() {
                let done = start.max(busy[s]) + (16384.0 / rate * 1e6) as Tick;
                if done > h.now {
                    break;
                }
                q[s].pop_front();
                busy[s] = done;
                if s != 0 {
                    m_served += 1;
                }
                let generation = h.generation(key.piece.0);
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation,
                    dup: false,
                }));
            }
            if q[s].is_empty() {
                busy[s] = busy[s].max(h.now);
            }
        }
        if std::env::var("TRACE3").is_ok() && (h.now - t0) % ticks::secs(1) < ticks::ms(10) {
            let mp = h.s.peers[m as usize].as_ref().unwrap();
            let sp = h.s.peers[0].as_ref().unwrap();
            eprintln!("  t {:.1} owner {:?} nrecv {} M choked {} served {} snap {:?} rate {:.0} sampled {} rate_now {:.0} | S snap {:?} rate {:.0} restarts {}", (h.now-t0) as f64/1e6, h.s.parole_owner(0), h.s.pieces[0].nrecv, m_choked, m_served, mp.eta_snap, mp.snap_rate, mp.sampled(), mp.cap_rate(h.now), sp.eta_snap, sp.snap_rate, restarts);
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return (Some((h.now - t0) as f64 / 1e6), restarts, m);
        }
    }
    (None, restarts, m)
}

/// As `adv_restarter_reconnecting_keeps_restarting_the_piece`, with M's rate
/// earned by real blocks rather than forced.
#[test]
fn adv_restarter_real() {
    for (reconnect, at) in [(false, 0.8), (true, 0.8)] {
        let r = restarter_real(4096, at, 64, reconnect, 600.0);
        eprintln!("reconnect {reconnect}, at {at}: {r:?}");
        assert!(
            r.0.is_some_and(|t| t < 100.0),
            "reconnect {reconnect}: verified after {:?} s, {} restarts, last slot {}",
            r.0, r.1, r.2
        );
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum St {
    Warm,
    Lurk,
    Own,
    Done,
}

/// Honest F (slot 0, `f_rate`, its rate earned like everyone's) and three
/// sybils of one attacker (slots 1-3), no forced samples. Each sybil first
/// serves other pieces at 8 MB/s (`warm` blocks), then chokes us and lurks
/// (its shown bandwidth holds while idle). The sybil that owns piece 0
/// trickles it, all data honest (ramping down to 15 KB/s, 3 s latency over
/// 30 s, within every timeout), until F takes it over for speed; then the
/// next lurking sybil unchokes and takes it back from F, so F loses a
/// takeover. Returns (seconds to verify, F's losses at the end).
fn sybil_burn(piece_kib: u64, f_rate: f64, warm: u32, horizon_s: f64) -> (Option<f64>, u8) {
    let pl = piece_kib * KIB;
    let mut h = H::new(pl as u32, 32 * pl, 512 * MIB, SchedConfig::default());
    h.join(0, None, true);
    h.sample(0, f_rate, ticks::ms(30));
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = h.unchoke(0);
    for s in 1..4 {
        c.extend(h.join(s, None, true));
        c.extend(h.unchoke(s));
    }
    c.extend(h.open(1, 0, Some(400_000)));
    let mut st = [St::Done, St::Warm, St::Warm, St::Warm];
    let mut served = [0u32; 4];
    let mut own_since: [Tick; 4] = [0; 4];
    let mut rate = [f_rate, 8e6, 8e6, 8e6];
    let mut lat = [ticks::ms(30), ticks::ms(20), ticks::ms(20), ticks::ms(20)];
    let mut choked = [false; 4];
    let mut q: [VecDeque<(BlockKey, Tick)>; 4] = Default::default();
    let mut busy: [Tick; 4] = [0; 4];
    let loss = |h: &H, s: u32| {
        h.s.pieces[0]
            .marks
            .iter()
            .find(|x| x.peer == PeerSlot(s))
            .map_or(0, |x| x.losses)
    };
    let mut f_loss_max = 0;
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    c.extend(h.ev(Event::Sent { peer, key }));
                    let s = peer.0 as usize;
                    if !choked[s] {
                        q[s].push_back((key, h.now + lat[s]));
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    q[peer.0 as usize].retain(|x| x.0 != key);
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
        let owner = h.s.parole_owner(0);
        let f_took = h
            .s
            .aux
            .get(h.s.pieces[0].aux)
            .and_then(|a| a.owners.iter().find(|o| o.peer == PeerSlot(0)))
            .is_some_and(|o| o.took_over);
        f_loss_max = f_loss_max.max(loss(&h, 0));
        let choke = |h: &mut H, s: usize, c: &mut Vec<Command>, q: &mut [VecDeque<(BlockKey, Tick)>; 4], choked: &mut [bool; 4]| {
            choked[s] = true;
            c.extend(h.ev(Event::Choked(PeerSlot(s as u32))));
            for (key, _) in std::mem::take(&mut q[s]) {
                c.extend(h.ev(Event::Rejected {
                    peer: PeerSlot(s as u32),
                    key,
                    refused: false,
                }));
            }
        };
        for s in 1..4 {
            let me = owner == Some(PeerSlot(s as u32));
            match st[s] {
                _ if me && st[s] != St::Own => {
                    st[s] = St::Own;
                    own_since[s] = h.now;
                }
                St::Own if !me => {
                    // Taken over (or done): out of the game.
                    st[s] = St::Done;
                    if !choked[s] {
                        choke(&mut h, s, &mut c, &mut q, &mut choked);
                    }
                }
                St::Warm if served[s] >= warm => {
                    st[s] = St::Lurk;
                    choke(&mut h, s, &mut c, &mut q, &mut choked);
                }
                _ => {}
            }
            if st[s] == St::Own {
                let x = ((h.now - own_since[s]) as f64 / 1e6 / 30.0).min(1.0);
                rate[s] = 800e3 * (15e3f64 / 800e3).powf(x);
                lat[s] = (20e3 * (3000.0f64 / 20.0).powf(x)) as Tick;
            }
        }
        if owner == Some(PeerSlot(0))
            && f_took
            && loss(&h, 0) < crate::parole::RESTART_LOSSES
            && !(1..4).any(|s| !choked[s] && st[s] == St::Lurk)
            && let Some(s) = (1..4).find(|&s| st[s] == St::Lurk)
        {
            choked[s] = false;
            c.extend(h.unchoke(s as u32));
        }
        for s in 0..4 {
            while let Some(&(key, start)) = q[s].front() {
                let done = start.max(busy[s]) + (16384.0 / rate[s] * 1e6) as Tick;
                if done > h.now {
                    break;
                }
                q[s].pop_front();
                busy[s] = done;
                served[s] += 1;
                let generation = h.generation(key.piece.0);
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation,
                    dup: false,
                }));
            }
            if q[s].is_empty() {
                busy[s] = busy[s].max(h.now);
            }
        }
        if std::env::var("TRACE4").is_ok() && (h.now - t0) % ticks::secs(2) < ticks::ms(10) {
            eprintln!("  t {:.0} owner {:?} f_took {f_took} st {:?} choked {:?} nrecv {} out {:?} to {}", (h.now - t0) as f64 / 1e6, owner, st, choked, h.s.pieces[0].nrecv, h.s.pieces[0].marks, h.s.stats.timeouts);
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return (Some((h.now - t0) as f64 / 1e6), f_loss_max);
        }
    }
    (None, f_loss_max)
}

#[test]
fn adv_sybils_burn_the_honest_takeovers_then_trickle() {
    let r = sybil_burn(16384, 1e6, 64, 3600.0);
    eprintln!("16 MiB, F 1 MB/s: {r:?}");
    assert!(r.0.is_some_and(|t| t < 60.0), "verified after {:?} s; F lost {} takeovers", r.0, r.1);
}
