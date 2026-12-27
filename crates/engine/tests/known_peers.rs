//! Peers that held a connection are remembered in the store and dialled first after
//! a restart, before (here: without) any discovery source.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use seedpipe_engine::{
    AddOptions, Engine, EngineConfig, Link, MemStore, MetaStore, Restored, StoreError,
    TorrentRecord,
};
use seedpipe_types::FileIdx;
use seedpipe_wire::{Capabilities, Handshake, Id20, PeerConnection, Role};
use support::Fixture;
use tokio::net::TcpListener;

const CAPS: Capabilities = Capabilities {
    extended: true,
    fast: true,
    dht: false,
};

fn config() -> EngineConfig {
    EngineConfig {
        cache_bytes: 16 << 20,
        hash_threads: Some(1),
        dht: false,
        peer_target: 4,
        listen: None,
        // Nothing streams here: stay awake (connected) for the whole test.
        sleep_after: Duration::from_secs(60),
        // A route change on this machine (an IPv6 privacy address rotating, a
        // CI runner's network settling) drops every peer, and the redial starts
        // the 10 s that make a peer known over again.
        watch_network: false,
        ..EngineConfig::default()
    }
}

/// A peer that handshakes and holds every connection; logs when each was accepted.
async fn holding_peer(ih: Id20, stop: Arc<AtomicBool>) -> (SocketAddr, Arc<Mutex<Vec<Instant>>>) {
    holding_peer_at("127.0.0.1:0".parse().unwrap(), ih, stop).await
}

async fn holding_peer_at(
    addr: SocketAddr,
    ih: Id20,
    stop: Arc<AtomicBool>,
) -> (SocketAddr, Arc<Mutex<Vec<Instant>>>) {
    let listener = TcpListener::bind(addr).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let accepted = log.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            accepted.lock().unwrap().push(Instant::now());
            let local = Handshake::new(ih, Id20::new([7u8; 20]), CAPS);
            let stop = stop.clone();
            tokio::spawn(async move {
                let Ok(mut peer) = PeerConnection::open(sock, &local, Role::Inbound).await else {
                    return;
                };
                while !stop.load(Ordering::Acquire) {
                    if tokio::time::timeout(Duration::from_millis(50), peer.receive())
                        .await
                        .is_ok_and(|r| r.is_err())
                    {
                        return;
                    }
                }
            });
        }
    });
    (addr, log)
}

/// Waits up to `limit` for `torrent` to have a connected peer.
async fn wait_for_a_peer(
    torrent: &seedpipe_engine::TorrentHandle,
    limit: Duration,
) -> Result<(), tokio::time::error::Elapsed> {
    tokio::time::timeout(limit, async {
        while torrent.counters().peers.load(Ordering::Relaxed) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

/// Waits until the connection the engine reported has been held for `held`;
/// panics if it dropped or the peer was dialled again meanwhile. (The first dial
/// may be two accepts, an encrypted attempt then plaintext, both before the
/// peer counts as connected.)
async fn hold_the_connection(
    torrent: &seedpipe_engine::TorrentHandle,
    log: &Mutex<Vec<Instant>>,
    held: Duration,
) {
    let since = Instant::now();
    let accepted = log.lock().unwrap().len();
    while since.elapsed() < held {
        assert_eq!(
            log.lock().unwrap().len(),
            accepted,
            "the connection was redialled after {:?}",
            since.elapsed()
        );
        assert_ne!(
            torrent.counters().peers.load(Ordering::Relaxed),
            0,
            "the connection dropped after {:?}",
            since.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_held_a_connection_is_redialled_after_restart() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 41);
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, log) = holding_peer(fx.info_hash, stop.clone()).await;
    let store = Arc::new(MemStore::default());

    let first = Engine::start_with_store(config(), store.clone()).await;
    let torrent = first
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![addr],
                ..AddOptions::default()
            },
        )
        .unwrap();
    // The 10 s that make a peer known count from the connection, not from `add`:
    // on a slow runner the dial alone can eat a fixed sleep's margin.
    wait_for_a_peer(&torrent, Duration::from_secs(10))
        .await
        .expect("the given peer is dialled");
    // Held long enough to count as known (10 s, with room for the connector to
    // take in the dial it reported), then a clean stop saves it.
    hold_the_connection(&torrent, &log, Duration::from_secs(11)).await;
    first.shutdown().await;
    let key = format!("peers/{}", fx.info_hash.as_string());
    let saved = store
        .get_value(&key)
        .unwrap()
        .expect("known peers are saved on stop");
    assert!(!saved.is_empty());
    let before = log.lock().unwrap().len();

    // Same torrent, no peers given and no DHT: only the saved peer can be dialled.
    let second = Engine::start_with_store(config(), store.clone()).await;
    let torrent = second.add(fx.meta(), AddOptions::default()).unwrap();
    wait_for_a_peer(&torrent, Duration::from_secs(3))
        .await
        .expect("the saved peer is dialled at start");
    assert!(log.lock().unwrap().len() > before);

    // Removing the torrent forgets its peers.
    second.remove(&fx.info_hash).await.unwrap();
    let left = store.get_value(&key).unwrap();
    assert!(left.as_ref().is_none_or(|v| v.is_empty()), "left {left:?}");
    stop.store(true, Ordering::Release);
    second.shutdown().await;
}

/// A temporary torrent saves no known peers, not even on a clean stop: it
/// leaves nothing in the store.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_temporary_torrent_saves_no_known_peers() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 43);
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, _log) = holding_peer(fx.info_hash, stop.clone()).await;
    let store = Arc::new(MemStore::default());
    let engine = Engine::start_with_store(config(), store.clone()).await;
    let torrent = engine
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![addr],
                temporary: true,
                ..AddOptions::default()
            },
        )
        .unwrap();
    wait_for_a_peer(&torrent, Duration::from_secs(10))
        .await
        .expect("the given peer is dialled");
    tokio::time::sleep(Duration::from_secs(12)).await;
    engine.shutdown().await;
    stop.store(true, Ordering::SeqCst);
    let key = format!("peers/{}", fx.info_hash.as_string());
    assert_eq!(store.get_value(&key).unwrap(), None);
}

/// Without a save period known peers wait in memory for the shutdown, also when
/// their torrent is unloaded meanwhile, and are dialled when it loads again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn known_peers_wait_for_the_shutdown_without_a_save_period() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 44);
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, log) = holding_peer(fx.info_hash, stop.clone()).await;
    let store = Arc::new(MemStore::default());
    let config = EngineConfig {
        save_every: None,
        sleep_after: Duration::from_secs(14),
        idle_unload: Some(Duration::from_millis(100)),
        ..config()
    };
    let engine = Engine::start_with_store(config, store.clone()).await;
    let options = AddOptions {
        peers: vec![addr],
        ..AddOptions::default()
    };
    // Through a link, which stores it: only a stored torrent is unloaded.
    let file = [b"d4:info", fx.meta_info.as_slice(), b"e"].concat();
    let link = Link::Torrent(file);
    let added = engine.add_link_with_outcome(&link, options).await;
    let (torrent, _) = added.unwrap();
    wait_for_a_peer(&torrent, Duration::from_secs(10))
        .await
        .expect("the given peer is dialled");
    drop(torrent);
    tokio::time::timeout(Duration::from_secs(30), async {
        while engine.get(&fx.info_hash).is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the idle torrent is unloaded");
    let key = format!("peers/{}", fx.info_hash.as_string());
    assert_eq!(store.get_value(&key).unwrap(), None, "written too early");

    // Loaded again with no peers given: only the remembered one can be dialled.
    let before = log.lock().unwrap().len();
    let torrent = engine.torrent(&fx.info_hash).await.unwrap();
    wait_for_a_peer(&torrent, Duration::from_secs(3))
        .await
        .expect("the remembered peer is dialled");
    assert!(log.lock().unwrap().len() > before);
    engine.shutdown().await;
    stop.store(true, Ordering::Release);
    let saved = store.get_value(&key).unwrap();
    assert!(
        saved.is_some_and(|bytes| !bytes.is_empty()),
        "saved on stop"
    );
}

/// A torrent kept only once it is asleep had its peers' save skipped: they are
/// saved when it is unloaded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn known_peers_of_a_torrent_kept_while_asleep_are_saved() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 45);
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, _) = holding_peer(fx.info_hash, stop.clone()).await;
    let store = Arc::new(MemStore::default());
    let config = EngineConfig {
        sleep_after: Duration::from_secs(12),
        idle_unload: Some(Duration::from_millis(100)),
        ..config()
    };
    let engine = Engine::start_with_store(config, store.clone()).await;
    let file = [b"d4:info", fx.meta_info.as_slice(), b"e"].concat();
    let link = Link::Torrent(file);
    let temporary = AddOptions {
        peers: vec![addr],
        temporary: true,
        ..AddOptions::default()
    };
    let added = engine.add_link_with_outcome(&link, temporary).await;
    let (torrent, _) = added.unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        wait_for_a_peer(&torrent, Duration::from_secs(10))
            .await
            .expect("the given peer is dialled");
        while !torrent.status().asleep {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("it falls asleep");
    drop(torrent);
    let key = format!("peers/{}", fx.info_hash.as_string());
    assert_eq!(store.get_value(&key).unwrap(), None, "temporary");

    let kept = engine.add_link_with_outcome(&link, AddOptions::default());
    drop(kept.await.unwrap());
    tokio::time::timeout(Duration::from_secs(10), async {
        while engine.get(&fx.info_hash).is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the idle torrent is unloaded");
    // The engine forgets the torrent first, then stops it, which saves the list.
    let saved = || store.get_value(&key).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while saved().is_none_or(|bytes| bytes.is_empty()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("saved");
    engine.shutdown().await;
    stop.store(true, Ordering::Release);
}

/// A store that is slow with the first list of known peers it gets.
#[derive(Default)]
struct SlowStore {
    inner: MemStore,
    slept: AtomicBool,
}

impl MetaStore for SlowStore {
    fn load_all(&self) -> Result<Restored, StoreError> {
        self.inner.load_all()
    }
    fn load_info(&self, ih: &Id20) -> Result<Option<Vec<u8>>, StoreError> {
        self.inner.load_info(ih)
    }
    fn save_meta(&self, r: &TorrentRecord, info: &[u8]) -> Result<(), StoreError> {
        self.inner.save_meta(r, info)
    }
    fn save_record(&self, r: &TorrentRecord) -> Result<(), StoreError> {
        self.inner.save_record(r)
    }
    fn save_record_durable(&self, r: &TorrentRecord) -> Result<(), StoreError> {
        self.inner.save_record_durable(r)
    }
    fn remove(&self, ih: &Id20) -> Result<(), StoreError> {
        self.inner.remove(ih)
    }
    fn get_values(&self, keys: &[&str]) -> Result<Vec<Option<Vec<u8>>>, StoreError> {
        self.inner.get_values(keys)
    }
    fn put_values(&self, values: &[(&str, &[u8])]) -> Result<(), StoreError> {
        let peers = values.iter().any(|(key, _)| key.starts_with("peers/"));
        if peers && !self.slept.swap(true, Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
        }
        self.inner.put_values(values)
    }
    fn flush(&self) -> Result<(), StoreError> {
        self.inner.flush()
    }
}

/// Without a save period the list from before a torrent last slept is still in
/// memory at the shutdown: writing it must not undo the newer one the torrent
/// saves as it stops. On one thread, where the older write always begins first.
#[tokio::test]
async fn an_older_list_held_until_the_shutdown_does_not_replace_a_newer_one() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 46);
    let stop = Arc::new(AtomicBool::new(false));
    let (first, _) = holding_peer(fx.info_hash, stop.clone()).await;
    // Not there yet when the torrent is awake for the first time.
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let second = free.local_addr().unwrap();
    drop(free);
    let store = Arc::new(SlowStore::default());
    let config = EngineConfig {
        save_every: None,
        sleep_after: Duration::from_secs(12),
        ..config()
    };
    let engine = Engine::start_with_store(config, store.clone()).await;
    let options = AddOptions {
        peers: vec![first, second],
        ..AddOptions::default()
    };
    let file = [b"d4:info", fx.meta_info.as_slice(), b"e"].concat();
    let link = Link::Torrent(file);
    let added = engine.add_link_with_outcome(&link, options).await;
    let (torrent, _) = added.unwrap();
    let until = async |what: &str, done: &dyn Fn() -> bool| {
        let wait = async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let waited = tokio::time::timeout(Duration::from_secs(20), wait).await;
        waited.unwrap_or_else(|_| panic!("{what}"));
    };
    let peers = || torrent.counters().peers.load(Ordering::Relaxed);
    until("the first peer connects", &|| peers() == 1).await;
    until("it falls asleep", &|| torrent.status().asleep).await;

    holding_peer_at(second, fx.info_hash, stop.clone()).await;
    let stream = torrent.open(FileIdx(0), 0).unwrap();
    until("both peers connect", &|| peers() == 2).await;
    tokio::time::sleep(Duration::from_millis(10_200)).await;
    engine.shutdown().await;
    drop(stream);
    stop.store(true, Ordering::Release);
    let key = format!("peers/{}", fx.info_hash.as_string());
    let saved = store.get_value(&key).unwrap().unwrap();
    for peer in [first, second] {
        let port = peer.port().to_be_bytes();
        assert!(
            saved.windows(2).any(|bytes| bytes == port),
            "{peer} is lost"
        );
    }
}
