#![cfg(not(loom))]
#![allow(clippy::unwrap_used)]
//! Freeing the played part of a verified piece (docs/DESIGN.md §5 and §6): what is
//! left is served as before, and the memory is counted until nobody holds it.

use std::sync::Arc;

#[cfg(not(miri))]
use librqbit_sha1_wrapper::{ISha1, Sha1};
use seedpipe_store::{PoolConfig, Residency, SlabPool, TorrentStore};
use seedpipe_types::{
    Admit, BLOCK_LEN, Gen, Geometry, ManualClock, PeerSlot, PieceIdx, SLAB_LEN, SlabBudget,
};

const P0: PieceIdx = PieceIdx(0);
/// 3.5 slabs, so the last one is short.
const LEN: u32 = 3 * SLAB_LEN + SLAB_LEN / 2;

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

fn pool() -> SlabPool {
    SlabPool::new(
        PoolConfig {
            cap_bytes: 64 * u64::from(SLAB_LEN),
            hot_bytes: 0,
            ..PoolConfig::default()
        },
        Arc::new(ManualClock::new(0)),
    )
}

fn torrent(pool: &SlabPool) -> TorrentStore {
    let geom = Geometry::new(LEN, &[2 * u64::from(LEN)]).unwrap();
    let mut t = TorrentStore::new(pool, &geom, Box::new(|_, _| {}));
    t.begin_turn();
    t
}

fn data() -> Vec<u8> {
    (0..LEN).map(|i| (i / 251 + i) as u8).collect()
}

fn download(t: &mut TorrentStore, p: PieceIdx) {
    let piece = t.begin(p, Gen(0)).unwrap();
    t.budget()
        .try_reserve(piece.num_slabs(), Admit::Normal)
        .unwrap();
    let data = data();
    for b in 0..piece.num_blocks() {
        let mut c = piece.claim(b, Gen(0)).unwrap();
        let n = c.buf().len();
        c.buf()
            .copy_from_slice(&data[b as usize * BLOCK_LEN as usize..][..n]);
        assert!(c.commit(PeerSlot(1)));
    }
    assert!(piece.finish_hash(&sha1(&data)).unwrap());
    t.publish(p, Gen(0)).unwrap();
}

/// What the actor does for `Command::Trim`.
fn trim(t: &mut TorrentStore, p: PieceIdx, slabs: u16, freed: u32) {
    assert!(t.trim(p, slabs));
    t.budget().release(freed);
}

fn turn(t: &mut TorrentStore) -> Vec<(PieceIdx, Gen)> {
    t.end_turn();
    t.begin_turn()
}

#[test]
fn the_rest_of_a_trimmed_piece_is_served_as_before() {
    let pool = pool();
    let mut t = torrent(&pool);
    download(&mut t, P0);
    let data = data();
    assert!(t.has(P0) && t.has_from(P0, 0));

    trim(&mut t, P0, 2, 2);
    turn(&mut t);
    let first = 2 * SLAB_LEN;
    assert!(!t.has(P0), "not all of it is there");
    assert!(t.has_from(P0, first) && t.has_from(P0, LEN - 1));
    assert!(!t.has_from(P0, first - 1));
    assert_eq!(t.residency(P0), Residency::Resident);

    let v = t.get(P0).unwrap();
    assert_eq!((v.starts_at(), v.num_slabs(), v.len()), (first, 2, LEN));
    assert!(v.slice(0, 100).is_empty() && v.slice(first - 1, 100).is_empty());
    assert_eq!(
        &v.slice(first, 1 << 20)[..],
        &data[first as usize..][..SLAB_LEN as usize]
    );
    let mut rest = vec![0; (LEN - first) as usize];
    assert_eq!(v.copy_to(first, &mut rest), rest.len());
    assert_eq!(rest, &data[first as usize..]);
    assert_eq!(v.copy_to(0, &mut rest), 0, "its start is gone");
    drop(v);

    // Again, further on: the numbers count from the start of the piece.
    trim(&mut t, P0, 3, 1);
    turn(&mut t);
    let v = t.get(P0).unwrap();
    assert_eq!((v.starts_at(), v.num_slabs()), (3 * SLAB_LEN, 1));
    assert_eq!(&v.slice(LEN - 5, 9)[..], &data[LEN as usize - 5..]);
    drop(v);
    let st = pool.stats();
    assert_eq!((st.used, st.live, st.orphans), (1, 1, 0));
}

#[test]
fn nothing_is_trimmed_that_is_not_there_or_would_leave_nothing() {
    let pool = pool();
    let mut t = torrent(&pool);
    assert!(!t.trim(P0, 1), "absent");
    t.begin(P0, Gen(0)).unwrap();
    assert!(!t.trim(P0, 1), "still downloading");
    t.reset(P0);
    download(&mut t, P0);
    assert!(!t.trim(P0, 0));
    assert!(!t.trim(P0, 4), "the last slab stays until it is evicted");
    assert!(!t.trim(PieceIdx(9), 1), "no such piece");
    assert!(t.has(P0));
    trim(&mut t, P0, 2, 2);
    assert!(!t.trim(P0, 2), "already gone");
    assert!(!t.trim(P0, 1), "already gone");
}

/// A body may still be sending bytes of a freed slab: they stay as they are, and the
/// slab stays counted until the last of them is dropped.
#[test]
fn bytes_being_sent_outlive_the_trim() {
    let pool = pool();
    let mut t = torrent(&pool);
    download(&mut t, P0);
    let data = data();
    let (gone, kept) = {
        let v = t.get(P0).unwrap();
        (v.slice(10, 1000), v.slice(3 * SLAB_LEN, 1000))
    };
    trim(&mut t, P0, 2, 2);
    turn(&mut t);
    let st = pool.stats();
    assert_eq!((st.used, st.live, st.orphans), (3, 3, 1));
    assert_eq!(&gone[..], &data[10..1010]);
    drop(gone);
    let st = pool.stats();
    assert_eq!((st.used, st.live, st.orphans), (2, 2, 0));

    // What is left is counted the same way when the piece goes.
    assert!(t.evict(P0));
    t.budget().release(2);
    turn(&mut t);
    let st = pool.stats();
    assert_eq!((st.used, st.live, st.orphans), (1, 1, 1));
    assert_eq!(&kept[..], &data[3 * SLAB_LEN as usize..][..1000]);
    drop(kept);
    assert_eq!(pool.stats().used, 0);
}

/// The pool takes only what a trimmed piece still holds, and its release in the next
/// turn is absorbed for just as much.
#[test]
fn a_trimmed_piece_is_stolen_for_what_it_holds() {
    let pool = pool();
    let (mut a, mut b) = (torrent(&pool), torrent(&pool));
    download(&mut a, P0);
    download(&mut a, PieceIdx(1));
    download(&mut b, P0);
    trim(&mut a, P0, 3, 3);
    assert!(a.mark_evictable(P0, true, 5));
    a.end_turn();
    b.end_turn();
    assert_eq!(pool.stats().used, 1 + 4 + 4);
    assert_eq!(pool.evict_coldest(2), 1, "one slab is all there was");
    assert_eq!(pool.stats().used, 8);
    assert_eq!(a.begin_turn(), vec![(P0, Gen(0))]);
    a.budget().release(1);
    a.end_turn();
    b.begin_turn();
    assert_eq!(pool.stats().used, a.budget_held() + b.budget_held());
    assert_eq!(a.budget_held(), 4);
}
