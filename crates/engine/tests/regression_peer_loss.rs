//! Good peers are kept: a swarm that shrinks costs no other torrent its peers, and
//! our own download limit costs none either.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{sync::atomic::Ordering, time::Duration};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Engine, EngineConfig, TorrentHandle};
use seedpipe_types::{FileIdx, ticks};
use support::{Faults, Fixture, seeder};

fn open(t: &TorrentHandle) -> usize {
    t.counters().peers_open.load(Ordering::Relaxed)
}

/// Connections made to the torrent's peers so far.
fn dialed(t: &TorrentHandle) -> u64 {
    let ok = t.counters().dial_results().find(|(name, _)| *name == "ok");
    ok.unwrap().1
}

fn config() -> EngineConfig {
    EngineConfig {
        cache_bytes: 64 << 20,
        hash_threads: Some(1),
        dht: false,
        listen: None,
        lsd: false,
        upnp: false,
        natpmp: false,
        public_trackers: false,
        ..EngineConfig::default()
    }
}

fn add(eng: &Engine, fx: &Fixture, peers: Vec<std::net::SocketAddr>) -> TorrentHandle {
    let opts = AddOptions {
        peers,
        ..AddOptions::default()
    };
    eng.add(fx.meta(), opts).unwrap()
}

/// Two films play, and all five peers of one leave at once while the other still
/// loads: the network is fine, so the other keeps its connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shrinking_swarm_leaves_the_other_torrent_alone() {
    // On a runtime of their own, which takes them all away.
    let leaving = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let mut peers = Vec::new();
    for _ in 0..5 {
        let fx = Fixture::new(256 << 10, &[1 << 20], 401);
        let choking = Faults {
            never_unchoke: true,
            ..Faults::default()
        };
        let started = leaving.spawn(async move { seeder(&fx, choking).await });
        peers.push(started.await.unwrap());
    }
    let shrinks = Fixture::new(256 << 10, &[1 << 20], 401);
    let loads = Fixture::new(256 << 10, &[32 << 20], 402);
    // Slow enough to go on for the whole test.
    let slow = Faults {
        rate_bps: Some(512 << 10),
        ..Faults::default()
    };
    let good = seeder(&loads, slow).await;
    let eng = Engine::start(config()).await;
    let (a, b) = (add(&eng, &shrinks, peers), add(&eng, &loads, vec![good]));
    let mut stuck = a.open(FileIdx(0), 0).unwrap();
    let stuck = tokio::spawn(async move { while stuck.next().await.is_some_and(|f| f.is_ok()) {} });
    let mut plays = b.open(FileIdx(0), 0).unwrap();
    let plays = tokio::spawn(async move { while plays.next().await.is_some_and(|f| f.is_ok()) {} });
    tokio::time::timeout(Duration::from_secs(10), async {
        while open(&a) < 5 || open(&b) < 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("every peer connects");
    // The monitor looks every 5 s: let it see them, and then their loss.
    tokio::time::sleep(Duration::from_millis(5500)).await;
    leaving.shutdown_background();
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(open(&a), 0, "the peers are gone");
    assert!(!plays.is_finished(), "still loading");
    assert_eq!(
        (open(&b), dialed(&b)),
        (1, 1),
        "the connection was replaced"
    );
    stuck.abort();
    plays.abort();
    eng.shutdown().await;
}

/// A block a second for nine peers of two torrents: the one peer of the second
/// waits its turn far longer than a silent peer is kept, and it is not to blame.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_low_download_limit_drops_no_peer() {
    let busy = Fixture::new(256 << 10, &[32 << 20], 403);
    let starved = Fixture::new(256 << 10, &[32 << 20], 404);
    let mut peers = Vec::new();
    for _ in 0..8 {
        peers.push(seeder(&busy, Faults::default()).await);
    }
    let only = seeder(&starved, Faults::default()).await;
    let mut cfg = EngineConfig {
        download_limit: 16 << 10,
        ..config()
    };
    cfg.sched.dead_after = ticks::secs(3);
    let eng = Engine::start(cfg).await;
    let a = add(&eng, &busy, peers);
    a.prebuffer(FileIdx(0), 0, 30.0).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let b = add(&eng, &starved, vec![only]);
    b.prebuffer(FileIdx(0), 0, 30.0).unwrap();
    tokio::time::sleep(Duration::from_secs(15)).await;
    assert_eq!((open(&a), dialed(&a)), (8, 8));
    assert_eq!((open(&b), dialed(&b)), (1, 1));
    eng.shutdown().await;
}
