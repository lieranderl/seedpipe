//! Networks that let TCP connect and then cut the BitTorrent handshake.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{net::SocketAddr, time::Duration};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Encryption, Engine, EngineConfig, Link};
use seedpipe_types::FileIdx;
use seedpipe_wire::UtpTransport;
use support::{Faults, Fixture, seeder};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
};

/// A TCP listener and a uTP socket on one loopback port.
async fn tcp_and_utp() -> (TcpListener, UtpTransport) {
    for _ in 0..20 {
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        if let Ok(utp) = UtpTransport::bind(tcp.local_addr().unwrap()).await {
            return (tcp, utp);
        }
    }
    panic!("no port free for both TCP and uTP");
}

/// Put `seeder` behind an address where TCP connects and is reset on its first
/// bytes, and uTP is passed through.
async fn block_tcp(seeder: SocketAddr) -> SocketAddr {
    let (tcp, utp) = tcp_and_utp().await;
    let addr = utp.local_addr();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = tcp.accept().await {
            let _ = sock.read_u8().await;
            sock.set_zero_linger().unwrap();
        }
    });
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = utp.accept().await {
            tokio::spawn(async move {
                let mut seeder = TcpStream::connect(seeder).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut sock, &mut seeder).await;
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_magnet_resolves_and_plays_where_tcp_handshakes_are_cut() {
    const LEN: u64 = 512 * 1024;
    let fx = Fixture::new(64 * 1024, &[LEN], 21);
    let peer = block_tcp(seeder(&fx, Faults::default()).await).await;
    let eng = Engine::start(EngineConfig {
        cache_bytes: 64 << 20,
        hash_threads: Some(1),
        dht: false,
        upnp: false,
        listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        metadata_timeout: Duration::from_secs(10),
        encryption: Encryption::Prefer,
        ..EngineConfig::default()
    })
    .await;
    let opts = AddOptions {
        peers: vec![peer],
        ..AddOptions::default()
    };
    let magnet = Link::Magnet {
        info_hash: fx.info_hash,
        trackers: Vec::new(),
    };
    let meta = eng.resolve_meta(&magnet, &opts).await.unwrap();
    assert_eq!(meta.info_hash, fx.info_hash);

    let torrent = eng.add(fx.meta(), opts).unwrap();
    let mut reader = torrent.open(FileIdx(0), 0).unwrap();
    let mut len = 0;
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(20), reader.next())
        .await
        .expect("stream stalled")
    {
        len += frame.expect("stream error").len() as u64;
    }
    assert_eq!(len, LEN);
    eng.shutdown().await;
}
