//! Review tests (lens: actor / peer task / reader concurrency and lifecycle).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Engine, EngineConfig};
use seedpipe_types::FileIdx;
use support::Fixture;

async fn engine(cache: u64) -> Engine {
    Engine::start(EngineConfig {
        cache_bytes: cache,
        hash_threads: Some(2),
        ..EngineConfig::default()
    })
    .await
}

/// A reader opened while `Engine::remove` is in flight (Shutdown already queued,
/// torrent cancel not yet set) is accepted by `open`, but its `ReaderOpen` sits behind
/// `Shutdown` in the inbox and is never handled: nothing ever calls `remove()` on its
/// state, so the stream stays Pending forever.
#[tokio::test(flavor = "current_thread")]
async fn reader_opened_during_remove_terminates() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 11);
    let eng = engine(16 << 20).await;
    let t = eng.add(fx.meta(), AddOptions::default()).unwrap();
    let ih = t.info_hash();
    let mut rm = Box::pin(eng.remove(&ih));
    // First poll: registry entry removed, Shutdown sent, waiting for the actor.
    assert!(futures::poll!(&mut rm).is_pending());
    let r = t.open(FileIdx(0), 0);
    rm.await.unwrap();
    let Ok(mut r) = r else {
        return; // open refused: fine
    };
    let res = tokio::time::timeout(Duration::from_secs(5), r.next()).await;
    assert!(
        res.is_ok(),
        "reader opened during remove never ends (no Removed error, no wake)"
    );
}
