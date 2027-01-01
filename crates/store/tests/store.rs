#![cfg(not(loom))]
#![allow(clippy::unwrap_used)]

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[cfg(not(miri))]
use librqbit_sha1_wrapper::{ISha1, Sha1};
use proptest::prelude::*;
use seedpipe_store::{
    BlockState, ClaimError, HashError, PartialPiece, PoolConfig, PublishError, Residency,
    SealError, SlabPool, TorrentStore,
};
use seedpipe_types::{
    Admit, BLOCK_LEN, Full, Gen, Geometry, ManualClock, PeerSlot, PieceIdx, SLAB_LEN, SlabBudget,
    ticks,
};

const P0: PieceIdx = PieceIdx(0);
const PEER: PeerSlot = PeerSlot(1);

fn pool_with(cap: u64, hot: u64) -> (SlabPool, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(0));
    let cfg = PoolConfig {
        cap_bytes: cap,
        hot_bytes: hot,
        ..PoolConfig::default()
    };
    (SlabPool::new(cfg, clock.clone()), clock)
}

fn pool() -> SlabPool {
    pool_with(64 << 20, 8 << 20).0
}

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

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u32).wrapping_mul(2654435761).to_le_bytes()[0] ^ seed)
        .collect()
}

fn fill(piece: &Arc<PartialPiece>, data: &[u8], order: &[u16]) {
    for &b in order {
        let mut claim = piece.claim(b, piece.generation()).unwrap();
        let start = b as usize * BLOCK_LEN as usize;
        let len = claim.buf().len();
        claim.buf().copy_from_slice(&data[start..start + len]);
        assert!(claim.commit(PEER));
    }
}

type Evictions = Arc<Mutex<Vec<(PieceIdx, Gen)>>>;

fn store(pool: &SlabPool, piece_len: u32, total: u64) -> (TorrentStore, Evictions) {
    let geom = Geometry::new(piece_len, &[total]).unwrap();
    let evicted = Arc::new(Mutex::new(Vec::new()));
    let sink = evicted.clone();
    let store = TorrentStore::new(
        pool,
        &geom,
        Box::new(move |p, g| sink.lock().unwrap().push((p, g))),
    );
    let mut store = store;
    store.begin_turn();
    (store, evicted)
}

/// End the current actor turn (flushing releases) and start the next; returns what
/// the pool stole in between.
fn turn(s: &mut TorrentStore) -> Vec<(PieceIdx, Gen)> {
    s.end_turn();
    s.begin_turn()
}

/// Reserve, fill, hash and publish piece `p` of `store`, as the actor would.
fn download(store: &mut TorrentStore, p: PieceIdx, data: &[u8]) {
    let piece = store.begin(p, Gen(0)).unwrap();
    store
        .budget()
        .try_reserve(piece.num_slabs(), Admit::Normal)
        .unwrap();
    let order: Vec<u16> = (0..piece.num_blocks()).collect();
    fill(&piece, data, &order);
    assert!(piece.finish_hash(&sha1(data)).unwrap());
    store.publish(p, Gen(0)).unwrap();
}

#[test]
fn claim_commit_filled() {
    let piece = PartialPiece::new(P0, Gen(3), 3 * BLOCK_LEN, pool());
    assert_eq!(piece.block_state(1), Some(BlockState::Empty));
    let mut claim = piece.claim(1, Gen(3)).unwrap();
    assert_eq!(piece.block_state(1), Some(BlockState::Writing));
    claim.buf().fill(7);
    assert!(claim.commit(PEER));
    assert_eq!(piece.block_state(1), Some(BlockState::Filled));
    assert_eq!(piece.contributors(), (vec![PEER], false));
    assert!(matches!(
        piece.claim(9, Gen(3)),
        Err(ClaimError::OutOfRange)
    ));
}

#[test]
fn claim_drop_resets_empty() {
    let piece = PartialPiece::new(P0, Gen(0), 2 * BLOCK_LEN, pool());
    let claim = piece.claim(0, Gen(0)).unwrap();
    drop(claim);
    assert_eq!(piece.block_state(0), Some(BlockState::Empty));
    assert!(piece.claim(0, Gen(0)).is_ok());
}

#[test]
fn duplicate_claim_denied() {
    let piece = PartialPiece::new(P0, Gen(0), 2 * BLOCK_LEN, pool());
    let claim = piece.claim(0, Gen(0)).unwrap();
    assert!(matches!(piece.claim(0, Gen(0)), Err(ClaimError::Duplicate)));
    assert!(claim.commit(PEER));
    assert!(matches!(piece.claim(0, Gen(0)), Err(ClaimError::Duplicate)));
}

#[test]
fn stale_commit_after_reset_fails() {
    let pool = pool();
    let (store, _) = store(&pool, 4 * BLOCK_LEN, 4 * BLOCK_LEN as u64);
    let old = store.begin(P0, Gen(0)).unwrap();
    let mut late = old.claim(2, Gen(0)).unwrap();
    store.reset(P0);
    let fresh = store.begin(P0, Gen(1)).unwrap();
    late.buf().fill(0xAA);
    assert!(
        !late.commit(PEER),
        "commit into a retired instance must fail"
    );
    assert!(matches!(old.claim(1, Gen(0)), Err(ClaimError::Stale)));
    assert!(matches!(fresh.claim(1, Gen(0)), Err(ClaimError::Stale)));
    assert_eq!(fresh.block_state(2), Some(BlockState::Empty));
}

/// One block of a slab does not stand for its neighbours, which are still to come.
#[test]
fn missing_bytes_counts_blocks() {
    let len = 5 * BLOCK_LEN + 1234;
    let data = pattern(len as usize, 10);
    let piece = PartialPiece::new(P0, Gen(0), len, pool());
    assert_eq!(piece.missing_bytes(), len);
    fill(&piece, &data, &[2]);
    assert_eq!(piece.missing_bytes(), len - BLOCK_LEN);
    fill(&piece, &data, &[5]);
    assert_eq!(piece.missing_bytes(), 4 * BLOCK_LEN);
    fill(&piece, &data, &[0, 1, 3, 4]);
    assert_eq!(piece.missing_bytes(), 0);
}

#[test]
fn incremental_hash_equals_oneshot() {
    let len = 37 * BLOCK_LEN + 1234;
    let data = pattern(len as usize, 9);
    let expected = sha1(&data);
    // Out of order, but the prefix still advances: swap neighbours, and move one
    // early block late.
    let mut shuffled: Vec<u16> = (0..38).collect();
    for pair in shuffled.chunks_mut(2) {
        pair.reverse();
    }
    let early = shuffled.remove(3);
    shuffled.insert(30, early);
    for order in [(0..38).collect::<Vec<u16>>(), shuffled] {
        let piece = PartialPiece::new(P0, Gen(0), len, pool());
        let mut cursor = 0;
        for &b in &order {
            fill(&piece, &data, &[b]);
            let prefix = piece.filled_prefix();
            if prefix >= cursor + 256 * 1024 && prefix < len {
                cursor = piece.hash_to(prefix).unwrap();
            }
        }
        assert!(cursor > 0, "some prefix hashing happened");
        assert!(piece.finish_hash(&expected).unwrap());
        assert_eq!(piece.verdict(), Some(true));
        assert_eq!(piece.hash_to(len), Err(HashError::Finished));
    }
}

#[test]
fn hash_refuses_unfilled_and_misaligned() {
    let piece = PartialPiece::new(P0, Gen(0), 4 * BLOCK_LEN, pool());
    fill(&piece, &pattern(4 * BLOCK_LEN as usize, 1), &[0, 2]);
    assert_eq!(piece.hash_to(2 * BLOCK_LEN), Err(HashError::NotFilled));
    assert_eq!(piece.hash_to(100), Err(HashError::BadRange));
    assert_eq!(piece.hash_to(BLOCK_LEN), Ok(BLOCK_LEN));
    assert_eq!(piece.finish_hash(&[0; 20]), Err(HashError::NotFilled));
}

#[test]
fn failed_hash_cannot_publish() {
    let pool = pool();
    let (store, _) = store(&pool, 2 * BLOCK_LEN, 2 * BLOCK_LEN as u64);
    let piece = store.begin(P0, Gen(0)).unwrap();
    fill(&piece, &pattern(2 * BLOCK_LEN as usize, 4), &[0, 1]);
    assert_eq!(
        store.publish(P0, Gen(0)).err(),
        Some(PublishError::Seal(SealError::NotVerified))
    );
    assert!(!piece.finish_hash(&[0; 20]).unwrap());
    assert_eq!(
        store.publish(P0, Gen(0)).err(),
        Some(PublishError::Seal(SealError::NotVerified))
    );
    assert_eq!(
        store.publish(P0, Gen(1)).err(),
        Some(PublishError::NoPartial)
    );
    assert!(store.get(P0).is_none());
}

#[test]
fn verified_slices_are_exact_and_zero_copy() {
    let pool = pool();
    let len = 5 * SLAB_LEN / 2 + 77;
    let data = pattern(len as usize, 3);
    let (mut store, _) = store(&pool, len, len as u64);
    download(&mut store, P0, &data);
    let v = store.get(P0).unwrap();
    let a = v.slice(10, 1 << 20);
    assert_eq!(
        a.len(),
        (SLAB_LEN - 10) as usize,
        "slices stop at slab boundaries"
    );
    assert_eq!(&a[..], &data[10..SLAB_LEN as usize]);
    let mut all = vec![0; len as usize];
    assert_eq!(v.copy_to(0, &mut all), len as usize);
    assert_eq!(all, data);
    assert!(v.slice(len, 10).is_empty());
    assert_eq!(&v.slice(len - 5, 100)[..], &data[len as usize - 5..]);
}

#[test]
fn hashing_not_evictable() {
    let pool = pool();
    let data = pattern(4 * BLOCK_LEN as usize, 5);
    let (mut store, _) = store(&pool, 4 * BLOCK_LEN, 2 * 4 * BLOCK_LEN as u64);
    download(&mut store, PieceIdx(1), &data);
    assert!(store.mark_evictable(PieceIdx(1), true, 1));
    // Piece 0 is mid-hash: only verified pieces can be on the LRU.
    let hashing = store.begin(P0, Gen(0)).unwrap();
    store.budget().try_reserve(1, Admit::Normal).unwrap();
    fill(&hashing, &data, &[0, 1]);
    hashing.hash_to(2 * BLOCK_LEN).unwrap();
    assert!(
        !store.mark_evictable(P0, true, 0),
        "a partial piece cannot be evictable"
    );
    store.end_turn();
    assert_eq!(pool.evict_coldest(100), 1);
    assert_eq!(store.begin_turn(), vec![(PieceIdx(1), Gen(0))]);
    assert_eq!(store.residency(PieceIdx(1)), Residency::Absent);
    assert!(store.partial(P0).is_some());
    assert_eq!(hashing.hash_to(3 * BLOCK_LEN), Err(HashError::NotFilled));
}

#[test]
fn hot_list_then_decommit_after_5s() {
    let (pool, clock) = pool_with(64 << 20, 64 << 20);
    let slabs: Vec<_> = (0..10).map(|_| pool.alloc().unwrap()).collect();
    assert_eq!(pool.stats().live, 10);
    drop(slabs);
    assert_eq!(pool.stats().hot, 10);
    clock.advance(ticks::secs(4));
    pool.sweep();
    assert_eq!(pool.stats().hot, 10, "free for 4 s: still committed");
    clock.advance(ticks::secs(2));
    pool.sweep();
    let s = pool.stats();
    assert_eq!(s.hot, 0);
    assert_eq!(s.decommit_calls, 1, "one contiguous run, one madvise");
    // Reuse after decommit works and the memory is writable.
    let mut piece_mem = pool.alloc().unwrap();
    let _ = &mut piece_mem;
    // Fully free arena is unmapped after 10 s.
    drop(piece_mem);
    clock.advance(ticks::secs(11));
    pool.sweep();
    let s = pool.stats();
    assert_eq!((s.arenas, s.arenas_unmapped, s.hot, s.cold), (0, 1, 0, 0));
}

/// A slab reused after a sweep decommitted it takes writes and reads them back. On
/// Windows that needs the recommit in `alloc`; without it the first write faults.
#[test]
fn reused_decommitted_slabs_hold_new_pieces() {
    let (pool, clock) = pool_with(64 << 20, 64 << 20);
    let piece_len = 16 * BLOCK_LEN;
    let total = 4 * piece_len as u64;
    let pieces = |seed: u8| -> Vec<Vec<u8>> {
        (0..4)
            .map(|p| pattern(piece_len as usize, seed + p))
            .collect()
    };
    let (mut first, _) = store(&pool, piece_len, total);
    for (p, data) in pieces(1).iter().enumerate() {
        download(&mut first, PieceIdx(p as u32), data);
    }
    first.end_turn();
    drop(first);
    assert_eq!(pool.stats().live, 0);
    clock.advance(ticks::secs(6));
    pool.sweep();
    let s = pool.stats();
    assert_eq!(
        (s.hot, s.cold),
        (0, 64),
        "all 16 used slabs were decommitted"
    );
    assert!(s.decommit_calls >= 1);
    let (mut second, _) = store(&pool, piece_len, total);
    let data = pieces(9);
    for (p, d) in data.iter().enumerate() {
        download(&mut second, PieceIdx(p as u32), d);
    }
    assert_eq!(pool.stats().live, 16);
    for (p, d) in data.iter().enumerate() {
        let mut out = vec![0; d.len()];
        let v = second.get(PieceIdx(p as u32)).unwrap();
        assert_eq!(v.copy_to(0, &mut out), d.len());
        assert!(out == *d, "piece {p} reads back what was written");
    }
}

#[test]
fn without_decommit_freed_slabs_stay_hot_and_uncounted() {
    let clock = Arc::new(ManualClock::new(0));
    let cfg = PoolConfig {
        hot_bytes: 4 * SLAB_LEN as u64,
        decommit: false,
        ..PoolConfig::default()
    };
    let pool = SlabPool::new(cfg, clock.clone());
    drop((0..10).map(|_| pool.alloc().unwrap()).collect::<Vec<_>>());
    clock.advance(ticks::secs(6));
    pool.sweep();
    let s = pool.stats();
    assert_eq!(
        (s.hot, s.cold, s.decommit_calls),
        (10, 54, 0),
        "past the quota and the delay, freed slabs are still committed: {s:?}"
    );
    assert_eq!(pool.alloc().map(|_| ()), Some(()), "a hot slab is reused");
    // Whole idle arenas still go back to the OS.
    clock.advance(ticks::secs(11));
    pool.sweep();
    let s = pool.stats();
    assert_eq!((s.arenas, s.arenas_unmapped, s.hot, s.cold), (0, 1, 0, 0));
}

#[test]
fn hot_quota_bounds_committed_free_slabs() {
    let (pool, _) = pool_with(64 << 20, 4 * SLAB_LEN as u64);
    drop((0..10).map(|_| pool.alloc().unwrap()).collect::<Vec<_>>());
    pool.sweep();
    assert_eq!(pool.stats().hot, 4);
}

#[test]
fn pinned_bytes_counted() {
    let pool = pool();
    let data = pattern(SLAB_LEN as usize * 2, 6);
    let (mut store, _) = store(&pool, 2 * SLAB_LEN, 2 * SLAB_LEN as u64);
    download(&mut store, P0, &data);
    turn(&mut store);
    assert_eq!(pool.stats().used, 2);
    let body = store.get(P0).unwrap().slice(0, 100);
    // The scheduler evicts the piece and releases its reservation.
    assert!(store.evict(P0));
    store.budget().release(2);
    turn(&mut store);
    let s = pool.stats();
    assert_eq!(
        (s.used, s.orphans, s.live),
        (1, 1, 1),
        "the pinned slab stays counted"
    );
    drop(body);
    let s = pool.stats();
    assert_eq!((s.used, s.orphans, s.live), (0, 0, 0));
}

#[test]
fn late_writer_after_reset_stays_counted() {
    let pool = pool();
    let (mut store, _) = store(&pool, 4 * BLOCK_LEN, 4 * BLOCK_LEN as u64);
    let old = store.begin(P0, Gen(0)).unwrap();
    store.budget().try_reserve(1, Admit::Normal).unwrap();
    let mut late = old.claim(0, Gen(0)).unwrap();
    drop(old);
    store.reset(P0);
    store.budget().release(1);
    turn(&mut store);
    assert_eq!(pool.stats().used, 1, "the late writer's slab is an orphan");
    late.buf().fill(1);
    assert!(!late.commit(PEER));
    assert_eq!(pool.stats().used, 0);
}

#[test]
fn cross_torrent_evict_coldest() {
    let pool = pool();
    let len = 2 * SLAB_LEN;
    let (mut a, evicted_a) = store(&pool, len, 4 * len as u64);
    let (mut b, evicted_b) = store(&pool, len, 4 * len as u64);
    for p in 0..2 {
        download(&mut a, PieceIdx(p), &pattern(len as usize, p as u8));
        download(&mut b, PieceIdx(p), &pattern(len as usize, 10 + p as u8));
    }
    assert!(a.mark_evictable(PieceIdx(0), true, 30));
    assert!(b.mark_evictable(PieceIdx(1), true, 10));
    assert!(b.mark_evictable(PieceIdx(0), true, 20));
    assert!(a.mark_evictable(PieceIdx(1), true, 40));
    assert!(a.mark_evictable(PieceIdx(1), false, 41), "protected again");
    a.end_turn();
    b.end_turn();
    assert_eq!(pool.stats().used, 8);
    assert_eq!(pool.evict_coldest(3), 4, "two pieces of 2 slabs");
    let order = vec![(PieceIdx(1), Gen(0)), (PieceIdx(0), Gen(0))];
    assert_eq!(*evicted_b.lock().unwrap(), order);
    assert!(evicted_a.lock().unwrap().is_empty());
    assert_eq!(pool.stats().used, 4, "the stolen slabs are free for others");
    // B's next turn reports them and its scheduler's release is absorbed.
    assert_eq!(b.begin_turn(), order);
    b.budget().release(4);
    b.end_turn();
    assert_eq!(pool.stats().used, 4);
    assert_eq!(
        pool.evict_coldest(10),
        2,
        "only a's piece 0 is still evictable"
    );
    assert!(a.get(PieceIdx(1)).is_some());
    assert_eq!(a.begin_turn(), vec![(PieceIdx(0), Gen(0))]);
    a.budget().release(2);
    drop((a, b));
    assert_eq!(pool.stats().used, 0);
}

#[test]
fn stolen_piece_is_gone_next_turn() {
    let pool = pool();
    let (mut a, _) = store(&pool, SLAB_LEN, SLAB_LEN as u64);
    download(&mut a, P0, &pattern(SLAB_LEN as usize, 1));
    assert!(a.mark_evictable(P0, true, 5));
    assert!(
        a.mark_evictable(P0, true, 6),
        "already evictable: no second LRU entry"
    );
    a.end_turn();
    assert_eq!(pool.evict_coldest(1), 1);
    assert_eq!(pool.evict_coldest(1), 0, "one LRU entry only");
    assert_eq!(a.begin_turn(), vec![(P0, Gen(0))]);
    assert!(!a.mark_evictable(P0, false, 7), "the pool evicted it");
    assert!(!a.evict(P0));
}

#[test]
fn budget_cap_emergency_and_recycling() {
    let (pool, _) = pool_with(8 * SLAB_LEN as u64, 0);
    let geom = Geometry::new(4 * SLAB_LEN, &[8 * SLAB_LEN as u64]).unwrap();
    let mut s = TorrentStore::new(&pool, &geom, Box::new(|_, _| {}));
    s.begin_turn();
    let b = s.budget();
    assert_eq!(b.try_reserve(8, Admit::Normal), Ok(()));
    assert_eq!(b.headroom(), 0);
    assert_eq!(b.try_reserve(1, Admit::Normal), Err(Full));
    assert_eq!(
        b.try_reserve(4, Admit::Critical),
        Ok(()),
        "one piece of emergency"
    );
    assert_eq!(b.try_reserve(1, Admit::Critical), Err(Full));
    b.release(3);
    assert_eq!(
        b.headroom(),
        3,
        "deferred releases count as this torrent's headroom"
    );
    assert_eq!(
        b.try_reserve(3, Admit::Normal),
        Ok(()),
        "recycled without the pool"
    );
    b.release(12);
    s.end_turn();
    assert_eq!(pool.stats().used, 0);
    let (other_pool, _) = pool_with(SLAB_LEN as u64, 0);
    let (mut other, _) = store(&other_pool, SLAB_LEN, SLAB_LEN as u64);
    assert_eq!(other.budget().try_reserve(1, Admit::Normal), Ok(()));
    drop(other);
    assert_eq!(
        other_pool.stats().used,
        0,
        "a dropped budget returns what it held"
    );
}

#[test]
fn waiters_woken_on_publish() {
    struct Flag(AtomicBool);
    impl std::task::Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let pool = pool();
    let (mut s, _) = store(&pool, SLAB_LEN, 2 * SLAB_LEN as u64);
    let flag = Arc::new(Flag(AtomicBool::new(false)));
    let waker = std::task::Waker::from(flag.clone());
    s.waiters().register(PieceIdx(1), &waker);
    s.waiters().register(PieceIdx(1), &waker);
    assert_eq!(s.waiters().len(), 1, "same task registers once");
    download(&mut s, P0, &pattern(SLAB_LEN as usize, 0));
    assert!(!flag.0.load(Ordering::SeqCst));
    download(&mut s, PieceIdx(1), &pattern(SLAB_LEN as usize, 1));
    assert!(flag.0.load(Ordering::SeqCst));
    assert!(s.waiters().is_empty());
}

#[test]
fn concurrent_writers_fill_exactly() {
    let pool = pool();
    let len = 64 * BLOCK_LEN;
    let data = Arc::new(pattern(len as usize, 42));
    let piece = PartialPiece::new(P0, Gen(0), len, pool.clone());
    std::thread::scope(|scope| {
        for t in 0..4u32 {
            let piece = piece.clone();
            let data = data.clone();
            scope.spawn(move || {
                for b in 0..64u16 {
                    if let Ok(mut claim) = piece.claim(b, Gen(0)) {
                        let start = b as usize * BLOCK_LEN as usize;
                        let n = claim.buf().len();
                        claim.buf().copy_from_slice(&data[start..start + n]);
                        claim.commit(PeerSlot(t));
                    }
                }
            });
        }
    });
    assert!(piece.finish_hash(&sha1(&data)).unwrap());
    assert_eq!(piece.allocated_slabs(), 16);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Random reserve / alloc / reset / evict / trim / pin sequences never undercount: the
    /// pool's `used` is always at least the live slabs, and drains to zero.
    #[test]
    fn accounting_never_undercounts(ops in proptest::collection::vec((0u8..7, 0u32..4, any::<bool>()), 1..80)) {
        let pool = pool();
        let len = 2 * SLAB_LEN;
        let (mut s, _) = store(&pool, len, 4 * len as u64);
        let mut gens = [Gen(0); 4];
        let mut reserved = [0u32; 4];
        let mut pins = Vec::new();
        for (op, p, flag) in ops {
            let pi = PieceIdx(p);
            let gi = p as usize;
            match op {
                0 => {
                    if reserved[gi] == 0 && s.get(pi).is_none() {
                        let piece = s.begin(pi, gens[gi]).unwrap();
                        if s.budget().try_reserve(piece.num_slabs(), Admit::Normal).is_ok() {
                            reserved[gi] = piece.num_slabs();
                            let data = pattern(len as usize, p as u8);
                            fill(&piece, &data, &(0..piece.num_blocks()).collect::<Vec<_>>());
                            prop_assert!(piece.finish_hash(&sha1(&data)).unwrap());
                            if flag {
                                s.publish(pi, gens[gi]).unwrap();
                            }
                        }
                    }
                }
                1 => {
                    s.reset(pi);
                    gens[gi] = gens[gi].next();
                    let r = std::mem::take(&mut reserved[gi]);
                    s.budget().release(r);
                }
                2 => {
                    if let Some(v) = s.get(pi) {
                        pins.push(v.slice(0, 10));
                    }
                }
                3 => { pins.pop(); }
                4 => { s.mark_evictable(pi, flag, p as u64); }
                5 => {
                    if s.trim(pi, 1) {
                        reserved[gi] -= 1;
                        s.budget().release(1);
                    }
                }
                _ => {
                    // The pool steals between turns; the next turn reports it and the
                    // scheduler releases it as `Evicted`.
                    s.end_turn();
                    pool.evict_coldest(2);
                    for (q, _) in s.begin_turn() {
                        let q = q.usize();
                        gens[q] = gens[q].next();
                        let r = std::mem::take(&mut reserved[q]);
                        s.budget().release(r);
                    }
                }
            }
            prop_assert!(turn(&mut s).is_empty());
            let st = pool.stats();
            prop_assert!(st.used >= st.live, "used {} < live {}", st.used, st.live);
            let charged: u32 = reserved.iter().sum();
            prop_assert_eq!(st.used, charged as u64 + st.orphans);
        }
        drop(pins);
        drop(s);
        let st = pool.stats();
        prop_assert_eq!((st.used, st.live, st.orphans), (0, 0, 0));
    }
}

/// Exercise every unsafe path (arena memory, slab cells, claims, slices) under Miri:
/// `cargo +nightly miri test -p seedpipe-store miri_store_unsafe`.
#[test]
fn miri_store_unsafe() {
    let (pool, clock) = pool_with(16 * SLAB_LEN as u64, SLAB_LEN as u64);
    let len = SLAB_LEN + 3 * BLOCK_LEN + 5;
    let data = pattern(len as usize, 77);
    let (mut s, _) = store(&pool, len, 2 * len as u64);
    let piece = s.begin(P0, Gen(0)).unwrap();
    s.budget().try_reserve(2, Admit::Normal).unwrap();
    let late = piece.claim(4, Gen(0)).unwrap();
    std::thread::scope(|scope| {
        for half in [0u16, 1] {
            let piece = piece.clone();
            let data = &data;
            scope.spawn(move || {
                for b in (half..piece.num_blocks()).step_by(2).filter(|&b| b != 4) {
                    let mut c = piece.claim(b, Gen(0)).unwrap();
                    let start = b as usize * BLOCK_LEN as usize;
                    let n = c.buf().len();
                    c.buf().copy_from_slice(&data[start..start + n]);
                    c.commit(PeerSlot(half as u32));
                }
            });
        }
    });
    drop(late);
    fill(&piece, &data, &[4]);
    assert!(piece.finish_hash(&sha1(&data)).unwrap());
    let v = s.publish(P0, Gen(0)).unwrap();
    let frames: Vec<_> = [0, SLAB_LEN - 1, SLAB_LEN, len - 1]
        .iter()
        .map(|&o| v.slice(o, 1 << 20))
        .collect();
    std::thread::scope(|scope| {
        let frames = &frames;
        scope.spawn(move || frames.iter().map(|f| f.len()).sum::<usize>());
    });
    drop(v);
    s.reset(P0);
    s.budget().release(2);
    turn(&mut s);
    assert_eq!(frames[3][..], data[len as usize - 1..]);
    drop(frames);
    drop(piece);
    clock.advance(ticks::secs(20));
    pool.sweep();
    pool.sweep();
    assert_eq!(pool.stats().arenas, 0);
}
