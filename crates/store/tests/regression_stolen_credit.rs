#![cfg(not(loom))]
#![allow(clippy::unwrap_used)]
//! Regression (review 2): a stolen piece's release must not be recycled past the cap.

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
fn verified(t: &mut TorrentStore, p: PieceIdx, tick: u64) {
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
    assert!(t.mark_evictable(p, true, tick));
}

/// A steals B's piece to fit its reservation. B's scheduler then releases the stolen
/// piece on `Event::Evicted` and reserves again in the same turn. Before the fix that
/// release was recycled without a cap check, spending the stolen reservation twice.
#[test]
fn stolen_reservation_recycled_by_victim_exceeds_cap() {
    let pool = pool(8);
    let mut a = torrent(&pool, 4, 4);
    let mut b = torrent(&pool, 4, 4);

    a.begin_turn();
    verified(&mut a, PieceIdx(0), 10); // a: 4 slabs, newer
    a.end_turn();
    b.begin_turn();
    verified(&mut b, PieceIdx(0), 1); // b: 4 slabs, coldest
    b.end_turn();
    assert_eq!(pool.stats().used, 8);

    // A's scheduler (Normal only) needs 4 more: the pool steals b's piece.
    a.begin_turn();
    for _ in 0..4 {
        a.budget().try_reserve(1, Admit::Normal).unwrap();
    }
    a.end_turn();
    assert_eq!(pool.stats().used, 8);

    // B's turn: Evicted(0) -> drop_piece -> release(4); schedule -> try_reserve(1) x4.
    assert_eq!(b.begin_turn(), vec![(PieceIdx(0), Gen(0))]);
    b.budget().release(4);
    let mut got = 0;
    for _ in 0..4 {
        if b.budget().try_reserve(1, Admit::Normal).is_ok() {
            got += 1;
        }
    }
    b.end_turn();

    // B's reservations must go through the cap check. The pool is full, so they
    // can only succeed by stealing a's (idle, evictable) piece in turn.
    let used = pool.stats().used;
    let held = a.budget_held() + b.budget_held();
    assert!(
        used <= 8 && used == held,
        "used={used} held={held} cap=8 (b reserved {got})"
    );
    let reported = a.begin_turn();
    assert_eq!(reported.len(), got / 4, "a learns of each steal");
    a.budget().release(4 * reported.len() as u32);
    a.end_turn();
    assert_eq!(pool.stats().used, a.budget_held() + b.budget_held());
}
