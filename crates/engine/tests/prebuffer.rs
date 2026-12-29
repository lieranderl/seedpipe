//! Prebuffer sessions and playback health against loopback seeders (DESIGN §9).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use futures::StreamExt;
use seedpipe_engine::{
    AddOptions, BufferAsk, Engine, EngineConfig, FileReader, Link, MemStore, PrebufferStatus,
    StreamHealth, TorrentHandle, WarmFrom, WarmSession,
};
use seedpipe_types::{FileIdx, PieceIdx};
use support::{Faults, Fixture, film, late_seeder, pattern, paused_seeder, seeder};

const MIB: u64 = 1 << 20;

async fn engine(lease: Duration) -> Engine {
    Engine::start(config(lease)).await
}

fn config(lease: Duration) -> EngineConfig {
    EngineConfig {
        cache_bytes: 64 << 20,
        hash_threads: Some(2),
        dht: false,
        listen: None,
        upnp: false,
        // Short, so a reader nobody polls would be paused during the test if the
        // engine treated a prebuffer like an idle player.
        pause_after: Duration::from_millis(300),
        prebuffer_lease: lease,
        ..EngineConfig::default()
    }
}

async fn add(eng: &Engine, fx: &Fixture) -> TorrentHandle {
    let peers = vec![
        seeder(fx, Faults::default()).await,
        seeder(fx, Faults::default()).await,
    ];
    eng.add(
        fx.meta(),
        AddOptions {
            peers,
            ..AddOptions::default()
        },
    )
    .unwrap()
}

async fn wait_for<T>(what: &str, secs: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < until, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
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

fn prebuffers(t: &TorrentHandle) -> usize {
    t.stream_statuses().iter().filter(|s| s.prebuffer).count()
}

/// A WebM head that says the media lasts `secs`, padded with pattern bytes.
fn webm(len: usize, secs: f64) -> Vec<u8> {
    let mut v = vec![0x1A, 0x45, 0xDF, 0xA3, 0x87, 0x42, 0x82, 0x84];
    v.extend_from_slice(b"webm");
    v.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0xFF]); // Segment, unknown size
    v.extend_from_slice(&[0x15, 0x49, 0xA9, 0x66, 0x8B, 0x44, 0x89, 0x88]); // Info, Duration
    v.extend_from_slice(&(secs * 1000.0).to_be_bytes());
    v.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75, 0xFF]); // Cluster
    let pad = pattern(len - v.len(), 3);
    v.extend(pad);
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prebuffer_fills_its_target_and_its_lease_expires() {
    let len = 40 * MIB;
    let fx = Fixture::new(256 * 1024, &[len], 7);
    let eng = engine(Duration::from_secs(2)).await;
    let (first_peer, first_gate) = late_seeder(&fx).await;
    let (second_peer, second_gate) = late_seeder(&fx).await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![first_peer, second_peer],
                ..AddOptions::default()
            },
        )
        .unwrap();

    let first = t.prebuffer(FileIdx(0), 0, 10.0).unwrap();
    assert_eq!(first.start, 0);
    assert!(!first.ready, "nothing is cached yet: {first:?}");
    assert!(first.target_bytes >= MIB && first.ready_bytes < first.target_bytes);
    assert_eq!(first.health, StreamHealth::Unknown);
    // Idempotent: one session per file.
    t.prebuffer(FileIdx(0), 0, 10.0).unwrap();
    assert_eq!(prebuffers(&t), 1);

    // Let the seeders serve only after checking the empty-cache state.
    first_gate.notify_one();
    second_gate.notify_one();
    let mut seen = vec![first.ready_bytes];
    let done: PrebufferStatus = wait_for("the prebuffer target", 20, || {
        let s = t.prebuffer_status(FileIdx(0)).unwrap();
        seen.push(s.ready_bytes);
        s.ready.then_some(s)
    })
    .await;
    assert_eq!(done.ready_bytes, done.target_bytes);
    assert!(
        seen.windows(2).all(|w| w[0] <= w[1]),
        "ready bytes only grow"
    );
    // Unknown media rate: 10 s at 1 MB/s, within the protected readahead.
    assert!(done.target_bytes <= 10_000_000, "{done:?}");
    assert_eq!(done.eta, None);

    // Never paused although nothing reads it; it stays listed as a prebuffer.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let st = t.status();
    let pb: Vec<_> = st.streams.iter().filter(|s| s.prebuffer).collect();
    assert_eq!(pb.len(), 1);
    assert!(!pb[0].paused, "a prebuffer is not an idle player");
    assert_eq!(pb[0].served, 0);
    assert_eq!(
        t.counters()
            .readers_paused
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    let ready = t.prebuffer_status(FileIdx(0)).unwrap();
    assert!(ready.ready, "still warm: {ready:?}");

    // No calls for the lease (2 s): the session ends.
    wait_for("the lease to expire", 10, || {
        (prebuffers(&t) == 0).then_some(())
    })
    .await;
    assert!(t.prebuffer_status(FileIdx(0)).is_none());
    assert_eq!(t.status().health, StreamHealth::Unknown);

    // Bad requests.
    assert!(t.prebuffer(FileIdx(1), 0, 10.0).is_err());
    assert!(t.prebuffer(FileIdx(0), len, 10.0).is_err());
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn player_takes_over_a_prebuffer() {
    let fx = Fixture::new(256 * 1024, &[24 * MIB, 24 * MIB], 11);
    let eng = engine(Duration::from_secs(60)).await;
    let t = add(&eng, &fx).await;

    // A player starting inside the warm range ends the session at once.
    t.prebuffer(FileIdx(0), MIB, 5.0).unwrap();
    wait_for("prebuffer", 20, || {
        t.prebuffer_status(FileIdx(0))
            .and_then(|s| s.ready.then_some(()))
    })
    .await;
    let player = t.open(FileIdx(0), MIB).unwrap();
    wait_for("the handoff", 3, || {
        t.prebuffer_status(FileIdx(0)).is_none().then_some(())
    })
    .await;
    let streams = t.stream_statuses();
    assert_eq!(streams.len(), 1);
    assert!(!streams[0].prebuffer);
    let got = read_all(player).await;
    assert!(
        got[..] == fx.data[MIB as usize..24 * MIB as usize],
        "bytes differ"
    );

    // A player elsewhere in the file (a tail probe) ends it a few seconds later.
    let base = fx.file_offset(1) as usize;
    t.prebuffer(FileIdx(1), 0, 5.0).unwrap();
    let tail = t.open(FileIdx(1), 23 * MIB).unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        t.prebuffer_status(FileIdx(1)).is_some(),
        "an unrelated read does not end the session at once"
    );
    let got = read_all(tail).await;
    assert!(got[..] == fx.data[base + 23 * MIB as usize..base + 24 * MIB as usize]);
    // Status polls keep the lease, but not past the handoff deadline.
    wait_for("the handoff deadline", 10, || {
        t.prebuffer_status(FileIdx(1)).is_none().then_some(())
    })
    .await;

    // Cancel.
    t.prebuffer(FileIdx(1), 0, 5.0).unwrap();
    assert_eq!(prebuffers(&t), 1);
    t.cancel_prebuffer(FileIdx(1));
    assert!(t.prebuffer_status(FileIdx(1)).is_none());
    assert_eq!(prebuffers(&t), 0);
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probed_media_rate_sizes_the_target() {
    let len = 40 * MIB;
    let secs = 20.0;
    let fx = Fixture::with_data(
        256 * 1024,
        &[("movie.webm".to_string(), len)],
        webm(len as usize, secs),
    );
    let eng = engine(Duration::from_secs(60)).await;
    let t = add(&eng, &fx).await;
    let needed = (len as f64 / secs) as u64; // ~2.1 MB/s
    t.prebuffer(FileIdx(0), 0, 3.0).unwrap();
    let s = wait_for("the probe", 20, || {
        t.prebuffer_status(FileIdx(0))
            .filter(|s| s.needed_bps.is_some())
    })
    .await;
    assert_eq!(s.needed_bps, Some(needed));
    assert_eq!(s.target_bytes, (3.0 * needed as f64) as u64);
    let s = wait_for("prebuffer", 20, || {
        t.prebuffer_status(FileIdx(0)).filter(|s| s.ready)
    })
    .await;
    assert_eq!(s.ready_bytes, s.target_bytes);
    let st = t.stream_statuses();
    assert_eq!(st[0].needed_bps, Some(needed));
    // After the warm-up, a filled buffer is healthy.
    let healthy = wait_for("a verdict", 15, || {
        let s = t.prebuffer_status(FileIdx(0))?;
        (s.health != StreamHealth::Unknown).then_some(s.health)
    })
    .await;
    assert_eq!(healthy, StreamHealth::Ok);
    assert_eq!(t.status().health, StreamHealth::Ok);
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_starting_mid_file_still_probes_the_head() {
    // The prober needs the first 2 MiB; a session warming the middle of the file
    // never reads them, so the engine has to fetch them for it.
    let len = 40 * MIB;
    let secs = 20.0;
    let fx = Fixture::with_data(
        256 * 1024,
        &[("movie.webm".to_string(), len)],
        webm(len as usize, secs),
    );
    let eng = engine(Duration::from_secs(60)).await;
    let t = add(&eng, &fx).await;
    let needed = (len as f64 / secs) as u64;
    t.prebuffer(FileIdx(0), 20 * MIB, 3.0).unwrap();
    let s = wait_for("the probe of a head nobody reads", 20, || {
        t.prebuffer_status(FileIdx(0))
            .filter(|s| s.needed_bps.is_some())
    })
    .await;
    assert_eq!(s.needed_bps, Some(needed));
    assert_eq!(s.start, 20 * MIB);
    eng.shutdown().await;
}

/// An MP4 of `len` bytes and `secs` with its index (`moov`) after the film.
fn late_moov(len: usize, secs: u32) -> Vec<u8> {
    let boxed = |kind: &[u8], body: &[u8]| {
        let len = (body.len() as u32 + 8).to_be_bytes();
        [&len[..], kind, body].concat()
    };
    let times = [1000u32.to_be_bytes(), (secs * 1000).to_be_bytes()].concat();
    let header = [vec![0; 12], times, vec![0; 80]].concat();
    let moov = boxed(b"moov", &boxed(b"mvhd", &header));
    let mut data = boxed(b"ftyp", b"isom\0\0\0\0");
    let film = len - data.len() - moov.len();
    data.extend((film as u32).to_be_bytes());
    data.extend(b"mdat");
    data.extend(pattern(film - 8, 23));
    data.extend(moov);
    data
}

/// 4 MiB pieces and the 32 MiB cache of a TV, of which no more than the head's piece is
/// pinned: Auto learns the media rate all the same, rather than wait for it in vain, and
/// the player finds the index in memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn auto_gets_the_index_behind_an_mp4() {
    let len = 200 * MIB;
    let data = late_moov(len as usize, 200);
    let fx = Fixture::with_data(4 << 20, &[("movie.mp4".to_string(), len)], data);
    let mut cfg = config(Duration::from_secs(60));
    cfg.cache_bytes = 32 << 20;
    let eng = Engine::start(cfg).await;
    let t = add(&eng, &fx).await;
    let file = FileIdx(0);
    t.prebuffer(file, 0, BufferAsk::Auto).unwrap();
    let ready = wait_for("a buffer", 9, || {
        t.prebuffer_status(file).filter(|status| status.ready)
    })
    .await;
    assert_eq!((ready.start, ready.needed_bps), (0, Some(MIB)));
    // Sized for the download as it is, not for one that has yet to start.
    assert!(ready.download_bps > 0 && !ready.memory_limited, "{ready:?}");
    assert!(t.has_piece(PieceIdx(0)) && t.has_piece(PieceIdx(49)));
    let mut player = t.open(file, 0).unwrap();
    assert!(player.next().await.unwrap().is_ok());
    wait_for("the player to take over", 3, || {
        (prebuffers(&t) == 0).then_some(())
    })
    .await;
    eng.shutdown().await;
}

/// Beside a film that plays, a session that left its start for the index would not get
/// the memory back. Where the index is pinned it stays, and is ready with what it holds
/// at the latest when it no longer waits for the rate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_mp4_keeps_its_start() {
    let mut cfg = config(Duration::from_secs(60));
    cfg.cache_bytes = 64 << 20;
    let eng = Engine::start(cfg).await;
    let first = add(&eng, &Fixture::new(4 << 20, &[200 * MIB], 24)).await;
    let mut player = first.open(FileIdx(0), 0).unwrap();
    let playing = tokio::spawn(async move {
        let mut second = tokio::time::interval(Duration::from_secs(1));
        loop {
            second.tick().await;
            let mut got = 0;
            while got < 5 * MIB / 2 {
                got += player.next().await.unwrap().unwrap().len() as u64;
            }
        }
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    let len = 200 * MIB;
    let data = late_moov(len as usize, 50);
    let fx = Fixture::with_data(4 << 20, &[("movie.mp4".to_string(), len)], data);
    let second = add(&eng, &fx).await;
    second.prebuffer(FileIdx(0), 0, BufferAsk::Auto).unwrap();
    let ready = wait_for("the second film", 14, || {
        let status = second.prebuffer_status(FileIdx(0)).unwrap();
        status.ready.then_some(status)
    })
    .await;
    assert!(ready.ready_bytes >= 9 * MIB, "{ready:?}");
    playing.abort();
    eng.shutdown().await;
}

/// A WebM head lasting `secs` whose SeekHead puts the Cues at file offset `cues`,
/// followed by Tags `cues_len` bytes later.
fn webm_with_cues(len: usize, secs: f64, cues: u64, cues_len: u64) -> Vec<u8> {
    let mut v = vec![0x1A, 0x45, 0xDF, 0xA3, 0x87, 0x42, 0x82, 0x84];
    v.extend_from_slice(b"webm");
    v.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0xFF]); // Segment, unknown size
    let data = v.len() as u64;
    let seek = |id: [u8; 4], at: u64| {
        let mut s = vec![0x4D, 0xBB, 0x8E, 0x53, 0xAB, 0x84];
        s.extend_from_slice(&id);
        s.extend_from_slice(&[0x53, 0xAC, 0x84]);
        s.extend_from_slice(&((at - data) as u32).to_be_bytes());
        s
    };
    v.extend_from_slice(&[0x11, 0x4D, 0x9B, 0x74, 0xA2]); // SeekHead
    v.extend(seek([0x1C, 0x53, 0xBB, 0x6B], cues));
    v.extend(seek([0x12, 0x54, 0xC3, 0x67], cues + cues_len)); // Tags
    v.extend_from_slice(&[0x15, 0x49, 0xA9, 0x66, 0x8B, 0x44, 0x89, 0x88]); // Info, Duration
    v.extend_from_slice(&(secs * 1000.0).to_be_bytes());
    v.extend_from_slice(&[0x1F, 0x43, 0xB6, 0x75, 0xFF]); // Cluster
    let pad = pattern(len - v.len(), 3);
    v.extend(pad);
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_cues_a_seek_head_points_to_are_fetched_at_open() {
    // A player reads the Cues right after the head; the engine fetches them
    // before the player asks, although the stream is nowhere near them.
    // Past what the 64 MiB cache lets a readahead reach.
    let len = 160 * MIB;
    let secs = 80.0;
    let cues = 150 * MIB + 4096;
    let fx = Fixture::with_data(
        256 * 1024,
        &[("movie.webm".to_string(), len)],
        webm_with_cues(len as usize, secs, cues, 300 * 1024),
    );
    let eng = engine(Duration::from_secs(60)).await;
    let t = add(&eng, &fx).await;
    t.prebuffer(FileIdx(0), 0, 1.0).unwrap();
    let first = seedpipe_types::PieceIdx((cues / (256 * 1024)) as u32);
    let last = seedpipe_types::PieceIdx(((cues + 300 * 1024 - 1) / (256 * 1024)) as u32);
    wait_for("the Cues", 20, || {
        (t.has_piece(first) && t.has_piece(last)).then_some(())
    })
    .await;
    // Not the readahead: the piece before the Cues is not fetched.
    assert!(!t.has_piece(seedpipe_types::PieceIdx(first.0 - 1)));
    eng.shutdown().await;
}

/// Two viewers of a file: one's player does not end what the other still waits for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_polled_session_of_ones_own_outlives_another_viewers_player() {
    // Longer than the cache: the player's start is outside any warm range.
    let fx = Fixture::new(256 * 1024, &[160 * MIB], 17);
    let eng = engine(Duration::from_secs(60)).await;
    let t = add(&eng, &fx).await;
    let file = FileIdx(0);

    let polled = t.prebuffer_session(file, 0, 5.0).unwrap();
    let left = t.prebuffer_session(file, 0, 5.0).unwrap();
    let player = t.open(file, 159 * MIB).unwrap();
    let until = Instant::now() + Duration::from_millis(6500);
    while Instant::now() < until {
        let status = t.prebuffer_session_status(polled.id, file);
        assert!(status.is_some(), "ended while its owner polls it");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(
        t.prebuffer_session_status(left.id, file).is_none(),
        "one nobody polls ends as before"
    );
    drop(player);
    eng.shutdown().await;
}

/// Someone who asks for a film's tracks does not play it: its prebuffers go on,
/// and the first player still takes them over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_track_lookup_leaves_the_prebuffers_alone() {
    let len = 40 * MIB;
    let data = support::matroska(len as usize, 20_000.0, 5);
    let fx = Fixture::with_data(256 * 1024, &[("film.mkv".to_string(), len)], data);
    let eng = engine(Duration::from_secs(60)).await;
    let (peer, gate) = paused_seeder(&fx).await;
    let t = eng
        .add(
            fx.meta(),
            AddOptions {
                peers: vec![peer],
                ..AddOptions::default()
            },
        )
        .unwrap();
    let file = FileIdx(0);
    let shared = t.prebuffer(file, 0, 5.0).unwrap().id;
    let own = t.prebuffer_session(file, 0, 5.0).unwrap().id;

    // The header is not in yet, so the lookup waits for it.
    let lookup = tokio::time::timeout(Duration::from_secs(1), t.probe_tracks(file));
    assert!(lookup.await.is_err(), "answered without the header");
    assert_eq!(t.prebuffer_status(file).map(|s| s.id), Some(shared));
    assert!(t.prebuffer_session_status(own, file).is_some());

    gate.send(true).unwrap();
    let player = t.open(file, 0).unwrap();
    wait_for("the handoff", 3, || (prebuffers(&t) == 0).then_some(())).await;
    drop(player);
    eng.shutdown().await;
}

/// On a connection half as fast as the film, a prebuffer says so until it is full: more
/// in the buffer makes it no faster.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_prebuffer_stays_too_slow_until_it_is_full() {
    let len = 90 * MIB;
    let film = webm(len as usize, 30.0);
    let fx = Fixture::with_data(256 * 1024, &[("film.webm".to_string(), len)], film);
    let mut cfg = config(Duration::from_secs(60));
    // The cache holds less than what is asked for twice over.
    cfg.cache_bytes = 32 << 20;
    let eng = Engine::start(cfg).await;
    let slow = Faults {
        rate_bps: Some(3 * MIB / 2),
        ..Faults::default()
    };
    let peers = vec![seeder(&fx, slow).await];
    let options = AddOptions {
        peers,
        ..AddOptions::default()
    };
    let t = eng.add(fx.meta(), options).unwrap();
    t.prebuffer(FileIdx(0), 0, 10.0).unwrap();
    let mut named = false;
    let full = wait_for("a full buffer", 60, || {
        let s = t.prebuffer_status(FileIdx(0)).unwrap();
        named |= s.health == StreamHealth::TooSlow;
        let same = !named || s.ready || s.health == StreamHealth::TooSlow;
        // The last piece may come between two looks at the connection.
        assert!(same || s.ready_bytes + MIB > s.target_bytes, "{s:?}");
        s.ready.then_some(s)
    })
    .await;
    assert!(named, "{full:?}");
    eng.shutdown().await;
}

/// A client may keep a session id after the torrent went; once it is loaded again, that
/// id must not reach the session another viewer opened since.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_id_from_before_a_reload_names_nobody_elses_session() {
    let fx = Fixture::new(256 * 1024, &[24 * MIB], 19);
    let eng = engine(Duration::from_secs(60)).await;
    let file = FileIdx(0);
    let t = add(&eng, &fx).await;
    let stale = t.prebuffer_session(file, 0, 5.0).unwrap().id;
    eng.remove(&t.info_hash()).await.unwrap();

    let t = add(&eng, &fx).await;
    let other = t.prebuffer_session(file, 0, 5.0).unwrap().id;
    assert!(t.prebuffer_session_status(stale, file).is_none());
    assert!(!t.cancel_prebuffer_session(stale, file));
    assert!(t.prebuffer_session_status(other, file).is_some());
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peek_does_not_hold_the_lease_and_a_repost_clears_the_handoff() {
    let fx = Fixture::new(256 * 1024, &[24 * MIB, 24 * MIB], 13);
    let eng = engine(Duration::from_secs(2)).await;
    let t = add(&eng, &fx).await;

    // Peeking every 100 ms does not keep an abandoned session alive.
    let first = t.prebuffer(FileIdx(0), 0, 5.0).unwrap();
    let peeked = t.prebuffer_peek(FileIdx(0)).unwrap();
    assert_eq!((peeked.file, peeked.start), (first.file, first.start));
    assert!(t.prebuffer_peek(FileIdx(1)).is_none());
    wait_for("the lease to expire under peeks", 10, || {
        t.prebuffer_peek(FileIdx(0)).is_none().then_some(())
    })
    .await;
    assert_eq!(prebuffers(&t), 0);

    // A player elsewhere in file 1 sets the handoff deadline (5 s); asking for the
    // session again clears it, so the session outlives that deadline.
    t.prebuffer(FileIdx(1), 0, 5.0).unwrap();
    let tail = t.open(FileIdx(1), 23 * MIB).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    t.prebuffer(FileIdx(1), 0, 5.0).unwrap();
    let until = Instant::now() + Duration::from_millis(6500);
    while Instant::now() < until {
        assert!(
            t.prebuffer_status(FileIdx(1)).is_some(),
            "a re-asked session ended at the old handoff deadline"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    drop(tail);
    t.cancel_prebuffer(FileIdx(1));
    eng.shutdown().await;
}

/// 160 MiB playing for 80 s, with most of the bytes in its second half: 40 s are
/// at 60 MiB, not at the 80 MiB an even bitrate would have. The index is near
/// the end, as in most films.
fn uneven_film() -> Fixture {
    let len = 160 * MIB;
    let places = [
        (0, MIB),
        (20_000, 30 * MIB),
        (40_000, 60 * MIB),
        (60_000, 110 * MIB),
    ];
    Fixture::with_data(
        256 * 1024,
        &[("movie.mkv".to_string(), len)],
        film(len as usize, 80_000.0, 150 * MIB + 4096, &places, 21),
    )
}

fn has_byte(t: &TorrentHandle, at: u64) -> bool {
    t.has_piece(PieceIdx((at / (256 * 1024)) as u32))
}

/// Resuming a film: its index alone says where a time is, and the player opens it
/// at the start and reads that index before it goes there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_for_a_time_warms_where_the_films_index_puts_it() {
    let fx = uneven_film();
    let eng = engine(Duration::from_secs(60)).await;
    let (peer, gate) = late_seeder(&fx).await;
    let options = AddOptions {
        peers: vec![peer],
        ..AddOptions::default()
    };
    let t = eng.add(fx.meta(), options).unwrap();
    let file = FileIdx(0);
    let at = |ms| WarmFrom::time(ms, Some(20 * MIB));

    let first = t.warm(file, at(41_000), 3.0, WarmSession::Shared).unwrap();
    assert_eq!((first.start, first.start_ms), (20 * MIB, Some(41_000)));
    assert!(!first.ready);
    gate.notify_one();
    let warmed = wait_for("the place of the time", 20, || {
        // Asked again and again, it does not start over.
        let again = t.warm(file, at(41_000), 3.0, WarmSession::Shared).unwrap();
        assert_eq!(again.id, first.id);
        assert!(!again.ready || again.start == 60 * MIB, "{again:?}");
        again.ready.then_some(again)
    })
    .await;
    assert_eq!(warmed.ready_bytes, warmed.target_bytes);
    assert_eq!(warmed.start_ms, Some(41_000));
    assert_eq!(t.stream_statuses()[0].start, 60 * MIB);
    assert!(!has_byte(&t, 20 * MIB), "nothing was fetched at the guess");

    // The player opens the film at its start, longer than any other session of
    // the file would last, and then finds the place warm.
    let player = t.open(file, 0).unwrap();
    tokio::time::sleep(Duration::from_millis(6500)).await;
    assert!(t.prebuffer_status(file).is_some_and(|s| s.ready));
    assert!(has_byte(&t, 60 * MIB));
    drop(player);
    let mut player = t.open(file, 60 * MIB).unwrap();
    let bytes = player.next().await.unwrap().unwrap();
    assert!(bytes[..] == fx.data[60 * MIB as usize..][..bytes.len()]);
    wait_for("the player to take over", 3, || {
        (prebuffers(&t) == 0).then_some(())
    })
    .await;

    // The index is known now: another time goes to its place at once.
    let next = t.warm(file, at(60_600), 3.0, WarmSession::Shared).unwrap();
    assert_eq!((next.start, next.start_ms), (110 * MIB, Some(60_600)));
    // From the beginning is no time to look up.
    let start = WarmFrom::time(0, Some(MIB));
    let start = t.warm(file, start, 3.0, WarmSession::Shared).unwrap();
    assert_eq!((start.id, start.start, start.start_ms), (next.id, 0, None));
    eng.shutdown().await;
}

/// A swarm that starts slowly: the player opens the film before anyone knows where
/// the time is, and the index comes after the session settled for an estimate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_index_still_names_the_place() {
    let fx = uneven_film();
    let eng = engine(Duration::from_secs(60)).await;
    let (peer, gate) = late_seeder(&fx).await;
    let options = AddOptions {
        peers: vec![peer],
        ..AddOptions::default()
    };
    let t = eng.add(fx.meta(), options).unwrap();
    let file = FileIdx(0);
    let from = WarmFrom::time(41_000, None);
    let session = t.warm(file, from, 3.0, WarmSession::Shared).unwrap();
    assert_eq!((session.start, session.ready), (0, false));
    let player = t.open(file, 0).unwrap();
    tokio::time::sleep(Duration::from_millis(20_500)).await;
    assert_eq!(prebuffers(&t), 1, "the session outlives the opening");
    gate.notify_one();
    wait_for("the place of the time", 8, || {
        let status = t.prebuffer_peek(file)?;
        (status.ready && status.start == 60 * MIB).then_some(())
    })
    .await;

    // Once the player goes somewhere else the session is not kept for it as long.
    t.warm(file, from, 3.0, WarmSession::Shared).unwrap();
    drop(player);
    let opens = t.open(file, 150 * MIB).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let plays = t.open(file, 100 * MIB).unwrap();
    wait_for("the end of the session", 8, || {
        (prebuffers(&t) == 0).then_some(())
    })
    .await;
    drop((opens, plays));
    eng.shutdown().await;
}

/// A session that has its bytes but waits for the film's index, or for its media
/// rate, does not say that no time is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_time_is_named_while_the_index_is_missing() {
    let fx = uneven_film();
    let eng = engine(Duration::from_secs(60)).await;
    let lacks_index = Faults {
        has: Some(|piece| piece != 600),
        ..Faults::default()
    };
    let (late, gate) = late_seeder(&fx).await;
    let options = AddOptions {
        peers: vec![seeder(&fx, lacks_index).await, late],
        ..AddOptions::default()
    };
    let t = eng.add(fx.meta(), options).unwrap();
    let file = FileIdx(0);
    // Without a guess it stays at the start, whose first pieces the prober reads.
    let from = WarmFrom::time(41_000, None);
    t.warm(file, from, 0.1, WarmSession::Shared).unwrap();
    let full = wait_for("the first bytes", 10, || {
        let status = t.prebuffer_status(file)?;
        (status.ready_bytes == status.target_bytes && status.download_bps > 0).then_some(status)
    })
    .await;
    assert!(!full.ready, "{full:?}");
    assert_eq!((full.start, full.eta), (0, None), "{full:?}");
    gate.notify_one();
    let ready = wait_for("the place of the time", 10, || {
        let status = t.prebuffer_status(file)?;
        assert_ne!(status.eta, Some(Duration::ZERO), "{status:?}");
        status.ready.then_some(status)
    })
    .await;
    assert_eq!((ready.start, ready.eta), (60 * MIB, None));
    eng.shutdown().await;
}

/// Without an index a session settles for the caller's guess, or without one for
/// the time at the film's average rate.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_time_in_a_film_without_an_index_is_estimated() {
    let len = 40 * MIB;
    let fx = Fixture::with_data(
        256 * 1024,
        &[("movie.webm".to_string(), len)],
        webm(len as usize, 40.0),
    );
    let eng = engine(Duration::from_secs(60)).await;
    let t = add(&eng, &fx).await;
    for (guess, start) in [(Some(20 * MIB), 20 * MIB), (None, 10 * MIB)] {
        let from = WarmFrom::time(10_000, guess);
        let session = t.warm(FileIdx(0), from, 2.0, WarmSession::New).unwrap();
        let ready = wait_for("a buffer", 10, || {
            let status = t.prebuffer_session_status(session.id, FileIdx(0))?;
            status.ready.then_some(status)
        })
        .await;
        assert_eq!((ready.start, ready.start_ms), (start, Some(10_000)));
    }
    eng.shutdown().await;
}

/// A client that knows only bytes gives the one the saved mark resumes at: it
/// means the mark's time. The mark learns the place as well, so a listing tells
/// the next client the right byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_byte_of_a_saved_time_stands_for_the_time() {
    let fx = uneven_film();
    let store = Arc::new(MemStore::default());
    let eng = Engine::start_with_store(config(Duration::from_secs(60)), store).await;
    let link = Link::Torrent([b"d4:info", &fx.meta_info[..], b"e"].concat());
    let peers = AddOptions {
        peers: vec![seeder(&fx, Faults::default()).await],
        ..AddOptions::default()
    };
    let (t, _) = eng.add_link_with_outcome(&link, peers).await.unwrap();
    let file = FileIdx(0);
    let saved = eng.set_resume_time(fx.info_hash, 0, 41_000, Some(80_000));
    saved.await.unwrap();
    let resume = || eng.record(&fx.info_hash).unwrap().resume_of(0).unwrap();
    let start = resume().start(160 * MIB).unwrap();
    assert_eq!((start.ms, start.bytes), (41_000, 82 * MIB), "by the rate");

    // Rounded otherwise by the client.
    let first = t.prebuffer(file, start.bytes + 7, 3.0).unwrap();
    assert_eq!(first.start_ms, Some(41_000));
    let warmed = wait_for("a buffer", 20, || {
        t.prebuffer_status(file).filter(|s| s.ready)
    })
    .await;
    assert_eq!(warmed.start, 60 * MIB);
    wait_for("the mark's place", 10, || {
        (resume().offset == 60 * MIB).then_some(())
    })
    .await;
    // Asked again with the byte of before, or with the mark's new one.
    for byte in [start.bytes + 7, 60 * MIB] {
        let again = t.prebuffer(file, byte, 3.0).unwrap();
        assert_eq!((again.id, again.start), (first.id, 60 * MIB), "{byte}");
    }
    // Another byte is a place of its own.
    let other = t.prebuffer(file, 100 * MIB, 3.0).unwrap();
    assert_eq!((other.start, other.start_ms), (100 * MIB, None));
    eng.shutdown().await;
}

/// A film of 200 MiB in pieces of 4 MiB that plays at `rate` MiB/s.
fn paced(rate: f64, seed: u64) -> Fixture {
    let len = 200 * MIB;
    let mut data = webm(4 << 20, len as f64 / MIB as f64 / rate);
    data.extend(pattern(len as usize - data.len(), seed));
    Fixture::with_data(4 << 20, &[("film.webm".to_string(), len)], data)
}

/// Play the torrent's film at `rate` MiB/s until this is aborted.
fn play(t: &TorrentHandle, rate: f64) -> tokio::task::JoinHandle<()> {
    let mut player = t.open(FileIdx(0), 0).unwrap();
    tokio::spawn(async move {
        let (from, mut got) = (Instant::now(), 0u64);
        while let Some(frame) = player.next().await {
            got += frame.unwrap().len() as u64;
            let at = Duration::from_secs_f64(got as f64 / MIB as f64 / rate);
            tokio::time::sleep((from + at).saturating_duration_since(Instant::now())).await;
        }
    })
}

/// The buffer of a second film ends once it gets no more memory beside the one that
/// plays: with what it holds, both play.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_film_does_not_buffer_for_ever() {
    let mut cfg = config(Duration::from_secs(60));
    cfg.cache_bytes = 32 * MIB;
    let eng = Engine::start(cfg).await;
    let first = add(&eng, &paced(2.5, 71)).await;
    let second = add(&eng, &paced(5.0, 72)).await;
    let playing = play(&first, 2.5);
    tokio::time::sleep(Duration::from_secs(6)).await;
    second.prebuffer(FileIdx(0), 0, BufferAsk::Auto).unwrap();
    let ready = wait_for("the second film", 20, || {
        second.prebuffer_status(FileIdx(0)).filter(|s| s.ready)
    })
    .await;
    assert!(ready.ready_bytes >= 4 * MIB, "{ready:?}");
    assert!(ready.memory_limited, "{ready:?}");
    // The first film is closed: the session goes on, and says so.
    playing.abort();
    let full = wait_for("the rest", 20, || {
        let status = second.prebuffer_status(FileIdx(0)).unwrap();
        (status.target_bytes > ready.target_bytes && status.ready).then_some(status)
    })
    .await;
    assert!(full.ready_bytes > ready.ready_bytes, "{full:?}");
    eng.shutdown().await;
}

/// A buffer beside a film that plays, from a peer that lacks the fourth piece, waits
/// for that piece.
async fn waits_for_the_fourth_piece(has: fn(u32) -> bool) {
    let mut cfg = config(Duration::from_secs(60));
    cfg.cache_bytes = 32 * MIB;
    let eng = Engine::start(cfg).await;
    let first = add(&eng, &Fixture::new(1 << 20, &[200 * MIB], 77)).await;
    let playing = play(&first, 2.5);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let fx = Fixture::new(1 << 20, &[40 * MIB], 78);
    let faults = Faults {
        has: Some(has),
        ..Faults::default()
    };
    let options = AddOptions {
        peers: vec![seeder(&fx, faults).await],
        ..AddOptions::default()
    };
    let second = eng.add(fx.meta(), options).unwrap();
    second.prebuffer(FileIdx(0), 0, 10.0).unwrap();
    let status = || second.prebuffer_status(FileIdx(0)).unwrap();
    wait_for("its three pieces", 5, || {
        (status().ready_bytes == 3 * MIB).then_some(())
    })
    .await;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let status = status();
        assert!(!status.ready && !status.memory_limited, "{status:?}");
    }
    playing.abort();
    eng.shutdown().await;
}

/// A full cache alone is no reason to end a buffer: the scheduler makes room beside the
/// film that plays, and it is the second film's peer that lacks the next piece.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_buffer_waits_for_a_rare_piece_beside_a_film() {
    waits_for_the_fourth_piece(|piece| piece < 3).await;
}

/// Nor is it one that the pieces after the rare one took all the memory there was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_buffer_waits_for_a_rare_piece_before_others() {
    waits_for_the_fourth_piece(|piece| piece != 3).await;
}

/// The same after another film was closed, when the peer stops.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_buffer_waits_for_its_peers_beside_a_closed_film() {
    let mut cfg = config(Duration::from_secs(60));
    cfg.cache_bytes = 32 * MIB;
    let eng = Engine::start(cfg).await;
    let first = add(&eng, &Fixture::new(1 << 20, &[40 * MIB], 73)).await;
    read_all(first.open(FileIdx(0), 0).unwrap()).await;
    eng.set_rate_limits(2 * MIB, 0);
    let fx = Fixture::new(1 << 20, &[40 * MIB], 74);
    let (peer, gate) = paused_seeder(&fx).await;
    let options = AddOptions {
        peers: vec![peer],
        ..AddOptions::default()
    };
    let second = eng.add(fx.meta(), options).unwrap();
    gate.send(true).unwrap();
    second.prebuffer(FileIdx(0), 0, 10.0).unwrap();
    let status = || second.prebuffer_status(FileIdx(0)).unwrap();
    wait_for("the first piece", 5, || {
        (status().ready_bytes >= MIB).then_some(())
    })
    .await;
    gate.send(false).unwrap();
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let status = status();
        assert!(!status.ready && !status.memory_limited, "{status:?}");
    }
    gate.send(true).unwrap();
    wait_for("the rest", 10, || status().ready.then_some(())).await;
    eng.shutdown().await;
}

/// Nor is a cache that was full: the first film was closed meanwhile, and it is the
/// second one's peer that stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_buffer_waits_for_its_peers_once_there_is_memory_again() {
    let mut cfg = config(Duration::from_secs(60));
    cfg.cache_bytes = 32 * MIB;
    let eng = Engine::start(cfg).await;
    let first = add(&eng, &Fixture::new(1 << 20, &[100 * MIB], 75)).await;
    let playing = play(&first, 2.5);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let fx = Fixture::new(1 << 20, &[100 * MIB], 76);
    let (peer, gate) = paused_seeder(&fx).await;
    let options = AddOptions {
        peers: vec![peer],
        ..AddOptions::default()
    };
    let second = eng.add(fx.meta(), options).unwrap();
    gate.send(true).unwrap();
    // For 3 s after it is closed the first film keeps what it read ahead. The second
    // one wants more before that.
    eng.set_rate_limits(4 * MIB, 0);
    playing.abort();
    second.prebuffer(FileIdx(0), 0, 20.0).unwrap();
    let status = || second.prebuffer_status(FileIdx(0)).unwrap();
    wait_for("more than there was room for", 15, || {
        (status().ready_bytes >= 12 * MIB).then_some(())
    })
    .await;
    gate.send(false).unwrap();
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let status = status();
        assert!(!status.ready && !status.memory_limited, "{status:?}");
    }
    gate.send(true).unwrap();
    wait_for("the rest", 15, || status().ready.then_some(())).await;
    eng.shutdown().await;
}

/// Films left paused keep their readers for hours, but not the memory: once they
/// sleep, a film to play next gets it. Each still goes on afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_films_leave_their_memory_to_the_next_one() {
    let eng = Engine::start(EngineConfig {
        cache_bytes: 16 * MIB,
        burst_allowance: 0,
        keep_warm: Duration::from_millis(300),
        sleep_after: Duration::from_millis(300),
        ..config(Duration::from_secs(60))
    })
    .await;
    let mut paused = Vec::new();
    for seed in 60..63 {
        let fx = Fixture::new(2 << 20, &[24 * MIB], seed);
        let t = add(&eng, &fx).await;
        let mut player = t.open(FileIdx(0), 5 * MIB).unwrap();
        let mut at = 5 * MIB;
        while at < 8 * MIB + MIB / 2 {
            at += player.next().await.unwrap().unwrap().len() as u64;
        }
        wait_for("sleep", 20, || t.status().asleep.then_some(())).await;
        assert!(t.status().pieces_resident > 0, "what comes next stays");
        paused.push((fx, player, at));
    }
    let next = add(&eng, &Fixture::new(2 << 20, &[24 * MIB], 63)).await;
    next.prebuffer(FileIdx(0), 0, 10.0).unwrap();
    wait_for("the prebuffer of the next film", 20, || {
        next.prebuffer_status(FileIdx(0))
            .unwrap()
            .ready
            .then_some(())
    })
    .await;
    for (fx, player, at) in paused {
        assert!(read_all(player).await == fx.data[at as usize..]);
    }
    eng.shutdown().await;
}
