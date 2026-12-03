//! PARITY-15: a network change re-announces to the trackers at once instead of
//! at their next interval (often 30 minutes), so the swarm learns our new address.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use seedpipe_engine::{Engine, EngineConfig, Link};
use seedpipe_types::FileIdx;
use support::Fixture;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
    time::timeout,
};

/// An HTTP tracker that reports each announce's request line and names no peers.
async fn tracker() -> (String, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/announce", listener.local_addr().unwrap());
    let (heard, announces) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let heard = heard.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let Ok(byte) = s.read_u8().await else { return };
                    request.push(byte);
                }
                let line = String::from_utf8_lossy(&request);
                let _ = heard.send(line.lines().next().unwrap_or_default().to_owned());
                let body = b"d8:intervali1800e5:peers0:e";
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body).await;
            });
        }
    });
    (url, announces)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_network_change_reannounces_to_the_trackers() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 41);
    let (url, mut announces) = tracker().await;
    let mut file = format!("d8:announce{}:{url}4:info", url.len()).into_bytes();
    file.extend_from_slice(&fx.meta_info);
    file.push(b'e');
    let eng = Engine::start(EngineConfig {
        dht: false,
        upnp: false,
        listen: None,
        hash_threads: Some(1),
        pause_after: Duration::from_secs(600),
        ..EngineConfig::default()
    })
    .await;
    let t = eng
        .add_link(&Link::Torrent(file), Default::default())
        .await
        .unwrap();
    let _stream = t.open(FileIdx(0), 0).unwrap();
    let first = timeout(Duration::from_secs(5), announces.recv())
        .await
        .expect("no first announce")
        .unwrap();
    assert!(first.contains("event=started"), "{first}");

    // A host's connectivity callbacks come in bursts: one round answers them.
    for _ in 0..3 {
        eng.notify_network_changed();
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let again = timeout(Duration::from_secs(5), announces.recv())
        .await
        .expect("no announce after the network changed")
        .unwrap();
    assert!(again.contains("info_hash="), "{again}");
    let more = timeout(Duration::from_secs(3), announces.recv()).await;
    assert!(more.is_err(), "a second round inside 30 s: {more:?}");
    eng.shutdown().await;
}
