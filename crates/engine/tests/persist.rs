//! Persistence through the engine (DESIGN §11.1): torrents saved on add, restored
//! lazily, loaded on first use, forgotten on remove, retried after a failed write.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use futures::StreamExt;
use seedpipe_engine::{
    Engine, EngineConfig, EngineError, Entry, FileReader, Id20, Link, MemStore, MetaStore,
    Restored, StoreError, TorrentRecord,
};
use seedpipe_types::FileIdx;
use support::{Faults, Fixture, seeder};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn cfg() -> EngineConfig {
    EngineConfig {
        cache_bytes: 64 << 20,
        hash_threads: Some(2),
        dht: false,
        upnp: false,
        metadata_timeout: Duration::from_secs(2),
        ..EngineConfig::default()
    }
}

/// An HTTP tracker that announces `peers` to everyone.
async fn tracker(peers: Vec<SocketAddr>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut compact = Vec::new();
    for p in &peers {
        let SocketAddr::V4(v4) = p else { continue };
        compact.extend_from_slice(&v4.ip().octets());
        compact.extend_from_slice(&v4.port().to_be_bytes());
    }
    let mut body = format!("d8:intervali30e5:peers{}:", compact.len()).into_bytes();
    body.extend_from_slice(&compact);
    body.push(b'e');
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(&body).await;
            });
        }
    });
    format!("http://{addr}/announce")
}

/// `.torrent` bytes for the fixture, announcing to `tracker`.
fn torrent_file(fx: &Fixture, tracker: &str) -> Vec<u8> {
    let mut t = format!("d8:announce{}:{tracker}4:info", tracker.len()).into_bytes();
    t.extend_from_slice(&fx.meta_info);
    t.push(b'e');
    t
}

async fn read_all(mut r: FileReader) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(frame) = tokio::time::timeout(Duration::from_secs(20), r.next())
        .await
        .expect("stream stalled")
    {
        out.extend_from_slice(&frame.expect("stream error"));
    }
    out
}

async fn swarm(fx: &Fixture) -> Vec<u8> {
    let peers = vec![
        seeder(fx, Faults::default()).await,
        seeder(fx, Faults::default()).await,
    ];
    torrent_file(fx, &tracker(peers).await)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_restores_lazily_and_streams_after_restart() {
    let fx = Fixture::new(256 * 1024, &[3 * 1024 * 1024 + 777, 1024 * 1024], 11);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());

    let first = Engine::start_with_store(cfg(), store.clone()).await;
    let (t, created) = first
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    assert!(created);
    assert_eq!(first.persisted(&t.info_hash()), Some(true));
    first.shutdown().await;

    let second = Engine::start_with_store(cfg(), store.clone()).await;
    assert_eq!(second.restore().await.unwrap(), 1);
    // Restored lazily: listed, not loaded.
    assert!(second.get(&fx.info_hash).is_none());
    let entries = second.entries();
    assert_eq!(entries.len(), 1);
    let Entry::Stored(rec) = &entries[0] else {
        panic!("restored torrent should not be loaded yet")
    };
    assert_eq!(rec.files.len(), 2);
    assert_eq!(rec.name, "fixture");
    assert!(!entries[0].status().streams.iter().any(|_| true));

    // First use loads it from the store and finds peers via the stored tracker.
    let t = second.torrent(&fx.info_hash).await.unwrap();
    assert!(second.entry(&fx.info_hash).unwrap().is_loaded());
    let got = read_all(t.open(FileIdx(0), 0).unwrap()).await;
    assert!(
        got == fx.data[..fx.files[0] as usize],
        "bytes differ after restore"
    );
    // Adding the same torrent again returns it, not a duplicate.
    let (_, created) = second
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    assert!(!created);
    assert_eq!(store.load_all().unwrap().torrents.len(), 1);
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_removes_a_stored_torrent_without_loading_it() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 12);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let first = Engine::start_with_store(cfg(), store.clone()).await;
    first
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    first.shutdown().await;

    let second = Engine::start_with_store(cfg(), store.clone()).await;
    second.restore().await.unwrap();
    second.remove(&fx.info_hash).await.unwrap();
    assert!(second.entry(&fx.info_hash).is_none());
    assert!(store.load_all().unwrap().torrents.is_empty());
    assert!(store.load_info(&fx.info_hash).unwrap().is_none());
    assert!(matches!(
        second.remove(&fx.info_hash).await,
        Err(EngineError::NotFound)
    ));
    assert!(matches!(
        second.torrent(&fx.info_hash).await,
        Err(EngineError::NotFound)
    ));
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_retries_a_failed_save_and_leaves_failed_remove_visible() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 13);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;

    store.fail_writes(true);
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    // Accepted in memory, reported as not persisted.
    assert_eq!(eng.persisted(&t.info_hash()), Some(false));
    store.fail_writes(false);
    eng.shutdown().await; // the final pass retries
    assert_eq!(store.load_all().unwrap().torrents.len(), 1);

    // A failed delete must remain visible and can be retried by the caller.
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    eng.restore().await.unwrap();
    store.fail_writes(true);
    assert!(matches!(
        eng.remove(&fx.info_hash).await,
        Err(EngineError::Store(_))
    ));
    assert!(eng.entry(&fx.info_hash).is_some());
    store.fail_writes(false);
    eng.remove(&fx.info_hash).await.unwrap();
    eng.shutdown().await;
    assert!(store.load_all().unwrap().torrents.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_refetches_and_repairs_unusable_stored_metadata() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 14);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let first = Engine::start_with_store(cfg(), store.clone()).await;
    first
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    first.shutdown().await;
    // Corrupt the stored info dictionary (it no longer matches the info hash).
    let rec = store.load_all().unwrap().torrents.remove(0);
    store.save_meta(&rec, b"d4:name3:bade").unwrap();

    let second = Engine::start_with_store(cfg(), store.clone()).await;
    second.restore().await.unwrap();
    // The corrupt copy is not used: the metadata comes from peers (via the stored
    // tracker), the torrent streams, and the store is repaired.
    let t = tokio::time::timeout(Duration::from_secs(10), second.torrent(&fx.info_hash))
        .await
        .expect("loading must finish within the metadata timeout")
        .unwrap();
    let got = read_all(t.open(FileIdx(0), 0).unwrap()).await;
    assert!(got == *fx.data, "bytes differ");
    assert_eq!(
        store.load_info(&fx.info_hash).unwrap().as_deref(),
        Some(&fx.meta_info[..]),
        "stored metadata repaired"
    );
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_gives_up_cleanly_when_metadata_is_unavailable() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 16);
    // A tracker with no peers: nobody can supply the metadata.
    let link_bytes = torrent_file(&fx, &tracker(Vec::new()).await);
    let store = Arc::new(MemStore::default());
    let rec = {
        let eng = Engine::start_with_store(cfg(), store.clone()).await;
        eng.add_link_with_outcome(&Link::Torrent(link_bytes), Default::default())
            .await
            .unwrap();
        eng.shutdown().await;
        store.load_all().unwrap().torrents.remove(0)
    };
    store.save_meta(&rec, b"garbage").unwrap();
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    eng.restore().await.unwrap();
    let r = tokio::time::timeout(Duration::from_secs(10), eng.torrent(&fx.info_hash))
        .await
        .expect("loading must give up within the metadata timeout");
    assert!(r.is_err(), "corrupt metadata must not be used");
    assert!(
        eng.entry(&fx.info_hash).is_some(),
        "the record stays for a later try"
    );
    eng.shutdown().await;
}

#[tokio::test]
async fn it_records_where_a_long_stream_was() {
    let fx = Fixture::new(256 * 1024, &[12 * 1024 * 1024], 15);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    // A short probe of the tail must not count.
    let tail = fx.files[0] - 64 * 1024;
    drop(read_all(t.open(FileIdx(0), tail).unwrap()).await);
    // A long stream: read 6 MiB, then keep it open past the minimum age.
    let mut r = t.open(FileIdx(0), 1024 * 1024).unwrap();
    let mut read = 0u64;
    while read < 6 * 1024 * 1024 {
        read += r.next().await.unwrap().unwrap().len() as u64;
    }
    // The minimum stream age passes on the paused clock.
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(11)).await;
    eng.shutdown().await;
    drop(r);
    let rec = store.load_all().unwrap().torrents.remove(0);
    let resume = rec.resume_of(0).expect("a resume position");
    assert!(
        resume.offset >= 7 * 1024 * 1024 && resume.offset < tail,
        "resume at {} should follow the long stream, not the tail probe",
        resume.offset
    );
}

/// A player's own stream keeps the time it reported however far it reads on
/// (Lampa reports every 2 minutes, and nothing once the TV is off). Another
/// player's, which reports nothing, takes the mark over and finishes the file.
#[tokio::test]
async fn only_another_players_stream_ends_a_reported_time() {
    const MIB: u64 = 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[12 * MIB], 15);
    let link = Link::Torrent(swarm(&fx).await);
    let eng = Engine::start_with_store(cfg(), Arc::new(MemStore::default())).await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let read = async |reader: &mut FileReader, bytes: u64| {
        let mut read = 0;
        while read < bytes {
            read += reader.next().await.unwrap().unwrap().len() as u64;
        }
    };
    // Past the minimum age of a stream, on the paused clock: it is sampled.
    let sampled = async || {
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(13)).await;
        tokio::time::resume();
        eng.record(&fx.info_hash).unwrap()
    };
    let mut first = t.open(FileIdx(0), 0).unwrap();
    read(&mut first, 3 * MIB).await;
    eng.set_resume_time(fx.info_hash, 0, 150_000, Some(600_000))
        .await
        .unwrap();
    read(&mut first, 6 * MIB).await;
    let mark = sampled().await.resume_of(0).unwrap();
    assert_eq!(mark.position_ms, Some(150_000));
    // Where the picture was then, a little behind what the player had read.
    let place = 2 * MIB..3 * MIB;
    assert!(place.contains(&mark.offset), "at {}", mark.offset);
    drop(first);

    let mut second = t.open(FileIdx(0), 3 * MIB).unwrap();
    read(&mut second, 2 * MIB).await;
    // The first player, left paused, repeats its time: no news.
    eng.set_resume_time(fx.info_hash, 0, 150_000, Some(600_000))
        .await
        .unwrap();
    read(&mut second, 7 * MIB).await;
    let record = sampled().await;
    let mark = record.resume_of(0).unwrap();
    assert_eq!((mark.position_ms, mark.offset), (None, 12 * MIB));
    assert!(record.watched_at(0).is_some());
    // Once forgotten, the same time counts again.
    eng.clear_resume(fx.info_hash, 0).await.unwrap();
    eng.set_resume_time(fx.info_hash, 0, 150_000, Some(600_000))
        .await
        .unwrap();
    let mark = eng.record(&fx.info_hash).unwrap().resume_of(0).unwrap();
    assert_eq!(mark.position_ms, Some(150_000));
    drop(second);
    eng.shutdown().await;
}

/// A time from another device or source, with nothing streaming here: Resume
/// buffers neither the last stream's place nor a prebuffer's, but where that
/// time is. While a player streams, it is near that player's own place.
#[tokio::test]
async fn a_time_without_a_stream_does_not_take_an_old_place() {
    const MIB: u64 = 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[16 * MIB], 24);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let mut stream = t.open(FileIdx(0), 4 * MIB).unwrap();
    let mut read = 0;
    while read < 8 * MIB {
        read += stream.next().await.unwrap().unwrap().len() as u64;
    }
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(13)).await;
    tokio::time::resume();
    // Where Resume buffers after a report.
    let report = async |eng: &Engine, ms| {
        eng.set_resume_time(fx.info_hash, 0, ms, Some(600_000))
            .await
            .unwrap();
        let mark = eng.record(&fx.info_hash).unwrap().resume_of(0).unwrap();
        mark.start(16 * MIB).unwrap().bytes
    };
    // Its player reports after it closed.
    let closed = async |t: &seedpipe_engine::TorrentHandle| {
        while !t.stream_statuses().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    drop(stream);
    closed(&t).await;
    // The place of a time by the file's even rate, and how far a player that was
    // at `stream` reads ahead of its picture at most.
    let even = |ms| 16 * MIB * ms / 600_000;
    let near = |stream| stream - even(60_000);
    assert!(even(400_000) > near(12 * MIB));
    assert_eq!(report(&eng, 400_000).await, even(400_000));
    eng.shutdown().await;

    // Started again with what a file keeps: no stream was seen since.
    let mut record = store.load_all().unwrap().torrents.remove(0);
    record.resume[0].seen = 0;
    store.save_record(&record).unwrap();
    let eng = Engine::start_with_store(cfg(), store).await;
    eng.restore().await.unwrap();
    assert_eq!(report(&eng, 400_000).await, even(400_000), "no news");
    // Playing there, it reports again and again.
    for ms in [150_000, 153_000, 165_000] {
        assert_eq!(report(&eng, ms).await, even(ms));
    }
    let t = eng.torrent(&fx.info_hash).await.unwrap();
    t.prebuffer(FileIdx(0), 10 * MIB, 1.0).unwrap();
    assert_eq!(report(&eng, 300_000).await, 8 * MIB, "prebuffer");
    let mut stream = t.open(FileIdx(0), 10 * MIB).unwrap();
    let first = stream.next().await.unwrap().unwrap().len() as u64;
    let place = near(10 * MIB + first);
    assert!(place > even(181_000));
    assert_eq!(report(&eng, 180_000).await, place, "a player");
    // It closed: its last report still goes with its place.
    drop(stream);
    closed(&t).await;
    assert_eq!(report(&eng, 181_000).await, place, "closed");
    eng.shutdown().await;
}

#[tokio::test]
async fn conversion_reads_do_not_replace_the_browser_resume_position() {
    let len = 12 * 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[len], 23);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let (torrent, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    eng.set_resume_time(fx.info_hash, 0, 150_000, Some(600_000))
        .await
        .unwrap();

    let mut conversion = torrent.open_conversion_range(FileIdx(0), 0, len).unwrap();
    let mut bytes = 0;
    while bytes < 6 * 1024 * 1024 {
        bytes += conversion.next().await.unwrap().unwrap().len();
    }
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(torrent.stream_statuses().len(), 1);
    eng.shutdown().await;
    drop(conversion);

    let record = store.load_all().unwrap().torrents.remove(0);
    let resume = record.resume_of(0).expect("browser resume position");
    assert_eq!(resume.position_ms, Some(150_000));
    assert_eq!(resume.offset, 0);
}

/// A player that reports nothing (VLC) leaves only a byte offset: the duration
/// read once from the file's Matroska header, already in memory, turns it into
/// an estimated time, and is kept with the mark.
#[tokio::test]
async fn a_container_duration_turns_the_offset_into_a_time() {
    let len = 12 * 1024 * 1024;
    let data = support::matroska(len, 600_000.0, 17);
    let fx = Fixture::with_data(256 * 1024, &[("movie.mkv".into(), len as u64)], data);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let mut read = 0u64;
    while read < 6 * 1024 * 1024 {
        read += r.next().await.unwrap().unwrap().len() as u64;
    }
    // The minimum stream age passes on the paused clock.
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(13)).await;
    let mark = eng
        .record(&fx.info_hash)
        .unwrap()
        .resume_of(0)
        .expect("a mark");
    assert_eq!(mark.container_duration_ms, Some(600_000));
    assert_eq!((mark.position_ms, mark.duration_ms), (None, None));
    let at = mark.time_ms(len as u64).expect("an estimated time");
    assert_eq!(at, mark.offset * 600_000 / len as u64);
    assert!(at >= 300_000 && mark.time_is_estimated(len as u64), "{at}");
    eng.shutdown().await;
    drop(r);
    let rec = store.load_all().unwrap().torrents.remove(0);
    assert_eq!(
        rec.resume_of(0).unwrap().container_duration_ms,
        Some(600_000),
        "kept"
    );
}

#[tokio::test]
async fn a_finished_file_stays_finished_while_its_stream_drains() {
    let fx = Fixture::new(256 * 1024, &[12 * 1024 * 1024], 16);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let mut r = t.open(FileIdx(0), 1024 * 1024).unwrap();
    let mut read = 0u64;
    while read < 6 * 1024 * 1024 {
        read += r.next().await.unwrap().unwrap().len() as u64;
    }
    // The minimum stream age passes on the paused clock.
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(11)).await;
    // The player reports the end while its connection is still open.
    eng.set_resume_time(fx.info_hash, 0, 3_590_000, Some(3_600_000))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    // Shutdown samples once more; the draining stream must not count.
    eng.shutdown().await;
    drop(r);
    let rec = store.load_all().unwrap().torrents.remove(0);
    assert!(
        rec.resume_of(0).is_none(),
        "a finished file got a mark back"
    );
    assert!(rec.watched_at(0).is_some(), "a finished file is watched");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn edits_publish_after_durable_write_without_replacing_an_open_reader() {
    let fixture = Fixture::new(256 * 1024, &[1024 * 1024], 28);
    let store = Arc::new(MemStore::default());
    let engine = Engine::start_with_store(cfg(), store.clone()).await;
    let handle = engine
        .add_link(&Link::Torrent(swarm(&fixture).await), Default::default())
        .await
        .unwrap();
    let mut reader = handle.open(FileIdx(0), 0).unwrap();
    let first = tokio::time::timeout(Duration::from_secs(10), reader.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(first.len() < fixture.data.len());

    store.fail_writes(true);
    let failed = engine
        .edit_details(fixture.info_hash, |details| {
            details.title = Some("Rejected".into())
        })
        .await;
    assert!(matches!(failed, Err(EngineError::Store(_))));
    assert!(
        engine
            .entry(&fixture.info_hash)
            .unwrap()
            .details()
            .title
            .is_none()
    );
    store.fail_writes(false);
    let entry = engine
        .edit_details(fixture.info_hash, |details| {
            details.title = Some("Edited".into())
        })
        .await
        .unwrap();
    assert_eq!(entry.details().title.as_deref(), Some("Edited"));
    assert_eq!(
        store.load_all().unwrap().torrents[0]
            .details
            .title
            .as_deref(),
        Some("Edited")
    );

    let mut bytes = first.to_vec();
    bytes.extend(read_all(reader).await);
    assert_eq!(bytes, *fixture.data);
    engine.shutdown().await;
}

/// Posters saved with the Lampa account's email lose it when restored, in the
/// store too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restoring_drops_the_email_from_a_saved_poster() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 22);
    let store = Arc::new(MemStore::default());
    let first = Engine::start_with_store(cfg(), store.clone()).await;
    let link = Link::Torrent(torrent_file(&fx, "http://127.0.0.1:1/announce"));
    let details = seedpipe_engine::TorrentDetails {
        poster_url: Some("https://imagetmdb.com/t/p/w500/a.jpg?email=me%40example.test".into()),
        ..Default::default()
    };
    first
        .add_link_with_details(&link, Default::default(), details)
        .await
        .unwrap();
    first.shutdown().await;

    let clean = Some("https://imagetmdb.com/t/p/w500/a.jpg");
    let second = Engine::start_with_store(cfg(), store.clone()).await;
    assert_eq!(second.restore().await.unwrap(), 1);
    let shown = second.entry(&fx.info_hash).unwrap().details();
    assert_eq!(shown.poster_url.as_deref(), clean);
    second.shutdown().await;
    let saved = store.load_all().unwrap().torrents.remove(0);
    assert_eq!(saved.details.poster_url.as_deref(), clean);
}

async fn stored_engine(fx: &Fixture, store: Arc<dyn MetaStore>) -> Engine {
    let eng = Engine::start_with_store(cfg(), store).await;
    let link = Link::Torrent(torrent_file(fx, "http://127.0.0.1:1/announce"));
    eng.add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    eng
}

/// Listing the library shares each record with its file list instead of copying
/// it, and a record already handed out keeps saying what it said.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn listings_share_records_that_later_changes_leave_alone() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 23);
    let store = Arc::new(MemStore::default());
    stored_engine(&fx, store.clone()).await.shutdown().await;
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    assert_eq!(eng.restore().await.unwrap(), 1);
    let listed = || match eng.entries().remove(0) {
        Entry::Stored(rec) => rec,
        Entry::Active(_) => panic!("a listing must not load a torrent"),
    };

    let before = listed();
    assert!(Arc::ptr_eq(&before, &listed()));
    assert!(Arc::ptr_eq(&before, &eng.record(&fx.info_hash).unwrap()));

    eng.set_watched(fx.info_hash, 0, true).await.unwrap();
    eng.edit_details(fx.info_hash, |details| details.title = Some("New".into()))
        .await
        .unwrap();
    assert!(before.watched.is_empty());
    assert_eq!(before.details.title, None);
    let after = listed();
    assert!(after.watched_at(0).is_some());
    assert_eq!(after.details.title.as_deref(), Some("New"));
    assert_eq!(after.files.len(), before.files.len());
    // The store has both changes, not the record as it was when listed.
    let saved = store.load_all().unwrap().torrents.remove(0);
    assert!(saved.watched_at(0).is_some());
    assert_eq!(saved.details.title.as_deref(), Some("New"));
    eng.shutdown().await;
}

fn stored_position(store: &dyn MetaStore) -> Option<u64> {
    let rec = store.load_all().unwrap().torrents.remove(0);
    rec.resume_of(0).and_then(|r| r.position_ms)
}

/// CDX-3: a retry of a resume write that failed must write, even though the
/// value in memory already matches: answering Ok without writing would claim a
/// durability the store never confirmed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_identical_retry_after_a_failed_resume_write_is_durable() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 21);
    let store = Arc::new(MemStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    store.fail_writes(true);
    assert!(matches!(
        eng.set_resume_time(fx.info_hash, 0, 100_000, None).await,
        Err(EngineError::Store(_))
    ));
    store.fail_writes(false);
    eng.set_resume_time(fx.info_hash, 0, 100_000, None)
        .await
        .unwrap();
    assert_eq!(stored_position(store.as_ref()), Some(100_000));
    assert_eq!(eng.pending_records(), 0);
    eng.shutdown().await;
}

/// A store whose next durable record write waits for a signal.
#[derive(Default)]
struct GatedStore {
    inner: MemStore,
    gate: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    entered: tokio::sync::Notify,
    /// Durable record writes finished.
    written: std::sync::atomic::AtomicUsize,
    /// Which of them fails, counted from 1.
    failing: std::sync::atomic::AtomicUsize,
    /// Background saves: each makes the records written before it durable.
    flushed: std::sync::atomic::AtomicUsize,
}

impl GatedStore {
    /// Synced commits so far: durable record writes, and background saves.
    fn commits(&self) -> (usize, usize) {
        let load = |n: &std::sync::atomic::AtomicUsize| n.load(std::sync::atomic::Ordering::SeqCst);
        (load(&self.written), load(&self.flushed))
    }
}

impl MetaStore for GatedStore {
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
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            self.entered.notify_one();
            let _ = gate.recv();
        }
        let order = std::sync::atomic::Ordering::SeqCst;
        if self.written.fetch_add(1, order) + 1 == self.failing.load(order) {
            return Err(StoreError("disk full".into()));
        }
        self.inner.save_record_durable(r)
    }
    fn remove(&self, ih: &Id20) -> Result<(), StoreError> {
        self.inner.remove(ih)
    }
    fn get_values(&self, keys: &[&str]) -> Result<Vec<Option<Vec<u8>>>, StoreError> {
        self.inner.get_values(keys)
    }
    fn put_values(&self, values: &[(&str, &[u8])]) -> Result<(), StoreError> {
        self.inner.put_values(values)
    }
    fn flush(&self) -> Result<(), StoreError> {
        self.flushed
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.flush()
    }
}

/// Routers and TV boxes keep the store on flash. A player that reports as it
/// plays (the web player, every 12 s) is saved at its first report, then every
/// 15 minutes, and once more soon after it stops.
#[tokio::test]
async fn a_player_that_reports_as_it_plays_is_saved_rarely() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 25);
    let store = Arc::new(GatedStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    tokio::time::pause();
    let hour = Some(4 * 3_600_000);
    let mut at = 0;
    for _ in 0..300 {
        at += 12_000;
        eng.set_resume_time(fx.info_hash, 0, at, hour)
            .await
            .unwrap();
        if at == 12_000 {
            assert_eq!(stored_position(store.as_ref()), Some(at), "the first");
        }
        tokio::time::sleep(Duration::from_secs(12)).await;
    }
    let (written, flushed) = store.commits();
    assert_eq!(written, 1, "only the first report is written at once");
    assert!((3..=4).contains(&flushed), "{flushed} saves in an hour");
    let kept = eng.record(&fx.info_hash).unwrap().resume_of(0).unwrap();
    assert_eq!(kept.position_ms, Some(at), "known at once");

    tokio::time::sleep(Duration::from_secs(61)).await;
    assert_eq!(stored_position(store.as_ref()), Some(at), "it stopped");
    assert_eq!(eng.pending_records(), 0);
    let stopped = store.commits();
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(store.commits(), stopped, "nothing to save while idle");
    // One that reports only when it stops is saved at once, every time.
    eng.set_resume_time(fx.info_hash, 0, 60_000, hour)
        .await
        .unwrap();
    assert_eq!(stored_position(store.as_ref()), Some(60_000));
    eng.shutdown().await;
}

/// `save_every` sets how often a moving position is saved; without one nothing
/// of what playback leaves is written until the engine shuts down.
#[tokio::test]
async fn the_save_period_can_be_changed_or_left_to_the_shutdown() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024, 1024 * 1024], 28);
    let start = async |save_every| {
        let store = Arc::new(GatedStore::default());
        let cfg = EngineConfig {
            save_every,
            ..cfg()
        };
        let eng = Engine::start_with_store(cfg, store.clone()).await;
        let link = Link::Torrent(torrent_file(&fx, "http://127.0.0.1:1/announce"));
        eng.add_link_with_outcome(&link, Default::default())
            .await
            .unwrap();
        (eng, store)
    };
    let play = async |eng: &Engine| {
        for n in 1..=50 {
            eng.set_resume_time(fx.info_hash, 0, n * 12_000, Some(7_200_000))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(12)).await;
        }
    };
    let minute = Some(Duration::from_secs(60));
    let ((often, often_store), (never, store)) = (start(minute).await, start(None).await);
    tokio::time::pause();
    play(&often).await;
    let (_, flushed) = often_store.commits();
    assert!((6..=10).contains(&flushed), "{flushed} saves in 10 minutes");
    often.shutdown().await;

    play(&never).await;
    never.set_watched(fx.info_hash, 1, true).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2 * 3600)).await;
    assert_eq!(store.commits(), (0, 0));
    assert_eq!(stored_position(store.as_ref()), None);
    let kept = never.record(&fx.info_hash).unwrap();
    assert_eq!(kept.resume_of(0).unwrap().position_ms, Some(600_000));
    never.shutdown().await;
    assert_eq!(store.commits(), (0, 1), "one save");
    let saved = store.load_all().unwrap().torrents.remove(0);
    assert_eq!(saved.resume_of(0).unwrap().position_ms, Some(600_000));
    assert!(saved.watched_at(1).is_some());
}

/// Two people watching different files of one torrent are saved as rarely as
/// one, and a file whose player stopped is saved although the other plays on.
#[tokio::test]
async fn each_file_of_a_torrent_is_saved_on_its_own() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024, 1024 * 1024], 29);
    let store = Arc::new(GatedStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    tokio::time::pause();
    let mut at = 0;
    let report = async |file, at| {
        let hours = Some(4 * 3_600_000);
        let saved = eng.set_resume_time(fx.info_hash, file, at, hours).await;
        saved.unwrap();
    };
    for _ in 0..300 {
        at += 12_000;
        report(0, at).await;
        report(1, at).await;
        tokio::time::sleep(Duration::from_secs(12)).await;
    }
    let (written, flushed) = store.commits();
    assert_eq!(written, 2, "the first report of each");
    assert!((3..=5).contains(&flushed), "{flushed} saves in an hour");

    report(0, at + 1000).await;
    for n in 1..=6 {
        report(1, at + n * 12_000).await;
        tokio::time::sleep(Duration::from_secs(12)).await;
    }
    assert_eq!(stored_position(store.as_ref()), Some(at + 1000));
    assert_eq!(store.commits().0, 2);
    eng.shutdown().await;
}

/// A write that ends well does not vouch for the one that began behind it: when
/// that fails, its retry is written, though it changes nothing in memory.
#[tokio::test]
async fn a_failed_write_behind_a_good_one_is_not_forgotten() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024, 1024 * 1024], 30);
    let store = Arc::new(GatedStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    let ih = fx.info_hash;
    let (release, gate) = std::sync::mpsc::channel();
    *store.gate.lock().unwrap() = Some(gate);
    store.failing.store(2, std::sync::atomic::Ordering::SeqCst);
    let spawn = |file| {
        let eng = eng.clone();
        tokio::spawn(async move { eng.set_watched(ih, file, true).await })
    };
    let older = spawn(0);
    store.entered.notified().await;
    let newer = spawn(1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    release.send(()).unwrap();
    older.await.unwrap().unwrap();
    assert!(matches!(newer.await.unwrap(), Err(EngineError::Store(_))));
    eng.set_watched(ih, 1, true).await.unwrap();
    let saved = store.load_all().unwrap().torrents.remove(0);
    assert!(saved.watched_at(1).is_some(), "the retry is in the store");
    eng.shutdown().await;
}

/// The HTTP server still finishes its last requests while the engine shuts
/// down: what they report is saved, as nothing saves it later.
#[tokio::test]
async fn a_report_during_the_shutdown_is_saved() {
    for save_every in [EngineConfig::default().save_every, None] {
        let fx = Fixture::new(64 * 1024, &[1024 * 1024, 1024 * 1024], 31);
        let store = Arc::new(MemStore::default());
        let cfg = EngineConfig {
            save_every,
            ..cfg()
        };
        let eng = Engine::start_with_store(cfg, store.clone()).await;
        let link = Link::Torrent(torrent_file(&fx, "http://127.0.0.1:1/announce"));
        let added = eng.add_link_with_outcome(&link, Default::default()).await;
        added.unwrap();
        let report = async |at| {
            let saved = eng.set_resume_time(fx.info_hash, 0, at, Some(7_200_000));
            saved.await.unwrap();
        };
        report(10_000).await;
        eng.shutdown().await;
        report(22_000).await;
        eng.set_watched(fx.info_hash, 1, true).await.unwrap();
        assert_eq!(stored_position(store.as_ref()), Some(22_000));
        let saved = store.load_all().unwrap().torrents.remove(0);
        assert!(saved.watched_at(1).is_some());
    }
}

/// A player that reports as it plays still learns that nothing is saved, and
/// its reports are written again as soon as the store works.
#[tokio::test]
async fn reports_fail_while_the_store_does() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 26);
    let store = Arc::new(MemStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    tokio::time::pause();
    let report = async |ms| eng.set_resume_time(fx.info_hash, 0, ms, None).await;
    report(10_000).await.unwrap();
    store.fail_writes(true);
    report(22_000).await.unwrap();
    // The background save fails; from then on each report tries for itself.
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert!(matches!(report(34_000).await, Err(EngineError::Store(_))));
    assert!(matches!(report(34_000).await, Err(EngineError::Store(_))));
    store.fail_writes(false);
    report(34_000).await.unwrap();
    assert_eq!(stored_position(store.as_ref()), Some(34_000));
    // Back to normal: later ones wait.
    report(46_000).await.unwrap();
    assert_eq!(stored_position(store.as_ref()), Some(34_000));
    eng.shutdown().await;
    assert_eq!(stored_position(store.as_ref()), Some(46_000), "shut down");
}

/// The warnings and errors of this thread, which runs a whole `#[tokio::test]`.
#[derive(Clone, Default)]
struct Warnings(Arc<std::sync::Mutex<Vec<String>>>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, meta: &tracing::Metadata<'_>) -> bool {
        *meta.level() <= tracing::Level::WARN && meta.target() == "seedpipe_engine::persist"
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::Id {
        tracing::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::Id, _: &tracing::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        struct Line(String);
        impl tracing::field::Visit for Line {
            fn record_debug(&mut self, field: &tracing::field::Field, v: &dyn std::fmt::Debug) {
                self.0 += &format!(" {field}={v:?}");
            }
        }
        let mut line = Line(event.metadata().level().to_string());
        event.record(&mut line);
        self.0.lock().unwrap().push(line.0);
    }
    fn enter(&self, _: &tracing::Id) {}
    fn exit(&self, _: &tracing::Id) {}
}

/// A full disk fails every write for hours: the log has an error as it begins
/// and a line when it is over, not one for each. The next time is told again.
#[tokio::test]
async fn a_failing_store_is_logged_once_and_when_it_is_over() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 31);
    let store = Arc::new(MemStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    let warnings = Warnings::default();
    let _log = tracing::subscriber::set_default(warnings.clone());
    let lines = || std::mem::take(&mut *warnings.0.lock().unwrap());
    tokio::time::pause();
    let report = async |ms| eng.set_resume_time(fx.info_hash, 0, ms, None).await;
    store.fail_writes(true);
    for minute in 1..=60 {
        let _ = report(minute * 10_000).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
    let first = lines();
    assert_eq!(first.len(), 1, "{first:#?}");
    assert!(
        first[0].starts_with("ERROR message=cannot save torrents; will retry"),
        "{first:?}"
    );
    // What is pending is written once there is room, and then nothing is.
    store.fail_writes(false);
    tokio::time::sleep(Duration::from_secs(11 * 60)).await;
    let over = lines();
    assert_eq!(over.len(), 1, "{over:#?}");
    assert!(
        over[0].starts_with("WARN message=torrents are saved again failed_s=35"),
        "{over:?}"
    );
    store.fail_writes(true);
    let _ = report(620_000).await;
    let next = lines();
    assert_eq!(next.len(), 1, "{next:#?}");
    assert!(next[0].starts_with("ERROR"), "{next:?}");
    store.fail_writes(false);
    eng.shutdown().await;
}

/// A stream's position is not written while it moves, but soon after its player
/// closes it, or after a longer pause.
#[tokio::test]
async fn a_streams_position_is_saved_once_it_stops() {
    const MIB: u64 = 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[16 * MIB], 27);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let read = async |reader: &mut FileReader, bytes: u64| {
        let mut read = 0;
        while read < bytes {
            read += reader.next().await.unwrap().unwrap().len() as u64;
        }
    };
    let pass = async |secs| {
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(secs)).await;
        tokio::time::resume();
    };
    let saved = || {
        let record = store.load_all().unwrap().torrents.remove(0);
        record.resume_of(0).map(|mark| mark.offset)
    };
    let mut stream = t.open(FileIdx(0), 0).unwrap();
    read(&mut stream, 5 * MIB).await;
    pass(62).await;
    let sampled = eng.record(&fx.info_hash).unwrap().resume_of(0).unwrap();
    assert!(sampled.offset >= 5 * MIB, "in memory");
    assert_eq!(saved(), None, "it may play on");
    pass(100).await;
    assert_eq!(saved(), Some(sampled.offset), "paused");

    read(&mut stream, 2 * MIB).await;
    pass(3).await;
    drop(stream);
    pass(8).await;
    assert_eq!(saved(), Some(sampled.offset), "soon after a save");
    pass(54).await;
    let moved = saved().unwrap();
    assert!(moved >= sampled.offset + 2 * MIB, "closed at {moved}");
    assert_eq!(eng.pending_records(), 0);

    // With no save in the last two minutes, it is saved seconds after it closes:
    // the device may be switched off next.
    pass(120).await;
    let mut stream = t.open(FileIdx(0), 8 * MIB).unwrap();
    read(&mut stream, 5 * MIB).await;
    pass(12).await;
    assert_eq!(saved(), Some(moved), "it plays");
    drop(stream);
    pass(8).await;
    let closed = saved().unwrap();
    assert!(closed >= 13 * MIB, "closed at {closed}");
    eng.shutdown().await;
}

/// Without a save period not even the end of a film is written.
#[tokio::test]
async fn without_a_save_period_closing_a_stream_saves_nothing() {
    const MIB: u64 = 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[16 * MIB], 33);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(GatedStore::default());
    let config = EngineConfig {
        save_every: None,
        ..cfg()
    };
    let eng = Engine::start_with_store(config, store.clone()).await;
    let added = eng.add_link_with_outcome(&link, Default::default()).await;
    let mut stream = added.unwrap().0.open(FileIdx(0), 0).unwrap();
    let mut read = 0;
    while read < 5 * MIB {
        read += stream.next().await.unwrap().unwrap().len() as u64;
    }
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(14)).await;
    drop(stream);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(eng.pending_records(), 1, "in memory");
    assert_eq!(store.commits(), (0, 0));
    tokio::time::resume();
    eng.shutdown().await;
}

/// A position that jumped is saved within half a minute, also while a player
/// reports as it plays: Lampa takes the server's position over its own when that
/// is ahead, as an older save would be after a rewind and a power cut. The way
/// back is a jump too, or the store would stay behind until the next save.
#[tokio::test]
async fn a_jump_is_saved_early() {
    const MIN: u64 = 60_000;
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 29);
    let store = Arc::new(GatedStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    tokio::time::pause();
    // Play from there, with a report every 12 s; where the store has it then.
    let play = async |from: u64, secs: u64| {
        for at in (0..secs).step_by(12) {
            eng.set_resume_time(fx.info_hash, 0, from + at * 1000, Some(120 * MIN))
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(12)).await;
        }
        stored_position(store.as_ref()).unwrap() / MIN
    };
    assert_eq!(play(60 * MIN, 180).await, 60, "the first report");
    assert_eq!(play(59 * MIN + 30_000, 60).await, 60, "a little back");
    assert_eq!(play(58 * MIN, 48).await, 58, "a rewind");
    assert_eq!(play(90 * MIN, 60).await, 58, "forward, soon after a save");
    assert!(play(91 * MIN, 96).await >= 91, "forward");
    let commits = store.commits();
    play(93 * MIN, 300).await;
    play(100 * MIN, 300).await;
    assert_eq!(store.commits(), commits, "it plays on, and a little ahead");
    // Watched to the end, which leaves no mark in the store to compare with.
    let end = eng.set_resume_time(fx.info_hash, 0, 120 * MIN, Some(120 * MIN));
    end.await.unwrap();
    assert_eq!(stored_position(store.as_ref()), None);
    assert!(play(40 * MIN, 180).await >= 40, "again, from the middle");
    eng.shutdown().await;
}

/// A film paused on two devices stands still, although their streams are at
/// different places: it is saved once, and not again all night.
#[tokio::test]
async fn two_paused_streams_of_a_file_are_saved_once() {
    const MIB: u64 = 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[16 * MIB], 32);
    let link = Link::Torrent(swarm(&fx).await);
    let store = Arc::new(GatedStore::default());
    let eng = Engine::start_with_store(cfg(), store.clone()).await;
    let added = eng.add_link_with_outcome(&link, Default::default()).await;
    let (t, _) = added.unwrap();
    let mut streams = Vec::new();
    for from in [0, 8 * MIB] {
        let mut stream = t.open(FileIdx(0), from).unwrap();
        let mut read = 0;
        while read < 5 * MIB {
            read += stream.next().await.unwrap().unwrap().len() as u64;
        }
        streams.push(stream);
    }
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(170)).await;
    assert_eq!(eng.pending_records(), 0, "paused");
    let paused = store.commits();
    assert_eq!(paused, (0, 1));
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(store.commits(), paused, "nothing moved");
    tokio::time::resume();
    drop(streams);
    eng.shutdown().await;
}

/// A film left paused on one device keeps its stream for hours. Watched further
/// on another, it goes on from there, whether that player tells the time or not;
/// and once the first one plays on, its place counts again.
#[tokio::test]
async fn a_long_paused_stream_leaves_the_mark_to_other_viewers() {
    const MIB: u64 = 1024 * 1024;
    let fx = Fixture::new(256 * 1024, &[64 * MIB], 33);
    let link = Link::Torrent(swarm(&fx).await);
    let eng = Engine::start_with_store(cfg(), Arc::new(MemStore::default())).await;
    let added = eng.add_link_with_outcome(&link, Default::default()).await;
    let (t, _) = added.unwrap();
    let play = async |stream: &mut seedpipe_engine::FileReader, bytes: u64| {
        let mut read = 0;
        while read < bytes {
            read += stream.next().await.unwrap().unwrap().len() as u64;
        }
        read
    };
    // Idle time, with the clock moved on.
    let pass = async |secs: u64| {
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(secs)).await;
        tokio::time::resume();
    };
    let mark = || {
        let record = eng.record(&fx.info_hash).unwrap();
        let mark = record.resume_of(0).unwrap();
        (mark.position_ms, mark.offset)
    };
    let mut tv = t.open(FileIdx(0), 0).unwrap();
    let mut tv_at = play(&mut tv, 5 * MIB).await;
    pass(3600).await;
    assert_eq!(mark(), (None, tv_at));

    let mut phone = t.open(FileIdx(0), 16 * MIB).unwrap();
    let phone_at = 16 * MIB + play(&mut phone, 5 * MIB).await;
    pass(15).await;
    drop(phone);
    pass(3600).await;
    assert_eq!(mark(), (None, phone_at), "the TV is still paused");

    tv_at += play(&mut tv, 5 * MIB).await;
    pass(15).await;
    assert_eq!(mark(), (None, tv_at), "it plays on");
    pass(3600).await;

    // Another player tells the time. The TV plays on, past what is read ahead of a picture.
    let told = eng.set_resume_time(fx.info_hash, 0, 1_800_000, Some(3_600_000));
    told.await.unwrap();
    pass(15).await;
    assert_eq!(mark().0, Some(1_800_000));
    tv_at += play(&mut tv, 5 * MIB).await;
    pass(15).await;
    assert_eq!(mark(), (None, tv_at), "it plays on");
    pass(3600).await;

    // Forgotten, and not brought back by the TV before it plays on.
    eng.clear_resume(fx.info_hash, 0).await.unwrap();
    pass(15).await;
    assert!(eng.record(&fx.info_hash).unwrap().resume_of(0).is_none());
    tv_at += play(&mut tv, 5 * MIB).await;
    pass(15).await;
    assert_eq!(mark(), (None, tv_at), "it plays on");
    eng.shutdown().await;
}

/// CDX-3: a caller that goes away while its resume write is in the store must
/// not let that older write land after a newer one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_resume_write_does_not_overwrite_a_newer_one() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 22);
    let store = Arc::new(GatedStore::default());
    let eng = stored_engine(&fx, store.clone()).await;
    let (release, gate) = std::sync::mpsc::channel();
    *store.gate.lock().unwrap() = Some(gate);
    {
        // The client disconnects while the older write is in the store.
        let entered = store.entered.notified();
        let older = eng.set_resume_time(fx.info_hash, 0, 100_000, None);
        tokio::select! {
            r = older => panic!("the gated write finished: {r:?}"),
            () = entered => {}
        }
    }
    let newer = tokio::spawn({
        let eng = eng.clone();
        let ih = fx.info_hash;
        async move { eng.set_resume_time(ih, 0, 200_000, None).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    release.send(()).unwrap();
    newer.await.unwrap().unwrap();
    // Let the orphaned older write land, wherever it is ordered.
    tokio::time::timeout(Duration::from_secs(5), async {
        while store.written.load(std::sync::atomic::Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(stored_position(store.as_ref()), Some(200_000));
    let kept = eng.record(&fx.info_hash).unwrap().resume_of(0).unwrap();
    assert_eq!(kept.position_ms, Some(200_000));
    eng.shutdown().await;
}

/// Wait up to `secs` for `done`.
async fn eventually(what: &str, secs: u64, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(secs), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

/// CDX-6: a loaded torrent asleep with no stream for `idle_unload` goes back to
/// its stored record, which frees its actor, scheduler, piece table, peers and
/// metadata, and its next use loads it again. A paused player's open stream keeps
/// it loaded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_torrent_unloads_to_its_record_and_loads_again() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024 + 5], 31);
    let link = Link::Torrent(swarm(&fx).await);
    let eng = Engine::start_with_store(
        EngineConfig {
            pause_after: Duration::from_millis(200),
            sleep_after: Duration::from_millis(100),
            // A paused reader keeps the torrent warm this long before it sleeps.
            keep_warm: Duration::from_millis(100),
            idle_unload: Some(Duration::from_millis(100)),
            ..cfg()
        },
        Arc::new(MemStore::default()),
    )
    .await;
    let (t, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let got = read_all(t.open(FileIdx(0), 0).unwrap()).await;
    assert!(got == fx.data[..], "bytes differ");

    // A stream left open by a paused player: asleep, but still in use.
    let mut paused = t.open(FileIdx(0), 0).unwrap();
    paused.next().await.unwrap().unwrap();
    eventually("the torrent never slept", 10, || t.status().asleep).await;
    tokio::time::sleep(Duration::from_millis(4500)).await;
    assert!(
        eng.get(&fx.info_hash).is_some(),
        "unloaded under an open stream"
    );
    drop(paused);

    let meta = Arc::downgrade(t.meta());
    let geometry = Arc::downgrade(&t.meta().geometry);
    drop(t);
    eventually("the idle torrent stayed loaded", 15, || {
        eng.get(&fx.info_hash).is_none()
    })
    .await;
    assert!(matches!(eng.entry(&fx.info_hash), Some(Entry::Stored(_))));
    // Whatever held the metadata or the piece geometry is gone: the actor and
    // its scheduler and piece table, the connector, the peer sessions.
    eventually("the torrent's memory was not freed", 10, || {
        meta.upgrade().is_none() && geometry.upgrade().is_none()
    })
    .await;

    let t = eng.torrent(&fx.info_hash).await.unwrap();
    let got = read_all(t.open(FileIdx(0), 0).unwrap()).await;
    assert!(got == fx.data[..], "bytes differ after reload");
    eng.shutdown().await;
}

/// A stream that got its handle just before an idle unload took the torrent is
/// refused by that stale handle, and `reload` loads the torrent again so the
/// stream still opens (CDX-6: the next stream reloads transparently).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_racing_an_idle_unload_reloads() {
    let fx = Fixture::new(64 * 1024, &[512 * 1024], 32);
    let link = Link::Torrent(swarm(&fx).await);
    let eng = Engine::start_with_store(
        EngineConfig {
            pause_after: Duration::from_millis(200),
            sleep_after: Duration::from_millis(100),
            idle_unload: Some(Duration::from_millis(100)),
            ..cfg()
        },
        Arc::new(MemStore::default()),
    )
    .await;
    let (stale, _) = eng
        .add_link_with_outcome(&link, Default::default())
        .await
        .unwrap();
    let running = eng.reload(&stale).await.unwrap();
    assert!(
        Arc::ptr_eq(running.meta(), stale.meta()),
        "reloaded while running"
    );
    drop(running);
    eventually("the idle torrent stayed loaded", 15, || {
        eng.get(&fx.info_hash).is_none()
    })
    .await;
    assert!(matches!(
        stale.open(FileIdx(0), 0),
        Err(EngineError::ShuttingDown)
    ));
    let t = eng.reload(&stale).await.unwrap();
    let got = read_all(t.open(FileIdx(0), 0).unwrap()).await;
    assert!(got == fx.data[..], "bytes differ after reload");
    eng.shutdown().await;
}

/// A temporary torrent plays like any other but is never stored, and it is
/// removed once idle for `temporary_linger`; an open stream keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_temporary_torrent_is_not_stored_and_goes_once_idle() {
    let fx = Fixture::new(64 * 1024, &[512 * 1024 + 3], 41);
    let link = Link::Torrent(swarm(&fx).await);
    let eng = Engine::start_with_store(
        EngineConfig {
            sleep_after: Duration::from_millis(100),
            temporary_linger: Duration::from_millis(100),
            ..cfg()
        },
        Arc::new(MemStore::default()),
    )
    .await;
    let temporary = seedpipe_engine::AddOptions {
        temporary: true,
        ..Default::default()
    };
    let (t, created) = eng
        .add_link_with_details(&link, temporary, Default::default())
        .await
        .unwrap();
    assert!(created && t.is_temporary());
    assert_eq!(eng.stored_count(), 0);
    assert_eq!(eng.persisted(&fx.info_hash), None);
    assert!(matches!(
        eng.set_resume_time(fx.info_hash, 0, 1000, None).await,
        Err(EngineError::Temporary)
    ));

    let mut open = t.open(FileIdx(0), 0).unwrap();
    open.next().await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(
        eng.get(&fx.info_hash).is_some(),
        "removed under an open stream"
    );
    drop(open);
    drop(t);
    eventually("the idle temporary torrent stayed", 15, || {
        eng.entry(&fx.info_hash).is_none()
    })
    .await;
    assert_eq!(eng.stored_count(), 0);
    eng.shutdown().await;
}

/// A player paused for long may have closed its connection, and its torrent is
/// gone: by its link the film goes on, still temporary. Not one the user
/// removed, and not one nobody played.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_temporary_torrent_comes_back_for_its_player() {
    let fx = Fixture::new(64 * 1024, &[512 * 1024 + 3], 43);
    let link = Link::Torrent(swarm(&fx).await);
    let other = Fixture::new(64 * 1024, &[256 * 1024], 44);
    let other_link = Link::Torrent(swarm(&other).await);
    let eng = Engine::start_with_store(
        EngineConfig {
            sleep_after: Duration::from_millis(100),
            temporary_linger: Duration::from_millis(100),
            ..cfg()
        },
        Arc::new(MemStore::default()),
    )
    .await;
    let details = seedpipe_engine::TorrentDetails {
        title: Some("The film".into()),
        ..Default::default()
    };
    for (link, details) in [(&link, details.clone()), (&other_link, Default::default())] {
        let temporary = seedpipe_engine::AddOptions {
            temporary: true,
            ..Default::default()
        };
        eng.add_link_with_details(link, temporary, details)
            .await
            .unwrap();
    }
    let t = eng.get(&fx.info_hash).unwrap();
    let first = t.open(FileIdx(0), 0).unwrap().next().await.unwrap();
    assert_eq!(first.unwrap()[..], fx.data[..64 * 1024]);
    drop(t);
    let gone = async |ih| eventually("still there", 15, || eng.entry(ih).is_none()).await;
    gone(&fx.info_hash).await;
    gone(&other.info_hash).await;
    assert!(matches!(
        eng.torrent(&fx.info_hash).await,
        Err(EngineError::NotFound)
    ));
    assert!(matches!(
        eng.torrent_to_play(&other.info_hash).await,
        Err(EngineError::NotFound)
    ));

    // A player may ask twice at once: both get the same torrent.
    let (a, b) = tokio::join!(
        eng.torrent_to_play(&fx.info_hash),
        eng.torrent_to_play(&fx.info_hash)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert!(a.is_temporary() && b.is_temporary());
    assert_eq!(eng.entry(&fx.info_hash).unwrap().details(), details);
    assert_eq!(eng.stored_count(), 0);
    let rest = read_all(a.open(FileIdx(0), 64 * 1024).unwrap()).await;
    assert!(rest == fx.data[64 * 1024..], "the rest of the film");
    drop((a, b));

    // It goes again, and comes back again, until it is removed.
    gone(&fx.info_hash).await;
    eng.torrent_to_play(&fx.info_hash).await.unwrap();
    eng.remove(&fx.info_hash).await.unwrap();
    assert!(matches!(
        eng.torrent_to_play(&fx.info_hash).await,
        Err(EngineError::NotFound)
    ));
    eng.shutdown().await;
}

/// An add without the flag keeps a temporary torrent: it is stored from then
/// on and stays when idle. A temporary add leaves a kept torrent kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ordinary_add_keeps_a_temporary_torrent() {
    let fx = Fixture::new(64 * 1024, &[256 * 1024], 42);
    let link = Link::Torrent(swarm(&fx).await);
    let eng = Engine::start_with_store(
        EngineConfig {
            sleep_after: Duration::from_millis(100),
            temporary_linger: Duration::from_millis(100),
            ..cfg()
        },
        Arc::new(MemStore::default()),
    )
    .await;
    let temporary = || seedpipe_engine::AddOptions {
        temporary: true,
        ..Default::default()
    };
    let (t, _) = eng
        .add_link_with_details(&link, temporary(), Default::default())
        .await
        .unwrap();
    assert!(t.is_temporary());
    let (kept, created) = eng
        .add_link_with_details(&link, Default::default(), Default::default())
        .await
        .unwrap();
    assert!(!created && !kept.is_temporary());
    assert_eq!(eng.persisted(&fx.info_hash), Some(true));

    let (again, _) = eng
        .add_link_with_details(&link, temporary(), Default::default())
        .await
        .unwrap();
    assert!(!again.is_temporary());
    drop((t, kept, again));
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(
        eng.entry(&fx.info_hash).is_some(),
        "a kept torrent was removed"
    );
    eng.shutdown().await;
}
