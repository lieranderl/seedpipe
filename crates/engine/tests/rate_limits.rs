//! Engine-wide download and upload limits, and uploading off, over loopback.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::{Duration, Instant};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Engine, EngineConfig, FileReader};
use seedpipe_types::FileIdx;
use seedpipe_wire::Id20;
use support::{Faults, Fixture, seeder, sha1};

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

/// The same torrent made private: its engines tell no peer about another (no
/// PEX), so an engine that knows one peer gets everything from it.
fn private(mut fx: Fixture) -> Fixture {
    fx.meta_info.pop();
    fx.meta_info.extend_from_slice(b"7:privatei1ee");
    fx.info_hash = Id20::new(sha1(&fx.meta_info));
    fx
}

/// With uploading off an engine still downloads, and gives a peer nothing.
/// Turning uploading on while running serves that peer, and off again stops it,
/// both without waiting for the 10 s rechoke.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_off_gives_peers_nothing_and_changes_at_once() {
    let fx = private(Fixture::new(256 * 1024, &[4 * MIB, 4 * MIB], 13));
    let origin = seeder(&fx, Faults::default()).await;
    let holder = Engine::start(EngineConfig {
        listen: Some(std::net::SocketAddr::from(([127, 0, 0, 1], 0))),
        no_upload: true,
        sleep_after: Duration::from_secs(600),
        ..engine_config(0)
    })
    .await;
    assert!(holder.no_upload());
    let held = holder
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
            4 * MIB as usize,
            "it still downloads"
        );
    }

    let eng = engine(0).await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![std::net::SocketAddr::from((
                    [127, 0, 0, 1],
                    holder.peer_port(),
                ))],
                ..AddOptions::default()
            },
        )
        .unwrap();
    let uploaded = || {
        holder
            .metrics()
            .uploaded_bytes
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    let mut first = t.open(FileIdx(0), 0).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), first.next())
            .await
            .is_err(),
        "nothing arrives while uploading is off"
    );
    assert_eq!(uploaded(), 0);

    let start = Instant::now();
    holder.set_no_upload(false);
    assert!(!holder.no_upload());
    assert_eq!(read_all(first).await, 4 * MIB as usize);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(5), "took {took:?}");
    assert!(uploaded() > 0);

    holder.set_no_upload(true);
    // What was on the wire as it changed may still count.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = uploaded();
    let mut second = t.open(FileIdx(1), 3 * MIB).unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while second.next().await.is_some() {}
    })
    .await;
    assert_eq!(uploaded(), before, "nothing more is sent");
    eng.shutdown().await;
    holder.shutdown().await;
}

/// Blocks the upload limit was holding back when uploading was turned off are
/// refused, not sent later.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_off_drops_blocks_the_limit_holds() {
    let fx = private(Fixture::new(256 * 1024, &[4 * MIB], 17));
    let origin = seeder(&fx, Faults::default()).await;
    let holder = Engine::start(EngineConfig {
        listen: Some(std::net::SocketAddr::from(([127, 0, 0, 1], 0))),
        upload_limit: 32 << 10,
        sleep_after: Duration::from_secs(600),
        ..engine_config(0)
    })
    .await;
    let held = holder
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![origin],
                ..AddOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        read_all(held.open(FileIdx(0), 0).unwrap()).await,
        4 * MIB as usize
    );
    let eng = engine(0).await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![std::net::SocketAddr::from((
                    [127, 0, 0, 1],
                    holder.peer_port(),
                ))],
                ..AddOptions::default()
            },
        )
        .unwrap();
    let _reader = t.open(FileIdx(0), 0).unwrap();
    let uploaded = || {
        holder
            .metrics()
            .uploaded_bytes
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while uploaded() == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the limit lets the first block through");
    holder.set_no_upload(true);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let before = uploaded();
    // The limit would have let six more blocks out by now.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(uploaded(), before);
    eng.shutdown().await;
    holder.shutdown().await;
}
