//! Review (HTTP robustness): DESIGN §11 connection limits.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use seedpipe_engine::{Engine, EngineConfig};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// DESIGN §11: "header read 10 s". A client that sends a partial request head and
/// stalls (slowloris) must be dropped; today the connection is held open.
///
/// Paused time: the 12 s pass at once. Client and server share the one runtime
/// thread, and loopback writes land before the runtime parks, so the clock only
/// jumps when both sides are waiting.
#[tokio::test(start_paused = true)]
async fn review_header_read_timeout_enforced() {
    let eng = Engine::start(EngineConfig {
        dht: false,
        upnp: false,
        ..EngineConfig::default()
    })
    .await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let e = eng.clone();
    tokio::spawn(async move {
        let _ = seedpipe_httpd::serve(e, listener, std::future::pending()).await;
    });
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(b"GET /healthz HTTP/1.1\r\nHost: x\r\n")
        .await
        .unwrap();
    // Under the timeout the connection stays open.
    tokio::time::sleep(seedpipe_httpd::HEADER_READ_TIMEOUT - Duration::from_secs(2)).await;
    let mut b = [0u8; 256];
    let early = tokio::time::timeout(Duration::from_millis(500), s.read(&mut b)).await;
    assert!(early.is_err(), "closed before the header read timeout");
    tokio::time::sleep(Duration::from_secs(4)).await;
    let r = tokio::time::timeout(Duration::from_millis(500), s.read(&mut b)).await;
    assert!(
        r.is_ok(),
        "connection with an unfinished request head still open after 12 s"
    );
    eng.shutdown().await;
}
