//! Review: engine networking. A peer banned for bad data reconnects inbound.
#![allow(clippy::unwrap_used)]

mod support;

use std::{net::SocketAddr, sync::atomic::Ordering, time::Duration};

use seedpipe_engine::{AddOptions, Engine, EngineConfig};
use seedpipe_types::FileIdx;
use seedpipe_wire::{
    Capabilities, Control, FastMessage, Frame, Handshake, Id20, Message, PeerConnection, Role,
};
use support::Fixture;
use tokio::net::TcpStream;

const CAPS: Capabilities = Capabilities {
    extended: true,
    fast: true,
    dht: false,
};

async fn engine_with(peer_target: usize) -> Engine {
    Engine::start(EngineConfig {
        cache_bytes: 64 << 20,
        hash_threads: Some(2),
        dht: false,
        peer_target,
        listen: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        ..EngineConfig::default()
    })
    .await
}

fn peer_id(n: u8) -> Id20 {
    let mut id = [b'R'; 20];
    id[0] = n;
    Id20::new(id)
}

async fn dial_in(
    eng: &Engine,
    ih: Id20,
    n: u8,
) -> Result<PeerConnection<TcpStream>, seedpipe_wire::WireError> {
    let sock = TcpStream::connect(("127.0.0.1", eng.peer_port())).await?;
    PeerConnection::open(sock, &Handshake::new(ih, peer_id(n), CAPS), Role::Outbound).await
}

/// Serve corrupt blocks for every request, inbound, until the engine hangs up.
/// Returns how many requests the engine sent on this connection.
async fn corrupt_inbound(eng: &Engine, fx: &Fixture, n: u8, idle: Duration) -> usize {
    let Ok(mut peer) = dial_in(eng, fx.info_hash, n).await else {
        return 0;
    };
    if peer.send_fast(FastMessage::HaveAll).await.is_err() {
        return 0;
    }
    let mut requests = 0;
    loop {
        let frame = match tokio::time::timeout(idle, peer.receive()).await {
            Err(_) => return requests,
            Ok(Err(_)) => return requests,
            Ok(Ok(f)) => f,
        };
        let r = match frame {
            Frame::Control(Control::Base(Message::Interested)) => {
                if peer.send(&Message::Unchoke).await.is_err() {
                    return requests;
                }
                continue;
            }
            Frame::Control(Control::Base(Message::Request(r))) => r,
            _ => continue,
        };
        requests += 1;
        let start = r.index as usize * fx.piece_len as usize + r.begin as usize;
        let mut block = fx.data[start..start + r.length as usize].to_vec();
        block[0] ^= 0xFF;
        if peer.send_piece(r.index, r.begin, &block).await.is_err() {
            return requests;
        }
    }
}

/// A peer banned for bad data reconnects inbound (new ephemeral port) and is
/// accepted and asked for data again: the ban set is keyed by ip:port, and the
/// accept loop never consults it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn banned_peer_cannot_reconnect_inbound() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 26);
    let eng = engine_with(80).await;
    let t = eng.add(fx.meta(), AddOptions::default()).unwrap();
    let _reader = t.open(FileIdx(0), 0).unwrap();
    let first = corrupt_inbound(&eng, &fx, 1, Duration::from_secs(15)).await;
    assert!(first > 0, "engine never requested from the corrupt peer");
    assert!(
        t.counters().pieces_failed.load(Ordering::Relaxed) >= 2,
        "the first connection should have ended with a ban"
    );
    let failed = t.counters().pieces_failed.load(Ordering::Relaxed);
    let second = corrupt_inbound(&eng, &fx, 2, Duration::from_secs(3)).await;
    let failed_again = t.counters().pieces_failed.load(Ordering::Relaxed);
    eng.shutdown().await;
    assert_eq!(
        second,
        0,
        "banned peer was accepted inbound and sent {second} requests \
         ({} more pieces failed)",
        failed_again - failed
    );
}
