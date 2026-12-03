//! CDX-5: a torrent added but never streamed sleeps after `sleep_after` instead
//! of holding up to `peer_target` peers indefinitely, and still streams later.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Engine, EngineConfig};
use seedpipe_types::FileIdx;
use support::{Faults, Fixture, seeder};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_added_torrent_that_is_never_played_goes_to_sleep() {
    let fx = Fixture::new(64 * 1024, &[512 * 1024], 91);
    let eng = Engine::start(EngineConfig {
        dht: false,
        listen: None,
        upnp: false,
        sleep_after: Duration::from_millis(300),
        ..EngineConfig::default()
    })
    .await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![seeder(&fx, Faults::default()).await],
                ..AddOptions::default()
            },
        )
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !t.status().asleep {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("an unplayed torrent stayed awake");
    assert_eq!(t.status().peers, 0);

    // A stream wakes it and reads everything.
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let mut got = Vec::new();
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(20), r.next())
        .await
        .expect("stream stalled")
    {
        got.extend_from_slice(&frame.unwrap());
    }
    assert!(got == *fx.data);
    eng.shutdown().await;
}
