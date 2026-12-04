//! Regression (DESIGN §7, parole): a piece a reader waits on fails its hash, and
//! two equally fast peers refetch it, one of which always sends bad data. The
//! critical push alternates blocks between them, so without parole every
//! generation mixes good and bad blocks and fails: no sole-contributor strike, no
//! verified copy for smart-ban, a livelock (one CI trace: 2,814 resets in 20 s).
#![allow(clippy::unwrap_used)]

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use seedpipe_sched::{Command, Event, MediaHints, SchedConfig, Scheduler};
use seedpipe_testkit::budget::CountingBudget;
use seedpipe_types::{
    BitSet, BlockKey, FileIdx, Gen, Geometry, PeerSlot, PieceIdx, ReaderId, ticks,
};

const KIB: u64 = 1024;

/// Returns (hash failures, every piece published, bad peer disconnected).
fn run() -> (u32, bool, bool) {
    let pl = 64 * KIB;
    let geom = Arc::new(Geometry::new(pl as u32, &[4 * pl]).unwrap());
    let np = geom.num_pieces() as usize;
    let mut s = Scheduler::new(geom.clone(), SchedConfig::default());
    let mut b = CountingBudget::new(1024, 64);
    let mut out = Vec::new();
    let mut now = ticks::secs(100);
    let good = PeerSlot(0);
    let bad = PeerSlot(1);
    for p in [good, bad] {
        let mut has = BitSet::full(np);
        if p == good {
            has.set(3, false);
        }
        s.on(
            Event::PeerJoined {
                peer: p,
                has,
                fast: true,
                reqq: 250,
            },
            now,
            &mut b,
            &mut out,
        );
        s.on(Event::Unchoked(p), now, &mut b, &mut out);
    }
    s.on(
        Event::ReaderOpen {
            id: ReaderId(1),
            file: FileIdx(0),
            pos: 0,
            hints: MediaHints::default(),
        },
        now,
        &mut b,
        &mut out,
    );
    let mut queues: HashMap<u32, VecDeque<(BlockKey, Gen)>> = HashMap::new();
    let mut owner: HashMap<(u32, u32, u16), u32> = HashMap::new();
    let mut alive = [true, true];
    let mut failures = 0u32;
    let mut published = [false; 4];
    for _round in 0..20_000 {
        let cmds = std::mem::take(&mut out);
        for c in cmds {
            match c {
                Command::Request {
                    peer,
                    key,
                    generation,
                    ..
                } => {
                    queues
                        .entry(peer.0)
                        .or_default()
                        .push_back((key, generation));
                }
                Command::Retract { peer, key } | Command::Cancel { peer, key } => {
                    if let Some(q) = queues.get_mut(&peer.0) {
                        q.retain(|(k, _)| *k != key);
                    }
                }
                Command::Hash {
                    piece,
                    generation,
                    to,
                    ..
                } => {
                    let nb = geom.piece_size(piece).div_ceil(16 * 1024) as u16;
                    if to == geom.piece_size(piece) {
                        // Piece 3 verifies only if the good peer sent every block.
                        let ok = piece.0 != 3
                            || (0..nb)
                                .all(|bk| owner.get(&(piece.0, generation.0, bk)) == Some(&good.0));
                        if !ok {
                            failures += 1;
                        }
                        // The good peer gets piece 3 once the bad peer's sole copy failed.
                        if !ok && piece.0 == 3 && generation.0 == 0 {
                            s.on(
                                Event::Have {
                                    peer: good,
                                    piece: PieceIdx(3),
                                },
                                now,
                                &mut b,
                                &mut out,
                            );
                        }
                        s.on(
                            Event::HashProgress {
                                piece,
                                generation,
                                upto: to,
                                verdict: Some(ok),
                            },
                            now,
                            &mut b,
                            &mut out,
                        );
                    } else {
                        s.on(
                            Event::HashProgress {
                                piece,
                                generation,
                                upto: to,
                                verdict: None,
                            },
                            now,
                            &mut b,
                            &mut out,
                        );
                    }
                }
                Command::Publish { piece, .. } => published[piece.usize()] = true,
                Command::Disconnect { peer, .. } => {
                    alive[peer.0 as usize] = false;
                    queues.remove(&peer.0);
                }
                _ => {}
            }
        }
        if published.iter().all(|&x| x) || failures > 50 {
            break;
        }
        // Both peers serve one request each per round, good peer first (equal speed).
        let mut any = false;
        for p in [good, bad] {
            if !alive[p.0 as usize] {
                continue;
            }
            // The bad peer sends piece 3's first copy last, once all else verified.
            let others_pending = !published[0] || !published[1] || !published[2];
            if p == bad
                && others_pending
                && let Some(q) = queues.get_mut(&p.0)
            {
                if let Some(i) = q.iter().position(|(k, g)| !(k.piece.0 == 3 && g.0 == 0)) {
                    let x = q.remove(i).unwrap();
                    q.push_front(x);
                } else if !q.is_empty() {
                    continue;
                }
            }
            if let Some((key, generation)) = queues.get_mut(&p.0).and_then(VecDeque::pop_front) {
                any = true;
                let k = (key.piece.0, generation.0, key.block);
                let dup = owner.contains_key(&k);
                if !dup {
                    owner.insert(k, p.0);
                }
                now += ticks::ms(1);
                s.on(Event::Sent { peer: p, key }, now, &mut b, &mut out);
                s.on(
                    Event::BlockDone {
                        peer: p,
                        key,
                        generation,
                        dup,
                    },
                    now,
                    &mut b,
                    &mut out,
                );
            }
        }
        if !any && queues.values().all(VecDeque::is_empty) {
            now += ticks::ms(100);
            s.on(Event::Tick, now, &mut b, &mut out);
        }
    }
    (failures, published.iter().all(|&x| x), !alive[1])
}

#[test]
fn a_bad_peer_mixed_into_a_waited_piece_does_not_livelock() {
    let (failures, done, banned) = run();
    assert!(
        done,
        "livelock: {failures} hash failures, bad peer banned: {banned}"
    );
    // The bad peer's sole copy, two mixed generations, then parole.
    assert!(failures <= 4, "{failures} hash failures");
}
