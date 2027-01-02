//! The payload cap is raised to what large pieces need (4 of them, or 3 and their
//! played part freed) only for torrents in use, and the memory goes back to the
//! configured cache while another film plays, with or without a cache burst.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, BurstState, Engine, EngineConfig, FileReader, TorrentHandle};
use seedpipe_types::{BLOCK_LEN, FileIdx, PieceIdx, SLAB_LEN};
use seedpipe_wire::{
    Capabilities, Control, FastMessage, Frame, Handshake, Id20, Message, PeerConnection, Request,
    Role,
};
use support::{Faults, Fixture, seeder};

const MIB: u64 = 1 << 20;
/// The cache of the tests that play no film beside the large-piece torrent.
const CACHE: u64 = MIB;
/// 4 pieces of the torrent of [`large`].
const RAISED: u64 = 4 * MIB;

async fn engine(cache: u64, burst: u64) -> Engine {
    engine_sleeping_after(cache, burst, Duration::from_millis(300)).await
}

async fn engine_sleeping_after(cache: u64, burst: u64, sleep_after: Duration) -> Engine {
    Engine::start(EngineConfig {
        cache_bytes: cache,
        // Nothing allowed above the cache, as on a host short of memory.
        cache_burst_bytes: burst,
        burst_allowance: 0,
        dht: false,
        listen: None,
        upnp: false,
        hash_threads: Some(1),
        sleep_after,
        ..EngineConfig::default()
    })
    .await
}

fn large() -> Fixture {
    Fixture::new(MIB as u32, &[6 * MIB], 1)
}

async fn add(eng: &Engine, fx: &Fixture) -> TorrentHandle {
    let opts = AddOptions {
        peers: vec![seeder(fx, Faults::default()).await],
        ..AddOptions::default()
    };
    eng.add(fx.meta(), opts).unwrap()
}

fn cap(eng: &Engine) -> u64 {
    eng.pool().cap_bytes()
}

fn used(eng: &Engine) -> u64 {
    eng.pool().stats().used * u64::from(SLAB_LEN)
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out: {what}"));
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

/// A film that fills the raised cap gives the memory back while it goes on
/// playing, once the large-piece torrent is idle (or `removed`).
async fn memory_goes_back_while_a_film_plays(burst: u64, removed: bool) {
    let eng = engine(16 * MIB, burst).await;
    let big = add(&eng, &Fixture::new(8 << 20, &[1000], 1)).await;
    let film = add(&eng, &Fixture::new(256 * 1024, &[64 * MIB], 2)).await;
    let paused = big.open(FileIdx(0), 0).unwrap();
    assert_eq!(cap(&eng), 32 * MIB);

    let mut player = film.open(FileIdx(0), 0).unwrap();
    let ended = Arc::new(AtomicBool::new(false));
    let playing = tokio::spawn({
        let ended = ended.clone();
        async move {
            while let Some(frame) = player.next().await {
                let len = frame.expect("stream error").len() as u64;
                // About 4 MiB/s, so it outlasts the test.
                tokio::time::sleep(Duration::from_micros(len * 1_000_000 / (4 * MIB))).await;
            }
            ended.store(true, Ordering::Release);
        }
    });
    until("the raised cap fills", || used(&eng) > 28 * MIB).await;
    drop(paused);
    if removed {
        eng.remove(&big.info_hash()).await.unwrap();
    }
    until("the memory goes back to the cache", || {
        cap(&eng) == 16 * MIB && used(&eng) <= 16 * MIB
    })
    .await;
    assert!(!ended.load(Ordering::Acquire), "the film still plays");
    assert_eq!(eng.burst_status().state, BurstState::Off);
    playing.abort();
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_goes_back_once_a_large_piece_torrent_is_idle() {
    memory_goes_back_while_a_film_plays(0, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_goes_back_once_a_large_piece_torrent_is_removed() {
    memory_goes_back_while_a_film_plays(0, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn memory_goes_back_with_a_burst_configured() {
    memory_goes_back_while_a_film_plays(24 * MIB, false).await;
}

/// A player that asks for one range after another does not make the cap go down
/// and up between them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_room_stays_between_a_players_requests() {
    for burst in [0, 2 * MIB] {
        let eng = engine_sleeping_after(CACHE, burst, Duration::from_secs(60)).await;
        let t = add(&eng, &large()).await;
        drop(t.open_range(FileIdx(0), 0, 1000).unwrap());
        // Every way to lower the cap has had its turn.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(cap(&eng), RAISED);
        eng.shutdown().await;
    }
}

/// The room is there before a stream or a prebuffer of an idle torrent reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_piece_torrent_gets_its_room_each_time_it_is_opened() {
    for burst in [0, 2 * MIB] {
        let eng = engine(CACHE, burst).await;
        let fx = large();
        let t = add(&eng, &fx).await;
        assert_eq!(cap(&eng), CACHE, "added, never played");
        until("it sleeps", || t.status().asleep).await;

        let stream = t.open(FileIdx(0), 0).unwrap();
        assert_eq!(cap(&eng), RAISED);
        assert!(read_all(stream).await == *fx.data);
        until("the cap falls", || cap(&eng) == CACHE).await;
        assert!(t.status().asleep, "lowered under a torrent in use");

        let stream = t.open(FileIdx(0), 0).unwrap();
        assert_eq!(cap(&eng), RAISED, "opened again");
        assert!(read_all(stream).await == *fx.data);
        until("the cap falls again", || cap(&eng) == CACHE).await;

        t.prebuffer(FileIdx(0), 0, 10.0).unwrap();
        assert_eq!(cap(&eng), RAISED, "a prebuffer needs it too");
        // Longer than it takes a torrent to sleep and a tick to follow.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(cap(&eng), RAISED, "a live prebuffer keeps it");
        t.cancel_prebuffer(FileIdx(0));
        until("the cap falls after it", || cap(&eng) == CACHE).await;
        eng.shutdown().await;
    }
}

/// A torrent that failed serves nothing, so it holds no memory for others to fill.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_torrent_does_not_keep_the_cap_raised() {
    let eng = engine(CACHE, 0).await;
    let t = add(&eng, &large()).await;
    let _open = t.open(FileIdx(0), 0).unwrap();
    assert_eq!(cap(&eng), RAISED);
    until("it fails", || {
        t.inject_actor_panic();
        t.failure().is_some()
    })
    .await;
    until("the cap falls", || cap(&eng) == CACHE).await;
    eng.shutdown().await;
}

/// Pieces of 16 MiB: a cache of 32 MiB is raised to 3 of them, not 4.
const PIECE: u64 = 16 * MIB;
const FREES: u64 = 48 * MIB;

/// A film of 7 such pieces, and an engine with a cache of 32 MiB.
async fn film_with_16_mib_pieces(listen: bool) -> (Engine, Fixture, TorrentHandle) {
    let fx = Fixture::new(PIECE as u32, &[7 * PIECE], 3);
    let eng = Engine::start(EngineConfig {
        cache_bytes: 32 * MIB,
        cache_burst_bytes: 0,
        dht: false,
        listen: listen.then(|| ([127, 0, 0, 1], 0).into()),
        upnp: false,
        encryption: seedpipe_engine::Encryption::Off,
        sleep_after: Duration::from_secs(600),
        ..EngineConfig::default()
    })
    .await;
    let t = add(&eng, &fx).await;
    (eng, fx, t)
}

/// Read on to `to`; the bytes must be the film's.
async fn play(r: &mut FileReader, fx: &Fixture, to: u64) {
    while r.position() < to {
        let at = r.position() as usize;
        let frame = tokio::time::timeout(Duration::from_secs(20), r.next())
            .await
            .expect("stream stalled")
            .expect("the film goes on")
            .expect("stream error");
        assert!(
            frame == fx.data[at..at + frame.len()],
            "wrong bytes at {at}"
        );
    }
}

/// The played part of 16 MiB pieces is freed: the film plays in 48 MiB, a jump back
/// of 20 MiB reads on from memory, and one farther back fetches what is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_film_with_16_mib_pieces_plays_in_3_of_them() {
    let (eng, fx, t) = film_with_16_mib_pieces(false).await;
    let mut player = t.open(FileIdx(0), 0).unwrap();
    assert_eq!(cap(&eng), FREES);
    let mut most = 0;
    for mib in 1..=74 {
        play(&mut player, &fx, mib * MIB).await;
        most = most.max(used(&eng));
    }
    // One piece over the cap is allowed for what a player waits for.
    assert!(most <= FREES + PIECE, "{} MiB used", most / MIB);
    // At 74 MiB, piece 3 (48 to 64 MiB) is kept from 50 MiB on, and pieces 4 and 5
    // are what the player needs next.
    until("piece 5 is there and the played part of 3 is not", || {
        t.status().pieces_verified == 6 && !t.has_piece(PieceIdx(3))
    })
    .await;

    let mut back = t.open(FileIdx(0), 54 * MIB).unwrap();
    drop(player);
    play(&mut back, &fx, 64 * MIB).await;
    assert_eq!(t.status().pieces_verified, 6, "all from memory");
    let mut farther = t.open(FileIdx(0), 48 * MIB).unwrap();
    drop(back);
    play(&mut farther, &fx, 7 * PIECE).await;
    assert!(t.status().pieces_verified >= 8, "piece 3 again, and 6");
    assert_eq!(t.status().pieces_failed, 0);
    eng.shutdown().await;
}

/// The head of a WebM of `secs`, all that is read for its duration.
fn webm_head(secs: f64) -> Vec<u8> {
    let mut v = b"\x1A\x45\xDF\xA3\x87\x42\x82\x84webm".to_vec();
    v.extend(b"\x18\x53\x80\x67\xFF"); // Segment, unknown size
    v.extend(b"\x15\x49\xA9\x66\x8B\x44\x89\x88"); // Info, Duration
    v.extend((secs * 1000.0).to_be_bytes());
    v.extend(b"\x1F\x43\xB6\x75\xFF"); // Cluster
    v
}

/// The next episode starts in the piece the last one ended in, whose start is freed:
/// its duration is read from what is still there, and nothing is fetched again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_next_episode_is_probed_in_the_kept_part_of_a_piece() {
    let (first, next) = (28 * MIB, 24 * MIB);
    let mut data = vec![7; (first + next) as usize];
    let head = webm_head(12.0);
    data[first as usize..][..head.len()].copy_from_slice(&head);
    let files = [
        ("e1.webm".to_string(), first),
        ("e2.webm".to_string(), next),
    ];
    let fx = Fixture::with_data(32 << 20, &files, data);
    let eng = engine(32 * MIB, 0).await;
    let t = add(&eng, &fx).await;
    let mut player = t.open(FileIdx(0), 0).unwrap();
    play(&mut player, &fx, first).await;
    until("the start of piece 0 is freed", || {
        t.status().pieces_verified == 1 && !t.has_piece(PieceIdx(0))
    })
    .await;

    let mut player = t.open(FileIdx(1), 0).unwrap();
    assert!(player.next().await.unwrap().is_ok());
    until("the duration is known", || {
        let streams = t.stream_statuses();
        streams.iter().any(|s| s.needed_bps == Some(next / 12))
    })
    .await;
    assert!(!t.has_piece(PieceIdx(0)), "not fetched again");
    eng.shutdown().await;
}

/// A peer that asks for the freed part of a piece is told no, as for a piece that is
/// gone, and gets what is still there. One that connects later is not told of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_is_refused_the_freed_part_of_a_piece() {
    let (eng, fx, t) = film_with_16_mib_pieces(true).await;
    let mut player = t.open(FileIdx(0), 0).unwrap();
    play(&mut player, &fx, 74 * MIB).await;
    until("the played part of piece 3 is freed", || {
        !t.has_piece(PieceIdx(3))
    })
    .await;

    let sock = tokio::net::TcpStream::connect(("127.0.0.1", eng.peer_port()))
        .await
        .unwrap();
    let caps = Capabilities {
        extended: false,
        fast: true,
        dht: false,
    };
    let hello = Handshake::new(fx.info_hash, Id20::new([9; 20]), caps);
    let mut peer = PeerConnection::open(sock, &hello, Role::Outbound)
        .await
        .unwrap();
    let ask = |begin: u32| {
        Message::Request(Request {
            index: 3,
            begin,
            length: BLOCK_LEN,
        })
    };
    let last = PIECE as u32 - BLOCK_LEN;
    let (mut refused, mut served) = (false, false);
    peer.send_fast(FastMessage::HaveNone).await.unwrap();
    peer.send(&Message::Interested).await.unwrap();
    let talk = async {
        while !(refused && served) {
            let begin = match peer.receive().await.unwrap() {
                Frame::Control(Control::Base(Message::Bitfield(have))) => {
                    let has = |p: usize| have.as_ref()[p / 8] & (0x80 >> (p % 8)) != 0;
                    assert!(has(4) && !has(3) && !has(0), "{:?}", have.as_ref());
                    continue;
                }
                Frame::Control(Control::Base(Message::Unchoke)) => {
                    peer.send(&ask(0)).await.unwrap();
                    peer.send(&ask(last)).await.unwrap();
                    continue;
                }
                Frame::Control(Control::Fast(FastMessage::Reject { index, begin, .. })) => {
                    assert_eq!((index, begin), (3, 0));
                    refused = true;
                    continue;
                }
                Frame::Piece(h) => {
                    assert_eq!((h.index, h.begin, h.len), (3, last, BLOCK_LEN));
                    h.begin
                }
                _ => continue,
            };
            let mut block = vec![0; BLOCK_LEN as usize];
            peer.read_piece_into(&mut block).await.unwrap();
            let at = (3 * PIECE) as usize + begin as usize;
            assert!(block == fx.data[at..][..block.len()]);
            served = true;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), talk)
        .await
        .expect("no answer");
    eng.shutdown().await;
}
