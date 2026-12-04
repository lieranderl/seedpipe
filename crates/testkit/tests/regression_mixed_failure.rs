//! Regression (DESIGN §7, parole): a piece a reader waits on fails its hash, and
//! two equally fast peers refetch it, one of which always sends bad data. The
//! critical push alternates blocks between them, so without parole every
//! generation mixes good and bad blocks and fails: no sole-contributor strike, no
//! verified copy for smart-ban, a livelock (one CI trace: 2,814 resets in 20 s).
//! The later cases have the bad peer own a parole generation and give up its
//! last block (a Reject, or no answer until the request times out), so the good
//! peer completes it and the generation fails mixed again.
#![allow(clippy::unwrap_used)]

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use seedpipe_sched::{Command, Event, MediaHints, SchedConfig, Scheduler};
use seedpipe_testkit::budget::CountingBudget;
use seedpipe_types::{
    BitSet, BlockKey, FileIdx, Gen, Geometry, PeerSlot, PieceIdx, ReaderId, ticks,
};

const KIB: u64 = 1024;

#[derive(Clone, Copy, PartialEq)]
enum Defect {
    /// The bad peer answers every request.
    None,
    /// From generation 1 it rejects (BEP 6) the last block of piece 3.
    Reject,
    /// From generation 1 it never answers the last block of piece 3.
    Silent,
    /// From generation 1 it chokes us instead of sending the last block of
    /// piece 3, rejects what was pending (as a Fast peer does at a choke), and
    /// unchokes us once the generation is hashed.
    Choke,
}

struct Case {
    /// The bad peer takes slot 0, so it is scanned first.
    bad_first: bool,
    /// The good peer answers a request only once it is 30 ms old, so the bad
    /// peer wins the first block of each generation and owns it.
    good_lags: bool,
    defect: Defect,
}

/// Returns (hash failures, every piece published, bad peer disconnected).
fn run(case: &Case) -> (u32, bool, bool) {
    let pl = 64 * KIB;
    let geom = Arc::new(Geometry::new(pl as u32, &[4 * pl]).unwrap());
    let np = geom.num_pieces() as usize;
    let mut s = Scheduler::new(geom.clone(), SchedConfig::default());
    let mut b = CountingBudget::new(1024, 64);
    let mut out = Vec::new();
    let mut now = ticks::secs(100);
    let (good, bad) = if case.bad_first {
        (PeerSlot(1), PeerSlot(0))
    } else {
        (PeerSlot(0), PeerSlot(1))
    };
    let tick = if case.good_lags {
        ticks::ms(10)
    } else {
        ticks::ms(100)
    };
    for p in [PeerSlot(0), PeerSlot(1)] {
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
    // Requests a peer has yet to answer, with the time they were made.
    let mut queues: HashMap<u32, VecDeque<(BlockKey, Gen, u64)>> = HashMap::new();
    let mut owner: HashMap<(u32, u32, u16), u32> = HashMap::new();
    let mut alive = [true, true];
    let mut failures = 0u32;
    let mut published = [false; 4];
    // The bad peer has choked us until piece 3's generation is hashed.
    let mut bad_choked = false;
    for _round in 0..200_000 {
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
                        .push_back((key, generation, now));
                }
                Command::Retract { peer, key } | Command::Cancel { peer, key } => {
                    if let Some(q) = queues.get_mut(&peer.0) {
                        q.retain(|(k, _, _)| *k != key);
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
                        if piece.0 == 3 && bad_choked {
                            bad_choked = false;
                            s.on(Event::Unchoked(bad), now, &mut b, &mut out);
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
        // Both peers serve one request each per round, in slot order (equal speed).
        let mut any = false;
        for p in [PeerSlot(0), PeerSlot(1)] {
            if !alive[p.0 as usize] || (p == bad && bad_choked) {
                continue;
            }
            // The bad peer sends piece 3's first copy last, once all else verified.
            let others_pending = !published[0] || !published[1] || !published[2];
            if p == bad
                && others_pending
                && let Some(q) = queues.get_mut(&p.0)
            {
                if let Some(i) = q.iter().position(|(k, g, _)| !(k.piece.0 == 3 && g.0 == 0)) {
                    let x = q.remove(i).unwrap();
                    q.push_front(x);
                } else if !q.is_empty() {
                    continue;
                }
            }
            if case.good_lags
                && p == good
                && queues
                    .get(&p.0)
                    .and_then(|q| q.front())
                    .is_some_and(|x| now - x.2 < ticks::ms(30))
            {
                continue;
            }
            if let Some((key, generation, _)) = queues.get_mut(&p.0).and_then(VecDeque::pop_front) {
                any = true;
                if p == bad
                    && case.defect != Defect::None
                    && key.piece.0 == 3
                    && key.block == 3
                    && generation.0 >= 1
                {
                    now += ticks::ms(1);
                    if case.defect == Defect::Choke {
                        let pending: Vec<_> = std::iter::once(key)
                            .chain(queues.remove(&p.0).into_iter().flatten().map(|x| x.0))
                            .collect();
                        s.on(Event::Choked(p), now, &mut b, &mut out);
                        for key in pending {
                            s.on(
                                Event::Rejected {
                                    peer: p,
                                    key,
                                    refused: true,
                                },
                                now,
                                &mut b,
                                &mut out,
                            );
                        }
                        bad_choked = true;
                    }
                    if case.defect == Defect::Reject {
                        s.on(
                            Event::Rejected {
                                peer: p,
                                key,
                                refused: true,
                            },
                            now,
                            &mut b,
                            &mut out,
                        );
                    }
                    continue;
                }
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
        if !any && (case.good_lags || queues.values().all(VecDeque::is_empty)) {
            now += tick;
            s.on(Event::Tick, now, &mut b, &mut out);
        }
    }
    (
        failures,
        published.iter().all(|&x| x),
        !alive[bad.0 as usize],
    )
}

fn check(case: &Case, max_failures: u32) {
    let (failures, done, banned) = run(case);
    assert!(
        done,
        "livelock: {failures} hash failures, bad peer banned: {banned}"
    );
    assert!(failures <= max_failures, "{failures} hash failures");
}

#[test]
fn a_bad_peer_mixed_into_a_waited_piece_does_not_livelock() {
    let case = Case {
        bad_first: false,
        good_lags: false,
        defect: Defect::None,
    };
    // The bad peer's sole copy, two mixed generations, then parole.
    check(&case, 4);
}

#[test]
fn a_bad_owner_that_rejects_its_last_block_gives_way() {
    let case = Case {
        bad_first: true,
        good_lags: true,
        defect: Defect::Reject,
    };
    // As above, plus the parole generation the bad owner gave up.
    check(&case, 5);
}

#[test]
fn a_bad_owner_that_chokes_us_before_its_last_block_gives_way() {
    let case = Case {
        bad_first: true,
        good_lags: true,
        defect: Defect::Choke,
    };
    check(&case, 5);
}

#[test]
fn a_bad_owner_that_never_sends_its_last_block_gives_way() {
    let case = Case {
        bad_first: true,
        good_lags: true,
        defect: Defect::Silent,
    };
    check(&case, 5);
}
