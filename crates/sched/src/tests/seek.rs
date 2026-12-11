//! The seek switches (docs/DESIGN.md §8 "Seeks on slow swarms"): re-armed
//! lateness checks, the seek rescue and critical span, the carried urgent
//! rate, closed ranges, and the slow rule counting a peer's own new work.

use seedpipe_types::{BlockKey, FileIdx, PeerSlot, PieceIdx, ReaderId, Tick, ticks};

use super::{H, KIB, MIB, requests, requests_to};
use crate::{Command, Event, MediaHints, NEVER, SchedConfig};

const PL: u64 = 256 * KIB;

/// Peers `0..rates.len()` hold everything, sampled at `rates` (bytes/s) and
/// 30 ms, unchoked, with the seek switches of `cfg`.
fn swarm(cfg: SchedConfig, piece_len: u64, rates: &[f64]) -> H {
    let mut h = H::seek(piece_len as u32, 512 * MIB, 64 * MIB, cfg);
    for (s, &r) in rates.iter().enumerate() {
        h.join(s as u32, None, true);
        h.sample(s as u32, r, ticks::ms(30));
        h.unchoke(s as u32);
    }
    h.tick();
    h
}

fn open_range(h: &mut H, id: u64, pos: u64, end: Option<u64>) -> Vec<Command> {
    h.ev(Event::ReaderOpen {
        id: ReaderId(id),
        file: FileIdx(0),
        pos,
        end,
        hints: MediaHints::default(),
    })
}

/// Advance to `t` with fresh snapshots.
fn tick_at(h: &mut H, t: Tick) -> Vec<Command> {
    h.at(t);
    h.s.eta_refresh_at = 0;
    h.tick()
}

/// The last piece a reader wants in its critical, urgent or readahead range.
fn wanted_end(h: &H, id: u64) -> u32 {
    let i = h.s.reader_info(ReaderId(id)).unwrap();
    i.critical.end.max(i.urgent.end).max(i.readahead.end)
}

#[test]
fn closed_range_wants_nothing_past_its_end() {
    let pos = 100 * PL + 64 * KIB;
    let end = pos + 4 * MIB;
    let last = (end - 1) / PL + 1;
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    // Another stream of the file plays far ahead: the closed range is a seek.
    h.open(9, 1500 * PL, None);
    let cmds = open_range(&mut h, 1, pos, Some(end));
    assert_eq!(wanted_end(&h, 1), last as u32);
    let i = h.s.reader_info(ReaderId(1)).unwrap();
    assert_eq!(
        i.urgent.end.max(i.critical.end),
        last as u32,
        "the whole range is due soon"
    );
    // Requests past the end are only the file's pinned head and tail.
    for (_, k, _) in requests(&cmds) {
        let p = k.piece.0 as u64;
        assert!(!(2..1500).contains(&p) || (100..last).contains(&p), "{k}");
    }
    h.s.check_invariants(&h.b).unwrap();

    // Off: the end is ignored and readahead runs on.
    let mut h = swarm(SchedConfig::default().without_seek_fixes(), PL, &[5e6; 4]);
    h.open(9, 1500 * PL, None);
    open_range(&mut h, 1, pos, Some(end));
    assert!(wanted_end(&h, 1) > last as u32 + 16);
}

#[test]
fn seek_reader_takes_the_urgent_rate_its_predecessor_measured() {
    let urgent_len = |carry: bool| {
        let cfg = SchedConfig {
            seek_rate_carry: carry,
            seek_critical_bytes: 0,
            ..SchedConfig::default()
        };
        let mut h = swarm(cfg, PL, &[5e6; 4]);
        h.open(1, 0, None);
        h.s.readers[0].adv_rate = 4e6;
        h.s.readers[0].adv_own = 4e6;
        h.ev(Event::ReaderClosed(ReaderId(1)));
        h.open(2, 200 * MIB, None);
        let r = h.s.readers.iter().find(|r| r.id == ReaderId(2)).unwrap();
        assert!(r.seek_at.is_some());
        let i = h.s.reader_info(ReaderId(2)).unwrap();
        (i.urgent.end - i.critical.start) as u64 * PL
    };
    // 1 MiB/s floor x 3 s without, 4 MB/s x 3 s with.
    let (off, on) = (urgent_len(false), urgent_len(true));
    assert!(off <= 4 * MIB, "{off}");
    assert!(on >= 11 * MIB, "{on}");
}

#[test]
fn seek_critical_range_covers_the_first_bytes_then_shrinks() {
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    h.open(1, 100 * PL, None);
    let i = h.s.reader_info(ReaderId(1)).unwrap();
    assert_eq!(i.critical, 100..116, "4 MiB critical after the seek");
    // Past `seek_rescue` a move replans with the normal 1 MiB.
    let t = h.now + ticks::secs(4);
    h.at(t);
    h.moved(1, 101 * PL);
    let i = h.s.reader_info(ReaderId(1)).unwrap();
    assert_eq!(i.critical, 101..105);
    // Off: 1 MiB from the start.
    let mut h = swarm(SchedConfig::default().without_seek_fixes(), PL, &[5e6; 4]);
    h.open(1, 100 * PL, None);
    assert_eq!(h.s.reader_info(ReaderId(1)).unwrap().critical, 100..104);
}

/// A slow peer is about to get piece `40` due in `dl` s: with its own new work
/// counted, three pieces given since the snapshot make it skip.
#[test]
fn slow_rule_counts_work_given_since_the_snapshot() {
    for own in [1.5, 0.0] {
        let cfg = SchedConfig {
            slow_eta_own: own,
            ..SchedConfig::default()
        };
        let mut h = swarm(cfg, PL, &[5e6, 5e6, 0.4e6]);
        assert!(!h.s.slow_skip(2, 40, 1.6, true), "in time with 2x slack");
        h.s.peers[2].as_mut().unwrap().live_bytes += 3 * PL;
        assert_eq!(h.s.slow_skip(2, 40, 1.6, true), own > 0.0, "own {own}");
        // Peers about as fast as the best are judged by the snapshot alone.
        h.s.peers[1].as_mut().unwrap().live_bytes += 40 * PL;
        assert!(!h.s.slow_skip(1, 40, 1.6, true));
    }
}

/// In one fill a rel-slow peer only gets pieces it finishes, after the work it
/// was given before them, with the 2x slack. Without the switch each piece is
/// judged alone: the peer stacks pieces it finishes only later.
#[test]
fn one_fill_does_not_stack_pieces_on_a_slow_peer() {
    let stacked = |own: f64| {
        let cfg = SchedConfig {
            slow_eta_own: own,
            ..SchedConfig::default().without_seek_fixes()
        };
        let mut h = swarm(cfg, PL, &[5e6, 5e6]);
        // Slow and far: a deep pipe (about 2.5 pieces).
        h.join(2, None, true);
        h.sample(2, 1e6, ticks::ms(400));
        h.unchoke(2);
        h.tick();
        let me = h.s.peers[2].as_ref().unwrap();
        let (snap, rate) = (me.eta_snap.unwrap(), me.snap_rate);
        assert!(h.s.rel_slow(me));
        let cmds = h.open(1, 0, None);
        h.s.check_invariants(&h.b).unwrap();
        let r = &h.s.readers[0];
        let crit = r.ranges[crate::reader::CRIT].clone();
        // Each piece's first block: the work given before it, then the piece.
        let mut before = 0u64;
        let mut late = 0;
        let mut seen = Vec::new();
        for k in requests_to(&cmds, 2) {
            let p = k.piece.0;
            if !crit.contains(&p) && !seen.contains(&p) {
                seen.push(p);
                let whole = ticks::as_secs_f64(snap) + (before + PL - 16 * KIB) as f64 / rate;
                if r.slow_dl_secs(p as u64 * PL, &h.s.cfg) < 2.0 * whole {
                    late += 1;
                }
            }
            before += 16 * KIB;
        }
        assert!(seen.len() >= 2, "{seen:?}");
        late
    };
    assert_eq!(stacked(1.5), 0);
    assert!(stacked(0.0) > 0, "the 6b0135a rule judged each piece alone");
}

/// A readahead request (no lateness check) whose piece the reader approaches
/// gets one; when it fires, the block is copied to another holder.
#[test]
fn readahead_request_entering_the_urgent_span_is_rearmed() {
    for rearm in [true, false] {
        let cfg = SchedConfig {
            urgent_rearm: rearm,
            seek_rescue: 0,
            seek_critical_bytes: 0,
            seek_rate_carry: false,
            ..SchedConfig::default()
        };
        let mut h = swarm(cfg, PL, &[5e6; 8]);
        h.open(1, 0, Some(1_000_000));
        let urg_end = h.s.reader_info(ReaderId(1)).unwrap().urgent.end;
        // A readahead request a few pieces past the urgent span.
        let find = |h: &H| {
            h.s.peers.iter().flatten().find_map(|p| {
                p.reqs
                    .iter()
                    .find(|e| e.key.piece.0 == urg_end + 2 && e.key.block == 0)
                    .map(|e| (p.slot.0, e.key, e.dup_at))
            })
        };
        let (slot, key, dup_at) = find(&h).expect("readahead request");
        assert_eq!(dup_at, NEVER);
        // The reader moves on: the piece is urgent now.
        h.moved(1, 6 * PL);
        assert!(
            h.s.reader_info(ReaderId(1))
                .unwrap()
                .urgent
                .contains(&(urg_end + 2))
        );
        let (_, _, dup_at) = find(&h).unwrap();
        if !rearm {
            assert_eq!(dup_at, NEVER);
            continue;
        }
        assert!(dup_at < NEVER && dup_at > h.now, "{dup_at}");
        // Due no later than the block's deadline (with the floor).
        let r = &h.s.readers[0];
        let dl = r.deadline_secs((urg_end as u64 + 2) * PL, &h.s.cfg);
        let floor = h.s.cfg.dup_late_floor;
        assert!(dup_at <= h.now + ticks::from_secs_f64(dl).max(floor) + 1);
        let cmds = tick_at(&mut h, dup_at);
        let copies: Vec<u32> = requests(&cmds)
            .into_iter()
            .filter(|r| r.1 == key)
            .map(|r| r.0)
            .collect();
        assert!(
            copies.iter().any(|&s| s != slot),
            "no copy on another holder: {copies:?}"
        );
        h.s.check_invariants(&h.b).unwrap();
    }
}

/// Right after a seek the rescue guards the whole urgent span: unsent blocks
/// of later pieces on a rel-slow peer move to a fast holder, without the
/// reader waiting and with the head rescue proper off.
#[test]
fn seek_rescue_moves_urgent_blocks_off_a_slow_peer() {
    let moved = |seek_rescue: Tick| {
        // 32 KiB pieces (2 blocks), 16 KiB critical: the slow peer's blocks
        // spread over several urgent pieces.
        let cfg = SchedConfig {
            seek_rescue,
            head_rescue_pieces: 0,
            seek_critical_bytes: 0,
            critical_bytes: 16 * KIB,
            ..SchedConfig::default()
        };
        let pl = 32 * KIB;
        let mut h = H::seek(pl as u32, 512 * MIB, 64 * MIB, cfg);
        for s in 0..3 {
            h.join(s, None, true);
        }
        h.sample(0, 5e6, ticks::ms(30));
        h.sample(1, 5e6, ticks::ms(30));
        // Slow and far: a deep queue that drains late.
        h.sample(2, 0.3e6, ticks::ms(300));
        h.unchoke(2);
        let mine: Vec<BlockKey> = requests_to(&h.open(1, 0, None), 2);
        assert!(mine.iter().any(|k| k.piece.0 >= 3), "{mine:?}");
        h.unchoke(0);
        h.unchoke(1);
        let now = h.now;
        let cmds = tick_at(&mut h, now + ticks::ms(100));
        h.s.check_invariants(&h.b).unwrap();
        cmds.iter()
            .filter(|c| {
                matches!(c, Command::Retract { peer, key }
                    if *peer == PeerSlot(2) && key.piece >= PieceIdx(2))
            })
            .count()
    };
    assert!(moved(ticks::secs(3)) > 0, "nothing moved off the slow peer");
    assert_eq!(moved(0), 0);
}

fn prebuffer(h: &mut H, id: u64, pos: u64) -> Vec<Command> {
    h.ev(Event::PrebufferOpen {
        id: ReaderId(id),
        file: FileIdx(0),
        pos,
        hints: MediaHints::default(),
    })
}

/// Re-aiming a prebuffer is not a seek: no 4 MiB critical span, no rescue.
#[test]
fn prebuffer_move_gets_no_seek_window() {
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    prebuffer(&mut h, 1, 100 * PL);
    assert_eq!(h.s.reader_info(ReaderId(1)).unwrap().critical, 100..104);
    let t = h.now + ticks::secs(5);
    h.at(t);
    h.moved(1, 300 * PL);
    assert_eq!(h.s.reader_info(ReaderId(1)).unwrap().critical, 300..304);
    assert_eq!(h.s.rescue_readers().count(), 0);
}

/// A player that opens inside a prebuffer's window starts playback: it gets
/// the seek window a fresh open gets.
#[test]
fn player_taking_over_a_prebuffer_gets_the_seek_window() {
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    prebuffer(&mut h, 1, 100 * PL);
    h.open(2, 100 * PL, None);
    let i = h.s.reader_info(ReaderId(2)).unwrap();
    assert_eq!(i.critical, 100..116);
    assert_eq!(h.s.rescue_readers().count(), 1);
}

/// The widened critical range ends with the seek window even when the reader
/// never moves (a timer replans it).
#[test]
fn seek_critical_range_ends_with_the_window_without_a_move() {
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    h.open(1, 100 * PL, None);
    assert_eq!(h.s.reader_info(ReaderId(1)).unwrap().critical, 100..116);
    let t0 = h.now;
    let end = t0 + ticks::secs(3);
    assert!(h.s.next_wakeup().is_some_and(|w| w <= end));
    for k in 1..=40 {
        tick_at(&mut h, t0 + k * ticks::ms(100));
        let crit = h.s.reader_info(ReaderId(1)).unwrap().critical;
        let after = h.s.readers[0].after_seek(h.now, &h.s.cfg);
        assert_eq!(crit.end > 104, after, "at {k}: {crit:?} after_seek {after}");
    }
    assert_eq!(h.s.reader_info(ReaderId(1)).unwrap().critical, 100..104);
    h.s.check_invariants(&h.b).unwrap();
}

/// A client reading the file in back-to-back closed chunks: the first chunk
/// is the file's first request (nothing to seek away from) and the next ones
/// carry the stream on, so their ends are ignored and readahead runs past
/// them. A closed range far away is a seek and keeps its end.
#[test]
fn chained_closed_chunks_keep_readahead() {
    const CHUNK: u64 = 2 * MIB;
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    let a = 100 * PL;
    open_range(&mut h, 1, a, Some(a + CHUNK));
    assert!(wanted_end(&h, 1) as u64 > (a + CHUNK) / PL + 4);
    h.moved(1, a + CHUNK);
    h.ev(Event::ReaderClosed(ReaderId(1)));
    open_range(&mut h, 2, a + CHUNK, Some(a + 2 * CHUNK));
    assert!(
        wanted_end(&h, 2) as u64 > (a + 2 * CHUNK) / PL + 4,
        "{}",
        wanted_end(&h, 2)
    );
    h.moved(2, a + 2 * CHUNK);
    h.ev(Event::ReaderClosed(ReaderId(2)));
    open_range(&mut h, 3, a + 2 * CHUNK, Some(a + 3 * CHUNK));
    assert!(wanted_end(&h, 3) as u64 > (a + 3 * CHUNK) / PL + 4);
    // A seek elsewhere: a fresh closed range, its end holds.
    h.ev(Event::ReaderClosed(ReaderId(3)));
    let b = 1000 * PL;
    open_range(&mut h, 4, b, Some(b + CHUNK));
    assert_eq!(wanted_end(&h, 4) as u64, (b + CHUNK) / PL);
    h.s.check_invariants(&h.b).unwrap();
}

/// A closed probe inside a prebuffer's window keeps the prebuffer's plan.
#[test]
fn closed_probe_inside_a_prebuffer_keeps_its_plan() {
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    prebuffer(&mut h, 1, 0);
    let before = wanted_end(&h, 1);
    assert!(before > 16);
    h.ev(Event::ReaderClosed(ReaderId(1)));
    open_range(&mut h, 2, 0, Some(2));
    assert_eq!(wanted_end(&h, 2), before);
}

/// A closed range read to its end (on a piece boundary) wants nothing more.
#[test]
fn closed_range_read_to_its_end_wants_nothing() {
    let mut h = swarm(SchedConfig::default(), PL, &[5e6; 4]);
    h.open(9, 1500 * PL, None);
    let pos = 100 * PL;
    let end = pos + 4 * MIB;
    open_range(&mut h, 1, pos, Some(end));
    assert_eq!(wanted_end(&h, 1), 116);
    h.moved(1, end);
    let i = h.s.reader_info(ReaderId(1)).unwrap();
    assert!(
        i.critical.is_empty() && i.urgent.is_empty() && i.readahead.is_empty(),
        "{i:?}"
    );
    h.s.check_invariants(&h.b).unwrap();
}
