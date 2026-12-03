#![cfg(not(loom))]
#![allow(clippy::unwrap_used)]
//! Regressions from the first store review: cross-torrent eviction racing a release
//! the scheduler recycled in the same turn, and frames pinning whole pieces.

use std::sync::Arc;

#[cfg(not(miri))]
use librqbit_sha1_wrapper::{ISha1, Sha1};
use seedpipe_store::{PoolConfig, SlabPool, TorrentStore};
use seedpipe_types::{
    Admit, BLOCK_LEN, Gen, Geometry, ManualClock, PeerSlot, PieceIdx, SLAB_LEN, SlabBudget,
};

#[cfg(not(miri))]
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(data);
    h.finish()
}
#[cfg(miri)]
fn sha1(data: &[u8]) -> [u8; 20] {
    sha1_smol::Sha1::from(data).digest().bytes()
}

fn pool(cap_slabs: u64) -> SlabPool {
    SlabPool::new(
        PoolConfig {
            cap_bytes: cap_slabs * SLAB_LEN as u64,
            hot_bytes: 0,
            ..PoolConfig::default()
        },
        Arc::new(ManualClock::new(0)),
    )
}

fn torrent(pool: &SlabPool, piece_slabs: u32, pieces: u32) -> TorrentStore {
    let len = piece_slabs * SLAB_LEN;
    let geom = Geometry::new(len, &[(pieces * len) as u64]).unwrap();
    TorrentStore::new(pool, &geom, Box::new(|_, _| {}))
}

/// Inside a turn: reserve, download, publish and make evictable.
fn verified(t: &mut TorrentStore, p: PieceIdx) {
    let piece = t.begin(p, Gen(0)).unwrap();
    t.budget()
        .try_reserve(piece.num_slabs(), Admit::Normal)
        .unwrap();
    let data = vec![p.get() as u8; piece.len() as usize];
    for b in 0..piece.num_blocks() {
        let mut c = piece.claim(b, Gen(0)).unwrap();
        let n = c.buf().len();
        c.buf()
            .copy_from_slice(&data[b as usize * BLOCK_LEN as usize..][..n]);
        assert!(c.commit(PeerSlot(1)));
    }
    assert!(piece.finish_hash(&sha1(&data)).unwrap());
    t.publish(p, Gen(0)).unwrap();
    assert!(t.mark_evictable(p, true, 1));
}

/// The scheduler evicts A and recycles its slabs for C in one turn. A steal attempt
/// in that turn is refused, so `used` stays exact.
#[test]
fn steal_during_a_turn_is_refused() {
    let pool = pool(8);
    let mut t = torrent(&pool, 4, 4);
    t.begin_turn();
    verified(&mut t, PieceIdx(0));
    t.end_turn();

    t.begin_turn();
    t.budget().release(4);
    t.budget().try_reserve(4, Admit::Normal).unwrap();
    assert_eq!(
        pool.evict_coldest(4),
        0,
        "a torrent in a turn is not stolen from"
    );
    assert!(t.evict(PieceIdx(0)));
    t.end_turn();
    assert_eq!(pool.stats().used, 4);

    t.begin_turn();
    assert!(
        t.budget().try_reserve(8, Admit::Normal).is_err(),
        "cap of 8 holds"
    );
    t.end_turn();
}

/// A steal between turns is reported at the next turn. The scheduler's release of
/// the stolen piece is absorbed, so it cannot be recycled into a reservation that
/// skips the cap check.
#[test]
fn steal_between_turns_is_absorbed() {
    let pool = pool(8);
    let mut t = torrent(&pool, 4, 4);
    t.begin_turn();
    verified(&mut t, PieceIdx(0));
    t.end_turn();

    assert_eq!(pool.evict_coldest(4), 4);
    assert_eq!(pool.stats().used, 0, "the slabs are really free");

    let stolen = t.begin_turn();
    assert_eq!(stolen, vec![(PieceIdx(0), Gen(0))]);
    assert_eq!(pool.stats().used, 0);
    // Scheduler: Evicted(0) releases 4 (absorbed), then reserves 4 for piece 1,
    // which goes through the pool's cap check.
    t.budget().release(4);
    assert_eq!(
        t.budget().headroom(),
        8,
        "the absorbed release is not extra headroom"
    );
    t.budget().try_reserve(4, Admit::Normal).unwrap();
    t.end_turn();
    assert_eq!(pool.stats().used, 4);
    assert_eq!(t.budget_held(), 4);

    t.begin_turn();
    assert!(t.budget().try_reserve(8, Admit::Normal).is_err());
    assert!(t.budget().try_reserve(4, Admit::Normal).is_ok());
    t.end_turn();
}

/// A full pool takes idle torrents' colder pieces for a reserving torrent, but not
/// its own: the scheduler evicts those in its own order.
#[test]
fn reserve_steals_colder_pieces_from_idle_torrents() {
    let pool = pool(8);
    let mut a = torrent(&pool, 4, 4);
    let mut b = torrent(&pool, 4, 4);
    a.begin_turn();
    verified(&mut a, PieceIdx(0));
    a.end_turn();
    b.begin_turn();
    verified(&mut b, PieceIdx(0));
    assert!(b.mark_evictable(PieceIdx(0), false, 2));
    assert!(
        b.mark_evictable(PieceIdx(0), true, 5),
        "b's piece is newer than a's"
    );
    b.end_turn();

    b.begin_turn();
    b.budget().try_reserve(4, Admit::Normal).unwrap();
    b.end_turn();
    assert!(a.get(PieceIdx(0)).is_none(), "a's colder piece was taken");
    assert!(b.get(PieceIdx(0)).is_some());
    assert_eq!(a.begin_turn(), vec![(PieceIdx(0), Gen(0))]);
    a.budget().release(4);
    a.end_turn();
    assert_eq!(pool.stats().used, 8);

    b.begin_turn();
    assert!(
        b.budget().try_reserve(4, Admit::Normal).is_err(),
        "b's own piece is the coldest: its scheduler must evict it"
    );
    b.end_turn();
}

/// A one-byte frame of an evicted piece keeps one slab, not the whole piece.
#[test]
fn small_slice_pins_one_slab() {
    let pool = pool(64);
    let mut t = torrent(&pool, 16, 1);
    t.begin_turn();
    verified(&mut t, PieceIdx(0));
    let frame = t.get(PieceIdx(0)).unwrap().slice(0, 1);
    assert!(t.evict(PieceIdx(0)));
    t.budget().release(16);
    t.end_turn();
    let s = pool.stats();
    assert_eq!((s.live, s.orphans, s.used), (1, 1, 1));
    assert_eq!(&frame[..], &[0]);
    drop(frame);
    assert_eq!(pool.stats().used, 0);
}

/// Smart-ban reads a failed piece's blocks before the reset: Filled blocks only.
#[test]
fn filled_block_bytes_of_a_failed_piece() {
    let pool = pool(64);
    let mut t = torrent(&pool, 1, 2);
    t.begin_turn();
    let piece = t.begin(PieceIdx(1), Gen(0)).unwrap();
    t.budget()
        .try_reserve(piece.num_slabs(), Admit::Normal)
        .unwrap();
    let mut c = piece.claim(2, Gen(0)).unwrap();
    c.buf().fill(7);
    assert!(c.commit(PeerSlot(3)));
    let writing = piece.claim(1, Gen(0)).unwrap();
    let sum = |b: &[u8]| b.iter().map(|&x| x as u64).sum::<u64>();
    assert_eq!(piece.with_filled_block(2, sum), Some(7 * BLOCK_LEN as u64));
    assert_eq!(piece.with_filled_block(1, sum), None, "being written");
    assert_eq!(piece.with_filled_block(0, sum), None, "empty");
    assert_eq!(piece.with_filled_block(9, sum), None, "no such block");
    drop(writing);
    t.reset(PieceIdx(1));
    t.budget().release(1);
    t.end_turn();
}
