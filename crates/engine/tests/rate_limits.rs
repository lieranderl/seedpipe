//! Engine-wide download and upload limits over loopback.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::{Duration, Instant};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Engine, EngineConfig, FileReader};
use seedpipe_types::FileIdx;
use support::{Faults, Fixture, seeder};

const MIB: u64 = 1 << 20;

async fn read_all(mut r: FileReader) -> usize {
    let mut len = 0;
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(30), r.next())
        .await
        .expect("stream stalled")
    {
        len += frame.expect("stream error").len();
    }
    len
}

fn engine_config(download_limit: u64) -> EngineConfig {
    EngineConfig {
        cache_bytes: 64 * MIB,
        hash_threads: Some(2),
        listen: None,
        dht: false,
        upnp: false,
        download_limit,
        ..EngineConfig::default()
    }
}

async fn engine(download_limit: u64) -> Engine {
    Engine::start(engine_config(download_limit)).await
}

/// Four MiB at 1 MiB/s: the burst and the critical blocks' one second of debt
/// pass at once, the rest at the limit, so it takes over two seconds (loopback
/// alone takes well under one). Lifting the limit while running finishes the
/// next read at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_download_limit_holds_streams_to_it_and_changes_at_once() {
    let fx = Fixture::new(256 * 1024, &[4 * MIB, 4 * MIB], 7);
    let peers = vec![
        seeder(&fx, Faults::default()).await,
        seeder(&fx, Faults::default()).await,
    ];
    let eng = engine(MIB).await;
    assert_eq!(eng.rate_limits(), (MIB, 0));
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers,
                ..AddOptions::default()
            },
        )
        .unwrap();
    let start = Instant::now();
    assert_eq!(
        read_all(t.open(FileIdx(0), 0).unwrap()).await,
        4 * MIB as usize
    );
    let limited = start.elapsed();
    assert!(limited >= Duration::from_secs(2), "took {limited:?}");

    eng.set_rate_limits(0, 0);
    assert_eq!(eng.rate_limits(), (0, 0));
    let start = Instant::now();
    assert_eq!(
        read_all(t.open(FileIdx(1), 0).unwrap()).await,
        4 * MIB as usize
    );
    let free = start.elapsed();
    assert!(
        free < limited / 2,
        "unlimited took {free:?}, limited {limited:?}"
    );
    eng.shutdown().await;
}

/// An engine that read the whole torrent serves it to a second engine at its
/// upload limit (the critical-range allowance applies to downloads only), and
/// lifting the limit while running serves the next file at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_upload_limit_holds_what_peers_get_and_changes_at_once() {
    let fx = Fixture::new(256 * 1024, &[4 * MIB, 4 * MIB], 11);
    let origin = seeder(&fx, Faults::default()).await;
    let uploader = Engine::start(EngineConfig {
        listen: Some(std::net::SocketAddr::from(([127, 0, 0, 1], 0))),
        upload_limit: MIB,
        sleep_after: Duration::from_secs(600),
        ..engine_config(0)
    })
    .await;
    let held = uploader
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![origin],
                ..AddOptions::default()
            },
        )
        .unwrap();
    for file in [0, 1] {
        assert_eq!(
            read_all(held.open(FileIdx(file), 0).unwrap()).await,
            4 * MIB as usize
        );
    }

    let eng = engine(0).await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![std::net::SocketAddr::from((
                    [127, 0, 0, 1],
                    uploader.peer_port(),
                ))],
                ..AddOptions::default()
            },
        )
        .unwrap();
    let start = Instant::now();
    assert_eq!(
        read_all(t.open(FileIdx(0), 0).unwrap()).await,
        4 * MIB as usize
    );
    let limited = start.elapsed();
    assert!(limited >= Duration::from_secs(3), "took {limited:?}");

    uploader.set_rate_limits(0, 0);
    let start = Instant::now();
    assert_eq!(
        read_all(t.open(FileIdx(1), 0).unwrap()).await,
        4 * MIB as usize
    );
    let free = start.elapsed();
    assert!(
        free < limited / 2,
        "unlimited took {free:?}, limited {limited:?}"
    );
    eng.shutdown().await;
    uploader.shutdown().await;
}
