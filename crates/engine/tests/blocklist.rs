//! The IP blocklist against loopback peers: no dial, no metadata fetch and no
//! inbound connection reaches a listed address.
#![cfg(feature = "blocklist")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{net::SocketAddr, path::PathBuf, sync::atomic::Ordering, time::Duration};

use seedpipe_engine::{AddOptions, Engine, EngineConfig, Link, metrics::INBOUND_REJECTED};
use seedpipe_wire::{Capabilities, Handshake, Id20, PeerConnection, Role};
use support::{Faults, Fixture, seeder};
use tokio::net::TcpStream;

fn list(name: &str, body: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("seedpipe-{name}-{}.p2p", std::process::id()));
    std::fs::write(&path, body).unwrap();
    path
}

async fn engine(blocklist: PathBuf) -> Engine {
    Engine::start(EngineConfig {
        cache_bytes: 64 << 20,
        hash_threads: Some(1),
        dht: false,
        upnp: false,
        listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        metadata_timeout: Duration::from_secs(3),
        blocklist: Some(blocklist),
        ..EngineConfig::default()
    })
    .await
}

fn blocked(eng: &Engine) -> [u64; 2] {
    let b = &eng.metrics().blocked_peers;
    [b.get(0), b.get(1)]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listed_peers_are_never_dialled_or_accepted() {
    let path = list("blocklist", "loopback:127.0.0.0-127.255.255.255\n");
    let fx = Fixture::new(64 * 1024, &[256 * 1024], 3);
    let peer = seeder(&fx, Faults::default()).await;
    let eng = engine(path.clone()).await;
    assert_eq!(eng.blocklist_ranges(), None, "read on first use only");

    // A magnet's metadata fetch dials through the vetted transport.
    let magnet = Link::Magnet {
        info_hash: fx.info_hash,
        trackers: Vec::new(),
    };
    let opts = AddOptions {
        peers: vec![peer],
        ..AddOptions::default()
    };
    assert!(eng.resolve_meta(&magnet, &opts).await.is_err());
    assert_eq!(eng.blocklist_ranges(), Some(1));
    assert_eq!(blocked(&eng)[0], 1, "the one dial was refused");

    // A torrent's connector drops the candidate before dialling it.
    let t = eng.add(fx.meta(), opts).unwrap();
    let _reader = t.open(seedpipe_types::FileIdx(0), 0).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while blocked(&eng)[0] < 2 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(blocked(&eng)[0], 2);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(t.counters().peers.load(Ordering::Relaxed), 0);
    let dials: u64 = eng.metrics().peer_dials.iter().map(|(_, n)| n).sum();
    assert_eq!(dials, 0, "nothing was dialled");

    // An inbound peer from a listed address is dropped before its handshake.
    let caps = Capabilities {
        extended: true,
        fast: true,
        dht: false,
    };
    let sock = TcpStream::connect(("127.0.0.1", eng.peer_port()))
        .await
        .unwrap();
    let hello = Handshake::new(fx.info_hash, Id20::new([b'B'; 20]), caps);
    assert!(
        PeerConnection::open(sock, &hello, Role::Outbound)
            .await
            .is_err()
    );
    assert_eq!(blocked(&eng)[1], 1);
    assert_eq!(eng.metrics().inbound[0].get(INBOUND_REJECTED), 1);
    eng.shutdown().await;
    let _ = std::fs::remove_file(path);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unlisted_peers_still_connect() {
    let path = list("blocklist-other", "elsewhere:192.0.2.0-192.0.2.255\n");
    let fx = Fixture::new(64 * 1024, &[256 * 1024], 4);
    let peer = seeder(&fx, Faults::default()).await;
    let eng = engine(path.clone()).await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![peer],
                ..AddOptions::default()
            },
        )
        .unwrap();
    let _reader = t.open(seedpipe_types::FileIdx(0), 0).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while t.counters().peers.load(Ordering::Relaxed) == 0 && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(t.counters().peers.load(Ordering::Relaxed), 1);
    assert_eq!(blocked(&eng), [0, 0]);
    eng.shutdown().await;
    let _ = std::fs::remove_file(path);
}
