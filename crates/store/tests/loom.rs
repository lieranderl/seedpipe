//! Model checks of the store's concurrency protocols.
#![allow(clippy::unwrap_used)]
//! `RUSTFLAGS="--cfg loom" cargo test -p seedpipe-store --test loom --release`
#![cfg(loom)]

use std::sync::Arc as StdArc;

use librqbit_sha1_wrapper::{ISha1, Sha1};
use loom::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
use seedpipe_store::{PartialPiece, PoolConfig, SlabPool, TorrentStore, VerifiedPiece};
use seedpipe_types::{
    Admit, BLOCK_LEN, Gen, Geometry, ManualClock, PeerSlot, PieceIdx, SlabBudget,
};

const P0: PieceIdx = PieceIdx(0);

fn model(f: impl Fn() + Sync + Send + 'static) {
    let mut b = loom::model::Builder::new();
    b.preemption_bound = Some(3);
    b.check(f);
}

fn pool() -> SlabPool {
    SlabPool::new(PoolConfig::default(), StdArc::new(ManualClock::new(0)))
}

fn store(pool: &SlabPool, blocks: u32) -> TorrentStore {
    let geom = Geometry::new(blocks * BLOCK_LEN, &[(blocks * BLOCK_LEN) as u64]).unwrap();
    let mut s = TorrentStore::new(pool, &geom, Box::new(|_, _| {}));
    s.begin_turn();
    s
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(data);
    h.finish()
}

/// Publish piece 0 (2 blocks of 1s) through `s`, holding one reservation.
fn download(s: &mut TorrentStore) {
    let piece = s.begin(P0, Gen(0)).unwrap();
    s.budget().try_reserve(1, Admit::Normal).unwrap();
    for b in 0..2 {
        let mut c = PartialPiece::claim(&piece, b, Gen(0)).unwrap();
        c.buf().fill(1);
        c.commit(PeerSlot(0));
    }
    assert!(
        piece
            .finish_hash(&sha1(&vec![1; 2 * BLOCK_LEN as usize]))
            .unwrap()
    );
    s.publish(P0, Gen(0)).unwrap();
}

#[test]
fn loom_claim_two_writers_and_reset() {
    model(|| {
        let pool = pool();
        let mut s = store(&pool, 2);
        let piece = s.begin(P0, Gen(0)).unwrap();
        s.budget().try_reserve(1, Admit::Normal).unwrap();
        let writers: Vec<_> = (0..2u16)
            .map(|b| {
                let piece = piece.clone();
                thread::spawn(move || {
                    if let Ok(mut c) = PartialPiece::claim(&piece, b, Gen(0)) {
                        c.buf()[0] = b as u8;
                        c.commit(PeerSlot(b as u32));
                    }
                })
            })
            .collect();
        drop(piece);
        s.reset(P0);
        s.budget().release(1);
        s.end_turn();
        s.begin_turn();
        for w in writers {
            w.join().unwrap();
        }
        let st = pool.stats();
        assert!(st.live <= 1, "both writers share one slab");
        assert_eq!((st.used, st.live, st.orphans), (0, 0, 0));
    });
}

#[test]
fn loom_publish_evict_vs_reader() {
    model(|| {
        let pool = pool();
        let mut s = store(&pool, 2);
        let shared = s.shared().clone();
        let reader = thread::spawn(move || {
            if let Some(v) = shared.get(P0) {
                let frame = VerifiedPiece::slice(&v, BLOCK_LEN - 1, 2);
                drop(v);
                assert_eq!(&frame[..], &[1, 1]);
            }
        });
        download(&mut s);
        assert!(s.evict(P0));
        s.budget().release(1);
        s.end_turn();
        s.begin_turn();
        reader.join().unwrap();
        let st = pool.stats();
        assert_eq!((st.used, st.live), (0, 0));
    });
}

#[test]
fn loom_waiter_register_recheck_no_lost_wakeup() {
    struct Flag(AtomicBool);
    impl std::task::Wake for Flag {
        fn wake(self: StdArc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    model(|| {
        let pool = pool();
        let mut s = store(&pool, 2);
        let shared = s.shared().clone();
        let flag = StdArc::new(Flag(AtomicBool::new(false)));
        let waker = std::task::Waker::from(flag.clone());
        let body = thread::spawn(move || {
            shared.waiters().register(P0, &waker);
            shared.has(P0)
        });
        download(&mut s);
        let hit = body.join().unwrap();
        assert!(hit || flag.0.load(Ordering::SeqCst), "lost wakeup");
    });
}

#[test]
fn loom_slab_return_on_last_drop() {
    model(|| {
        let pool = pool();
        let mut s = store(&pool, 2);
        download(&mut s);
        let v = s.get(P0).unwrap();
        let a = VerifiedPiece::slice(&v, 0, 10);
        let b = VerifiedPiece::slice(&v, BLOCK_LEN, 10);
        drop(v);
        let t = thread::spawn(move || drop(a));
        let u = thread::spawn(move || drop(b));
        assert!(s.evict(P0));
        s.budget().release(1);
        s.end_turn();
        s.begin_turn();
        t.join().unwrap();
        u.join().unwrap();
        let st = pool.stats();
        assert_eq!((st.used, st.live, st.orphans), (0, 0, 0));
    });
}

#[test]
fn loom_pool_evict_vs_actor_evict() {
    model(|| {
        let pool = pool();
        let mut s = store(&pool, 2);
        download(&mut s);
        assert!(s.mark_evictable(P0, true, 1));
        s.end_turn();
        let other = pool.clone();
        let evictor = thread::spawn(move || other.evict_coldest(1));
        // The actor's next turn: either it learns the pool took the piece, or its
        // scheduler evicts the piece itself. Either way it releases one slab.
        let stolen = s.begin_turn();
        let mine = stolen.is_empty() && s.evict(P0);
        s.budget().release(1);
        s.end_turn();
        let theirs = evictor.join().unwrap();
        assert!(mine ^ (theirs == 1), "exactly one side evicts");
        assert_eq!(
            stolen.is_empty(),
            theirs == 0,
            "a steal is reported next turn"
        );
        let st = pool.stats();
        assert_eq!((st.used, st.live), (0, 0));
    });
}
