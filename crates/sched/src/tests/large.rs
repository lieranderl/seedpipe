//! Large pieces in a small cache: the cap holds fewer than 4 of them, and the part
//! every player has played is freed slab by slab (docs/DESIGN.md §3 R3 and §6).

use std::collections::BTreeMap;

use seedpipe_types::{PieceIdx, ReaderId, SLAB_LEN, ticks};

use super::{H, Link, MIB, Sim};
use crate::{Command, Event, SchedConfig, cap_floor};

const PIECE: u64 = 16 * MIB;
/// What the cap holds of a film with such pieces: 3 of them.
const CAP: u64 = 48 * MIB;
/// How far behind a player nothing is freed.
const BEHIND: u64 = 24 * MIB;

/// A film of 12 pieces of `piece` bytes, a cache of 32 MiB, one peer of 12 MiB/s.
fn film(piece: u64) -> Sim {
    let h = H::seek(
        piece as u32,
        12 * piece,
        32 * MIB,
        SchedConfig {
            // Time passes in steps here, and a stall is none of these tests' business.
            stall_ladder: [ticks::secs(600); 4],
            ..SchedConfig::default()
        },
    );
    let mut sim = Sim::new(h);
    sim.check_every = 64;
    sim.add_peer(0, Link::new(ticks::ms(20), 12.0 * MIB as f64));
    sim
}

/// What the commands of a test did to the pieces.
#[derive(Default)]
struct Seen {
    fetched: BTreeMap<u32, u32>,
    trimmed: BTreeMap<u32, u16>,
    evicted: Vec<u32>,
}

impl Seen {
    fn note(&mut self, cmds: &[Command]) {
        for c in cmds {
            match c {
                Command::Publish { piece, .. } => *self.fetched.entry(piece.0).or_default() += 1,
                Command::Trim { piece, slabs } => {
                    let before = self.trimmed.insert(piece.0, *slabs);
                    assert!(before < Some(*slabs), "{piece}: {before:?} then {slabs}");
                }
                Command::Evict(piece) => {
                    self.trimmed.remove(&piece.0);
                    self.evicted.push(piece.0);
                }
                _ => {}
            }
        }
    }
}

fn feed(sim: &mut Sim, seen: &mut Seen, e: Event) {
    seen.note(&sim.feed(e));
}

fn open(sim: &mut Sim, seen: &mut Seen, id: u64, pos: u64) {
    let cmds = sim.h.open(id, pos, Some(4 * MIB));
    sim.absorb(&cmds);
    seen.note(&cmds);
}

/// The first byte of piece `p` in memory, or `None`.
fn starts_at(sim: &Sim, p: u32) -> Option<u64> {
    let freed = u64::from(sim.h.s.pieces[p as usize].freed);
    sim.h
        .s
        .is_verified(PieceIdx(p))
        .then(|| u64::from(p) * sim.h.s.lay.piece_len + freed * u64::from(SLAB_LEN))
}

fn readable(sim: &Sim, pos: u64) -> bool {
    starts_at(sim, (pos / sim.h.s.lay.piece_len) as u32).is_some_and(|from| from <= pos)
}

/// Player `id` plays from `from` to `to` at 4 MiB/s, 1 MiB at a time, waiting for
/// what is not there. It tells its position as the engine's streams do.
fn play(sim: &mut Sim, seen: &mut Seen, id: u64, from: u64, to: u64) {
    let mut pos = from;
    while pos < to {
        let deadline = sim.h.now + ticks::secs(60);
        while !readable(sim, pos) {
            let now = sim.h.now;
            assert!(now < deadline, "player {id} is stuck at {pos}");
            seen.note(&sim.run_until(now + ticks::ms(50)));
        }
        let now = sim.h.now;
        seen.note(&sim.run_until(now + ticks::ms(250)));
        pos += MIB;
        let id = ReaderId(id);
        feed(
            sim,
            seen,
            match pos % sim.h.s.lay.piece_len {
                0 => Event::ReaderMoved { id, pos },
                _ => Event::ReaderPlayed { id, pos },
            },
        );
    }
}

#[test]
fn the_least_cap_is_4_pieces_or_3_of_large_ones() {
    for (piece, cap) in [(1, 4), (4, 16), (8, 32), (12, 48), (16, 48), (32, 96)] {
        assert_eq!(cap_floor(piece * MIB), cap * MIB, "{piece} MiB");
    }
}

#[test]
fn the_played_part_of_a_piece_is_freed_behind_the_player() {
    let mut sim = film(PIECE);
    let mut seen = Seen::default();
    assert_eq!(sim.h.s.cap_bytes(), CAP);
    open(&mut sim, &mut seen, 1, 0);
    for pos in (0..160 * MIB).step_by(MIB as usize) {
        play(&mut sim, &mut seen, 1, pos, pos + MIB);
        // All of what a jump back of 24 MiB finds is there, and hardly more.
        for off in (pos + MIB).saturating_sub(BEHIND) / MIB..=pos / MIB {
            assert!(readable(&sim, off * MIB), "at {pos}: {off} MiB is gone");
        }
        let held = (0..12).filter_map(|p| starts_at(&sim, p)).min().unwrap();
        assert!(held + BEHIND + 2 * MIB >= pos, "at {pos}: held from {held}");
    }
    assert!(seen.trimmed.len() + seen.evicted.len() >= 8, "played parts");
    assert!(seen.fetched.values().all(|&n| n == 1), "{:?}", seen.fetched);
    let max = u64::from(sim.h.b.max_used) * u64::from(SLAB_LEN);
    assert!(max <= CAP, "{} MiB used", max / MIB);
}

/// A jump back within what is kept reads on from memory. Farther back the rest of
/// the piece is of no use: it is dropped and fetched again as a whole.
#[test]
fn a_jump_back_finds_24_mib_and_a_longer_one_fetches_the_piece_again() {
    let mut sim = film(PIECE);
    let mut seen = Seen::default();
    open(&mut sim, &mut seen, 1, 0);
    play(&mut sim, &mut seen, 1, 0, 74 * MIB);
    let id = ReaderId(1);
    let back = 74 * MIB - BEHIND;
    assert_eq!(back / PIECE, 3, "in the trimmed piece");
    assert!(seen.trimmed.contains_key(&3));
    seen.evicted.clear();
    feed(&mut sim, &mut seen, Event::ReaderMoved { id, pos: back });
    assert!(readable(&sim, back) && seen.evicted.is_empty());
    play(&mut sim, &mut seen, 1, back, 74 * MIB);
    assert_eq!(seen.fetched[&3], 1);

    // The start of piece 3, which is gone.
    let back = 49 * MIB;
    assert!(starts_at(&sim, 3).is_some_and(|from| from > back));
    feed(&mut sim, &mut seen, Event::ReaderMoved { id, pos: back });
    assert!(seen.evicted.contains(&3), "{:?}", seen.evicted);
    play(&mut sim, &mut seen, 1, back, 80 * MIB);
    assert_eq!(seen.fetched[&3], 2);
}

/// Most players jump by a new request: the old stream is closed and another opens.
#[test]
fn a_jump_back_by_a_new_request_reads_on_from_memory() {
    for close_first in [true, false] {
        let mut sim = film(PIECE);
        let mut seen = Seen::default();
        open(&mut sim, &mut seen, 1, 0);
        play(&mut sim, &mut seen, 1, 0, 74 * MIB);
        seen.evicted.clear();
        let back = 74 * MIB - BEHIND;
        let close = Event::ReaderClosed(ReaderId(1));
        if close_first {
            feed(&mut sim, &mut seen, close);
            open(&mut sim, &mut seen, 2, back);
        } else {
            open(&mut sim, &mut seen, 2, back);
            feed(&mut sim, &mut seen, close);
        }
        play(&mut sim, &mut seen, 2, back, 80 * MIB);
        assert!(seen.evicted.iter().all(|&p| p < 3), "{:?}", seen.evicted);
        assert!(seen.fetched.values().all(|&n| n == 1), "{:?}", seen.fetched);
    }
}

/// What one player has played and another still needs is not freed.
#[test]
fn a_second_player_keeps_what_it_needs() {
    let mut sim = film(PIECE);
    let mut seen = Seen::default();
    open(&mut sim, &mut seen, 1, 40 * MIB);
    open(&mut sim, &mut seen, 2, 33 * MIB);
    for step in 0..60 {
        for (id, start) in [(1, 40), (2, 33)] {
            let pos = (start + step) * MIB;
            play(&mut sim, &mut seen, id, pos, pos + MIB);
        }
        // The one behind, and its half of the 24 MiB (from where it started).
        for off in (33 + step).saturating_sub(11).max(33)..=33 + step {
            assert!(readable(&sim, off * MIB), "step {step}: {off} MiB is gone");
        }
    }
    assert!(seen.trimmed.len() + seen.evicted.len() >= 3);
    assert!(seen.fetched.values().all(|&n| n == 1), "{:?}", seen.fetched);
}

/// A stream that only looks something up, such as the film's index at its end, does
/// not cost the player what is kept behind it.
#[test]
fn a_short_look_elsewhere_keeps_all_of_24_mib_behind_the_player() {
    let mut sim = film(PIECE);
    let mut seen = Seen::default();
    open(&mut sim, &mut seen, 1, 0);
    play(&mut sim, &mut seen, 1, 0, 60 * MIB);
    open(&mut sim, &mut seen, 2, 11 * PIECE);
    play(&mut sim, &mut seen, 2, 11 * PIECE, 11 * PIECE + MIB);
    play(&mut sim, &mut seen, 1, 60 * MIB, 62 * MIB);
    for off in 38..=62 {
        assert!(readable(&sim, off * MIB), "{off} MiB is gone");
    }
}

/// A paused player finds its place as it left it.
#[test]
fn nothing_more_is_freed_behind_a_paused_player() {
    let mut sim = film(PIECE);
    let mut seen = Seen::default();
    open(&mut sim, &mut seen, 1, 0);
    play(&mut sim, &mut seen, 1, 0, 60 * MIB);
    feed(&mut sim, &mut seen, Event::ReaderPaused(ReaderId(1)));
    let trimmed = seen.trimmed.clone();
    let now = sim.h.now;
    seen.note(&sim.run_until(now + ticks::secs(60)));
    assert_eq!(seen.trimmed, trimmed);
    for off in 36..=60 {
        assert!(readable(&sim, off * MIB), "{off} MiB is gone");
    }
    play(&mut sim, &mut seen, 1, 60 * MIB, 100 * MIB);
    assert!(seen.fetched.values().all(|&n| n == 1), "{:?}", seen.fetched);
}

/// Pieces up to 12 MiB, and larger ones once the cap holds 4, stay whole.
#[test]
fn pieces_stay_whole_while_the_cap_holds_4() {
    let mut sim = film(12 * MIB);
    let mut seen = Seen::default();
    assert_eq!(sim.h.s.cap_bytes(), CAP);
    open(&mut sim, &mut seen, 1, 0);
    play(&mut sim, &mut seen, 1, 0, 100 * MIB);
    assert!(seen.trimmed.is_empty() && !seen.evicted.is_empty());

    let mut sim = film(PIECE);
    let mut seen = Seen::default();
    open(&mut sim, &mut seen, 1, 0);
    play(&mut sim, &mut seen, 1, 0, 60 * MIB);
    assert!(!seen.trimmed.is_empty());
    let grown = Event::CapChanged { bytes: 4 * PIECE };
    sim.h.b.cap = (4 * PIECE / u64::from(SLAB_LEN)) as u32;
    feed(&mut sim, &mut seen, grown);
    let trimmed = seen.trimmed.clone();
    play(&mut sim, &mut seen, 1, 60 * MIB, 160 * MIB);
    for (p, slabs) in &seen.trimmed {
        assert_eq!(trimmed.get(p), Some(slabs), "piece {p} after the cap grew");
    }
}
