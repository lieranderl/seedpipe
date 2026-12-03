#![cfg(not(loom))]
#![allow(clippy::unwrap_used)]
//! Review 2 (memory lens): an arena mapped by a thread that lost the race in
//! `SlabPool::alloc` is installed with `empty_since: None`, and no slab is ever
//! taken from it (pop_free prefers the fuller arena), so `sweep` never unmaps it.

use std::sync::{Arc, Barrier};

use seedpipe_store::{PoolConfig, SlabPool};
use seedpipe_types::{ManualClock, SLAB_LEN, ticks};

#[test]
fn racing_arena_maps_are_never_unmapped() {
    let mut leaked = 0;
    for _ in 0..500 {
        let clock = Arc::new(ManualClock::new(0));
        let pool = SlabPool::new(
            PoolConfig {
                cap_bytes: 1024 * SLAB_LEN as u64,
                hot_bytes: 0,
                ..PoolConfig::default()
            },
            clock.clone(),
        );
        let barrier = Arc::new(Barrier::new(2));
        let hs: Vec<_> = (0..2)
            .map(|_| {
                let pool = pool.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    pool.alloc().unwrap()
                })
            })
            .collect();
        let slabs: Vec<_> = hs.into_iter().map(|h| h.join().unwrap()).collect();
        drop(slabs);
        clock.advance(ticks::secs(3600));
        pool.sweep();
        clock.advance(ticks::secs(3600));
        pool.sweep();
        let s = pool.stats();
        assert_eq!(s.live, 0);
        if s.arenas != 0 {
            leaked += 1;
        }
    }
    assert_eq!(
        leaked, 0,
        "fully free arenas left mapped after sweeps in {leaked}/500 runs"
    );
}
