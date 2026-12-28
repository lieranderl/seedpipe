//! The payload cap is raised to 4 pieces only for torrents in use, and the memory
//! goes back to the configured cache while another film plays, with or without a
//! cache burst.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, BurstState, Engine, EngineConfig, FileReader, TorrentHandle};
use seedpipe_types::{FileIdx, SLAB_LEN};
use support::{Faults, Fixture, seeder};

const MIB: u64 = 1 << 20;
/// The cache of the tests that play no film beside the large-piece torrent.
const CACHE: u64 = MIB;
/// 4 pieces of the torrent of [`large`].
const RAISED: u64 = 4 * MIB;

async fn engine(cache: u64, burst: u64) -> Engine {
    engine_sleeping_after(cache, burst, Duration::from_millis(300)).await
}

async fn engine_sleeping_after(cache: u64, burst: u64, sleep_after: Duration) -> Engine {
    Engine::start(EngineConfig {
        cache_bytes: cache,
        // Nothing allowed above the cache, as on a host short of memory.
        cache_burst_bytes: burst,
        burst_allowance: 0,
        dht: false,
        listen: None,
        upnp: false,
        hash_threads: Some(1),
        sleep_after,
        ..EngineConfig::default()
    })
    .await
}

fn large() -> Fixture {
    Fixture::new(MIB as u32, &[6 * MIB], 1)
}

async fn add(eng: &Engine, fx: &Fixture) -> TorrentHandle {
    let opts = AddOptions {
        peers: vec![seeder(fx, Faults::default()).await],
        ..AddOptions::default()
    };
    eng.add(fx.meta(), opts).unwrap()
}

fn cap(eng: &Engine) -> u64 {
    eng.pool().cap_bytes()
}

fn used(eng: &Engine) -> u64 {
    eng.pool().stats().used * u64::from(SLAB_LEN)
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out: {what}"));
}

async fn read_all(mut r: FileReader) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(20), r.next())
        .await
        .expect("stream stalled")
    {
        out.extend_from_slice(&frame.expect("stream error"));
    }
    out
}

/// A film that fills the raised cap gives the memory back while it goes on
/// playing, once the large-piece torrent is idle (or `removed`).
async fn memory_goes_back_while_a_film_plays(burst: u64, removed: bool) {
    let eng = engine(16 * MIB, burst).await;
    let big = add(&eng, &Fixture::new(8 << 20, &[1000], 1)).await;
    let film = add(&eng, &Fixture::new(256 * 1024, &[64 * MIB], 2)).await;
    let paused = big.open(FileIdx(0), 0).unwrap();
    assert_eq!(cap(&eng), 32 * MIB);

    let mut player = film.open(FileIdx(0), 0).unwrap();
    let ended = Arc::new(AtomicBool::new(false));
    let playing = tokio::spawn({
        let ended = ended.clone();
        async move {
            while let Some(frame) = player.next().await {
                let len = frame.expect("stream error").len() as u64;
                // About 4 MiB/s, so it outlasts the test.
                tokio::time::sleep(Duration::from_micros(len * 1_000_000 / (4 * MIB))).await;
            }
            ended.store(true, Ordering::Release);
        }
    });
    until("the raised cap fills", || used(&eng) > 28 * MIB).await;
    drop(paused);
    if removed {
        eng.remove(&big.info_hash()).await.unwrap();
    }
    until("the memory goes back to the cache", || {
        cap(&eng) == 16 * MIB && used(&eng) <= 16 * MIB
    })
    .await;
    assert!(!ended.load(Ordering::Acquire), "the film still plays");
    assert_eq!(eng.burst_status().state, BurstState::Off);
    playing.abort();
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_goes_back_once_a_large_piece_torrent_is_idle() {
    memory_goes_back_while_a_film_plays(0, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_goes_back_once_a_large_piece_torrent_is_removed() {
    memory_goes_back_while_a_film_plays(0, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_goes_back_with_a_burst_configured() {
    memory_goes_back_while_a_film_plays(24 * MIB, false).await;
}

/// A player that asks for one range after another does not make the cap go down
/// and up between them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_room_stays_between_a_players_requests() {
    for burst in [0, 2 * MIB] {
        let eng = engine_sleeping_after(CACHE, burst, Duration::from_secs(60)).await;
        let t = add(&eng, &large()).await;
        drop(t.open_range(FileIdx(0), 0, 1000).unwrap());
        // Every way to lower the cap has had its turn.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(cap(&eng), RAISED);
        eng.shutdown().await;
    }
}

/// The room is there before a stream or a prebuffer of an idle torrent reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_piece_torrent_gets_its_room_each_time_it_is_opened() {
    for burst in [0, 2 * MIB] {
        let eng = engine(CACHE, burst).await;
        let fx = large();
        let t = add(&eng, &fx).await;
        assert_eq!(cap(&eng), CACHE, "added, never played");
        until("it sleeps", || t.status().asleep).await;

        let stream = t.open(FileIdx(0), 0).unwrap();
        assert_eq!(cap(&eng), RAISED);
        assert!(read_all(stream).await == *fx.data);
        until("the cap falls", || cap(&eng) == CACHE).await;
        assert!(t.status().asleep, "lowered under a torrent in use");

        let stream = t.open(FileIdx(0), 0).unwrap();
        assert_eq!(cap(&eng), RAISED, "opened again");
        assert!(read_all(stream).await == *fx.data);
        until("the cap falls again", || cap(&eng) == CACHE).await;

        t.prebuffer(FileIdx(0), 0, 10.0).unwrap();
        assert_eq!(cap(&eng), RAISED, "a prebuffer needs it too");
        // Longer than it takes a torrent to sleep and a tick to follow.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(cap(&eng), RAISED, "a live prebuffer keeps it");
        t.cancel_prebuffer(FileIdx(0));
        until("the cap falls after it", || cap(&eng) == CACHE).await;
        eng.shutdown().await;
    }
}

/// A torrent that failed serves nothing, so it holds no memory for others to fill.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_torrent_does_not_keep_the_cap_raised() {
    let eng = engine(CACHE, 0).await;
    let t = add(&eng, &large()).await;
    let _open = t.open(FileIdx(0), 0).unwrap();
    assert_eq!(cap(&eng), RAISED);
    until("it fails", || {
        t.inject_actor_panic();
        t.failure().is_some()
    })
    .await;
    until("the cap falls", || cap(&eng) == CACHE).await;
    eng.shutdown().await;
}
