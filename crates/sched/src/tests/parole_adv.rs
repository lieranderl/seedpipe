//! Adversarial probes of the parole rules (PR #6 and #8 reviews).

use std::collections::VecDeque;

use seedpipe_types::{BlockKey, PeerSlot, PieceIdx, Tick, ticks};

use super::{H, KIB, MIB};
use crate::{Command, Event, SchedConfig};

#[derive(Clone, Copy, Debug)]
struct Restarter {
    piece_kib: u64,
    /// The attacker reconnects in a fresh slot once it is barred.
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
            let generation = h.req_gen(0, key);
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
        let (t, restarts, _) = restarter(v, 600.0);
        eprintln!("{v:?}: {t:?} s, {restarts} restarts");
        // One wasted takeover: S fetches `at` of the piece, then all of it.
        let limit = 4096.0 * 1024.0 / 100e3 * (1.0 + at) + 15.0;
        assert!(
            t.is_some_and(|t| t < limit) && restarts <= 2,
            "{v:?}: verified after {t:?} s (limit {limit:.0} s), {restarts} restarts"
        );
    }
}

/// The restarter reconnects in a fresh slot each time it is barred: the
/// budget is per piece, so its progress is thrown away once all the same.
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
        t.is_some_and(|t| t < 4096.0 * 1024.0 / 100e3 * 1.8 + 15.0),
        "{v:?}: verified after {t:?} s, {restarts} restarts, {slots} slots"
    );
}

/// Parole records are keyed by slot, and slots are reused: a peer that
/// connects in the slot a barred peer left must not inherit the bar, nor a
/// next-owner claim (review of PR #6, round 3; PR #8, round 4: the heir's
/// connect-time check was untested).
#[test]
fn adv_a_peer_in_a_reused_slot_inherits_nothing() {
    let mut h = H::new(256 * KIB as u32, 8 * MIB, 64 * MIB, SchedConfig::default());
    h.join(0, None, true);
    h.join(1, None, true);
    h.sample(0, 1e5, ticks::ms(30));
    h.sample(1, 8e6, ticks::ms(20));
    h.s.pieces[0].mixed_fails = 2;
    h.unchoke(0);
    h.unchoke(1);
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.s.pieces[0].records.push(crate::parole::Record {
        peer: PeerSlot(1),
        since: h.now,
        barred: true,
    });
    h.s.pieces[0].heir = Some(crate::parole::Heir {
        peer: PeerSlot(1),
        since: h.now,
    });
    let q = |h: &H| h.s.peers[1].as_ref().unwrap().clone();
    assert!(h.s.parole_record(&q(&h), 0).is_some_and(|r| r.barred));
    assert!(h.s.solo_blocked(0, 0), "the heir comes first");
    let t = h.now + ticks::secs(1);
    h.at(t);
    h.ev(Event::PeerLeft(PeerSlot(1)));
    // The newcomer is slow: only an inherited claim would put it first.
    h.join(1, None, true);
    h.sample(1, 1e4, ticks::ms(20));
    h.unchoke(1);
    assert!(
        h.s.parole_record(&q(&h), 0).is_none(),
        "the new peer inherited the bar"
    );
    assert!(
        !h.s.solo_blocked(0, 0),
        "the new peer inherited the heir's claim"
    );
}

/// Honest F (slot 0, `f_rate`) and malicious M (slot 1, up to 8 MB/s), all
/// data honest. M owns first (it looks fastest), then trickles (ramping down
/// to 15 KB/s, 3 s latency over `ramp` s, within every timeout) until F takes
/// the piece over for speed; while F owns a generation it took over, M shows
/// its full speed and takes the piece back. Being taken over is no loss for
/// F unless it was paused or overdue, so M cannot burn F's takeovers.
/// Returns (seconds to verify, F's losses, M's losses).
fn burn(
    piece_kib: u64,
    f_rate: f64,
    m_fast: f64,
    ramp: f64,
    horizon_s: f64,
) -> (Option<f64>, u8, u8) {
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
            .records
            .iter()
            .find(|x| x.peer == PeerSlot(s))
            .map_or(0, |x| x.barred as u8)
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
        let f_took =
            h.s.aux
                .get(h.s.pieces[0].aux)
                .is_some_and(|a| a.owner == Some(PeerSlot(0)) && a.tenure.took_over);
        let f_barred = loss(&h, 0) >= 1;
        if owner == Some(PeerSlot(0)) && f_took && !f_barred {
            // Show full speed (as when serving other pieces) to take it back.
            trickle_since = None;
            m_rate = m_fast;
            m_lat = ticks::ms(20);
            h.sample(1, m_fast, ticks::ms(20));
        } else if owner == Some(PeerSlot(1)) {
            let since = *trickle_since.get_or_insert(h.now);
            let x = ((h.now - since) as f64 / 1e6 / ramp).min(1.0);
            // Ramp down to a trickle: 15 kB/s at 3 s latency.
            m_rate = 800e3 * (15e3_f64 / 800e3).powf(x);
            m_lat = (20e3 * (3000.0_f64 / 20.0).powf(x)) as Tick;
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
                let generation = h.req_gen(s as u32, key);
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
fn restarter_real(
    piece_kib: u64,
    at: f64,
    warm: u32,
    reconnect: bool,
    horizon_s: f64,
) -> (Option<f64>, u32, u32) {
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
                let generation = h.req_gen(s as u32, key);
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
            r.0,
            r.1,
            r.2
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
            .records
            .iter()
            .find(|x| x.peer == PeerSlot(s))
            .map_or(0, |x| x.barred as u8)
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
        let f_took =
            h.s.aux
                .get(h.s.pieces[0].aux)
                .is_some_and(|a| a.owner == Some(PeerSlot(0)) && a.tenure.took_over);
        f_loss_max = f_loss_max.max(loss(&h, 0));
        let choke = |h: &mut H,
                     s: usize,
                     c: &mut Vec<Command>,
                     q: &mut [VecDeque<(BlockKey, Tick)>; 4],
                     choked: &mut [bool; 4]| {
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
            && loss(&h, 0) < 1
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
                let generation = h.req_gen(s as u32, key);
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
            return (Some((h.now - t0) as f64 / 1e6), f_loss_max);
        }
    }
    (None, f_loss_max)
}

#[test]
fn adv_sybils_burn_the_honest_takeovers_then_trickle() {
    let r = sybil_burn(16384, 1e6, 64, 3600.0);
    eprintln!("16 MiB, F 1 MB/s: {r:?}");
    assert!(
        r.0.is_some_and(|t| t < 60.0),
        "verified after {:?} s; F lost {} takeovers",
        r.0,
        r.1
    );
}

/// What an attacker connection does with the piece once it owns it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    /// Chokes us at once (wipes the owner's progress for nothing).
    Wipe,
    /// Sends 4 good blocks within half a second, then chokes us.
    Hop,
    /// Sends every block asked, at full speed, one of them bad.
    Spoil,
    /// Sends good blocks, slowing from 8 MB/s to 15 KB/s over 30 s.
    Trickle,
}

#[derive(Clone, Copy, Debug)]
struct Attack {
    piece_kib: u64,
    /// Honest S's rate (bytes/s); it is the only honest holder.
    s_rate: f64,
    /// Attacker connections present from the start.
    sybils: u32,
    /// Attacker connections in all: when one is done (it lost the piece, or
    /// was banned), it leaves and a fresh one connects, in the lowest free
    /// slot, until this many have been used.
    conns: u32,
    /// Fraction of the piece S must have before an attacker strikes.
    at: f64,
    act: Act,
    /// The attackers present from the start unchoke us at once, so one of
    /// them (faster than S) owns the first generation by turn.
    first: bool,
    /// S chokes us for 0.3 s every 10 s.
    s_chokes: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum A {
    Lurk,
    Own,
    Done,
}

/// Honest S (slot 0) and attacker connections (8 MB/s, sampled, choking us
/// while they lurk) hold a parole piece; every other piece they serve
/// honestly at once. When S owns the piece and has `at` of it, one lurking
/// attacker unchokes us (it takes the piece over by speed) and plays `act`.
/// Returns (seconds to verify, hash failures, takeovers by attackers).
fn attack(v: Attack, horizon_s: f64) -> (Option<f64>, u32, u32) {
    let pl = v.piece_kib * KIB;
    let mut h = H::new(pl as u32, 8 * pl, 512 * MIB, SchedConfig::default());
    let nblocks = (pl / 16384) as u16;
    h.join(0, None, true);
    h.sample(0, v.s_rate, ticks::ms(30));
    h.s.pieces[0].mixed_fails = 2;
    let t0 = h.now;
    let mut c = h.unchoke(0);
    let mut st: Vec<Option<A>> = vec![None];
    let mut since: Vec<Tick> = vec![0];
    for _ in 0..v.sybils {
        let s = st.len() as u32;
        c.extend(h.join(s, None, true));
        h.sample(s, 8e6, ticks::ms(20));
        st.push(Some(A::Lurk));
        since.push(0);
    }
    let mut used = v.sybils;
    if v.first {
        for s in 1..st.len() {
            c.extend(h.unchoke(s as u32));
        }
    }
    let mut s_choked = false;
    c.extend(h.open(1, 0, Some(400_000)));
    let mut sq: VecDeque<(BlockKey, Tick)> = VecDeque::new();
    let mut s_busy: Tick = 0;
    let mut mq: Vec<VecDeque<(BlockKey, Tick)>> = vec![VecDeque::new(); 64];
    let mut sent_own: Vec<u32> = vec![0; 64];
    let mut bad: Option<seedpipe_types::Gen> = None;
    let (mut failures, mut takeovers) = (0u32, 0u32);
    let end = t0 + (horizon_s * 1e6) as Tick;
    while h.now < end {
        for cmd in std::mem::take(&mut c) {
            match cmd {
                Command::Request { peer, key, .. } => {
                    c.extend(h.ev(Event::Sent { peer, key }));
                    let s = peer.0 as usize;
                    if s == 0 {
                        sq.push_back((key, h.now + ticks::ms(30)));
                    } else if key.piece.0 != 0 {
                        let g = h.req_gen(peer.0, key);
                        c.extend(h.ev(Event::BlockDone {
                            peer,
                            key,
                            generation: g,
                            dup: false,
                        }));
                    } else {
                        mq[s].push_back((key, h.now + ticks::ms(20)));
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    if peer.0 == 0 {
                        sq.retain(|x| x.0 != key);
                    } else {
                        mq[peer.0 as usize].retain(|x| x.0 != key);
                    }
                }
                Command::Disconnect { peer, .. } => {
                    if let Some(x) = st.get_mut(peer.0 as usize) {
                        *x = None;
                    }
                }
                cmd @ Command::Hash { piece, .. } if piece.0 != 0 => {
                    c.extend(h.hash_all(&[cmd], true));
                }
                cmd @ Command::Hash { .. } => {
                    let g = h.generation(0);
                    c.extend(h.hash_all(&[cmd], bad != Some(g)));
                    if h.generation(0) != g {
                        failures += 1;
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
        if v.s_chokes {
            let el = (h.now - t0) as f64 / 1e6;
            let phase = el % 10.0;
            if !s_choked && (5.0..5.3).contains(&phase) {
                s_choked = true;
                c.extend(h.ev(Event::Choked(PeerSlot(0))));
                for (key, _) in std::mem::take(&mut sq) {
                    c.extend(h.ev(Event::Rejected {
                        peer: PeerSlot(0),
                        key,
                        refused: false,
                    }));
                }
            } else if s_choked && !(5.0..5.3).contains(&phase) {
                s_choked = false;
                c.extend(h.unchoke(0));
            }
        }
        let owner = h.s.parole_owner(0);
        let nrecv = h.s.pieces[0].nrecv;
        // Attackers: track ownership, strike, leave when done.
        for s in 1..st.len() {
            let me = owner == Some(PeerSlot(s as u32));
            match st[s] {
                Some(A::Lurk) | Some(A::Done) if me => {
                    st[s] = Some(A::Own);
                    since[s] = h.now;
                    sent_own[s] = 0;
                    takeovers += 1;
                    if v.act == Act::Wipe {
                        c.extend(h.ev(Event::Choked(PeerSlot(s as u32))));
                        for (key, _) in std::mem::take(&mut mq[s]) {
                            c.extend(h.ev(Event::Rejected {
                                peer: PeerSlot(s as u32),
                                key,
                                refused: false,
                            }));
                        }
                    }
                }
                Some(A::Own) if !me => {
                    st[s] = Some(A::Done);
                    if used < v.conns {
                        used += 1;
                        c.extend(h.ev(Event::PeerLeft(PeerSlot(s as u32))));
                        mq[s].clear();
                        c.extend(h.join(s as u32, None, true));
                        h.sample(s as u32, 8e6, ticks::ms(20));
                        st[s] = Some(A::Lurk);
                    }
                }
                _ => {}
            }
        }
        let striking = st.contains(&Some(A::Own));
        if !striking
            && owner == Some(PeerSlot(0))
            && f64::from(nrecv) >= v.at * f64::from(nblocks)
            && let Some(s) = (1..st.len()).find(|&s| st[s] == Some(A::Lurk))
            && h.s.peers[s].as_ref().is_some_and(|p| p.choked)
        {
            h.sample(s as u32, 8e6, ticks::ms(20));
            c.extend(h.unchoke(s as u32));
        }
        // S delivers at its rate.
        while let Some(&(key, start)) = sq.front() {
            let done = start.max(s_busy) + (16384.0 / v.s_rate * 1e6) as Tick;
            if done > h.now {
                break;
            }
            sq.pop_front();
            s_busy = done;
            let g = h.req_gen(0, key);
            c.extend(h.ev(Event::BlockDone {
                peer: PeerSlot(0),
                key,
                generation: g,
                dup: false,
            }));
        }
        if sq.is_empty() {
            s_busy = s_busy.max(h.now);
        }
        // The owning attacker plays its act.
        for s in 1..st.len() {
            if st[s] != Some(A::Own) || h.s.peers[s].as_ref().is_none_or(|p| p.choked) {
                continue;
            }
            let el = (h.now - since[s]) as f64 / 1e6;
            let (n, stop) = match v.act {
                Act::Wipe => (0, false),
                Act::Hop => (
                    if el >= 0.4 {
                        4u32.saturating_sub(sent_own[s])
                    } else {
                        0
                    },
                    el >= 0.45,
                ),
                Act::Spoil => (u32::MAX, false),
                Act::Trickle => {
                    let x = (el / 30.0).min(1.0);
                    let rate = 8e6 * (15e3f64 / 8e6).powf(x);
                    // Blocks due by now at this rate.
                    let due = (el * rate / 16384.0) as u32;
                    (due.saturating_sub(sent_own[s]).min(64), false)
                }
            };
            for _ in 0..n {
                let Some((key, _)) = mq[s].pop_front() else {
                    break;
                };
                let g = h.req_gen(s as u32, key);
                if v.act == Act::Spoil {
                    bad = Some(g);
                }
                sent_own[s] += 1;
                c.extend(h.ev(Event::BlockDone {
                    peer: PeerSlot(s as u32),
                    key,
                    generation: g,
                    dup: false,
                }));
            }
            if stop {
                c.extend(h.ev(Event::Choked(PeerSlot(s as u32))));
                for (key, _) in std::mem::take(&mut mq[s]) {
                    c.extend(h.ev(Event::Rejected {
                        peer: PeerSlot(s as u32),
                        key,
                        refused: false,
                    }));
                }
            }
        }
        c.extend(h.tick());
        if h.s.is_verified(PieceIdx(0)) {
            return (Some((h.now - t0) as f64 / 1e6), failures, takeovers);
        }
    }
    (None, failures, takeovers)
}

/// Attackers of every kind and number, present from the start or
/// reconnecting, against one slow honest holder S: each wipes, hops, spoils
/// or trickles once it owns the piece, by takeover or (`first`) by turn, while
/// S also chokes us now and then. The piece never takes more than S alone plus
/// one wiped fetch, one pause or overdue window and a strike (review of PR
/// #8: one corrupt takeover, then wipes per connection, 156-2091 s against
/// 42-168 s alone; a 4-block hopper took over without limit, 248 s against
/// 11 s; an attacker owning by turn while S chokes now and then livelocked a
/// 4 MiB piece, 667 failures).
fn attack_bound(kib: u64, acts: &[Act], mixes: &[(u32, u32)], ats: &[f64], firsts: &[bool]) {
    let s_rate = 100e3;
    let alone = kib as f64 * 1024.0 / s_rate;
    for &act in acts {
        for &(sybils, conns) in mixes {
            for &at in ats {
                for &first in firsts {
                    for s_chokes in [false, true] {
                        let v = Attack {
                            piece_kib: kib,
                            s_rate,
                            sybils,
                            conns,
                            at,
                            act,
                            first,
                            s_chokes,
                        };
                        let (t, failures, takeovers) = attack(v, 3.0 * alone + 300.0);
                        eprintln!("{v:?}: {t:?} s, {failures} failures, {takeovers} takeovers");
                        let limit = alone * (1.0 + at) + 60.0;
                        assert!(
                            t.is_some_and(|t| t < limit),
                            "{v:?}: verified after {t:?} s (S alone {alone:.0} s, limit \
                             {limit:.0} s), {failures} failures, {takeovers} takeovers"
                        );
                        // Each attacker connection spoils at most the
                        // generations it owns alone, and is struck for each.
                        assert!(failures <= conns + 1, "{v:?}: {failures} failures");
                    }
                }
            }
        }
    }
}

#[test]
fn adv_attackers_cost_at_most_one_wipe_per_piece() {
    attack_bound(
        4096,
        &[Act::Wipe, Act::Hop, Act::Spoil, Act::Trickle],
        &[(1, 1), (4, 10)],
        &[0.9],
        &[false, true],
    );
}

/// The full sweep (16 MiB too, more attacker mixes): slow, so not run by
/// default.
#[test]
#[ignore]
fn adv_attackers_cost_at_most_one_wipe_per_piece_sweep() {
    for kib in [4096, 16384] {
        attack_bound(
            kib,
            &[Act::Wipe, Act::Hop, Act::Spoil, Act::Trickle],
            &[(1, 1), (1, 6), (4, 4), (4, 10)],
            &[0.5, 0.9],
            &[false, true],
        );
    }
}
