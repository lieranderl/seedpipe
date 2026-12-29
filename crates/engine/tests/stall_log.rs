//! The warnings a problem report is read from: what stopped a stream, how it
//! ended, and nothing that names a film or a peer.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::{
    fmt::Write as _,
    sync::{Mutex, Once},
    time::Duration,
};

use futures::StreamExt;
use seedpipe_engine::{AddOptions, Engine, EngineConfig, FileReader, StreamHealth, TorrentHandle};
use seedpipe_types::{FileIdx, ticks};
use support::{Faults, Fixture, paused_seeder, seeder};
use tracing::{Level, field::Field};

/// Every warning and error of this process, as the hosts keep them: the target,
/// the message, then the fields.
static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

struct Text(String, String);

impl tracing::field::Visit for Text {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = match field.name() {
            "message" => write!(self.0, "{value:?}"),
            name => write!(self.1, " {name}={value:?}"),
        };
    }
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, meta: &tracing::Metadata<'_>) -> bool {
        *meta.level() <= Level::WARN && meta.target().starts_with("seedpipe")
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::Id {
        tracing::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::Id, _: &tracing::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = Text(format!("{}: ", event.metadata().target()), String::new());
        event.record(&mut text);
        LINES.lock().unwrap().push(text.0 + &text.1);
    }
    fn enter(&self, _: &tracing::Id) {}
    fn exit(&self, _: &tracing::Id) {}
}

fn lines(with: &str) -> Vec<String> {
    let lines = LINES.lock().unwrap();
    lines.iter().filter(|l| l.contains(with)).cloned().collect()
}

/// The lines about one stream.
fn of(id: u64) -> Vec<String> {
    let end = format!(" stream={id}");
    let lines = LINES.lock().unwrap();
    lines
        .iter()
        .filter(|l| l.ends_with(&end))
        .cloned()
        .collect()
}

/// Wait until a line has all of `parts`.
async fn line(parts: &[&str], within: u64) -> String {
    tokio::time::timeout(Duration::from_secs(within), async {
        loop {
            let found = lines(parts[0]);
            if let Some(line) = found.iter().find(|l| parts.iter().all(|p| l.contains(p))) {
                return line.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no line with {parts:?}: {:#?}", LINES.lock().unwrap()))
}

/// An engine whose watchdog warns after 80 ms and gives up after `fail` ms.
async fn engine(fail: u64) -> Engine {
    Engine::start(config(fail)).await
}

fn config(fail: u64) -> EngineConfig {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| tracing::subscriber::set_global_default(Capture).unwrap());
    let mut cfg = EngineConfig {
        dht: false,
        listen: None,
        upnp: false,
        natpmp: false,
        lsd: false,
        hash_threads: Some(1),
        ..EngineConfig::default()
    };
    cfg.sched.stall_ladder = [20, 40, 80, fail].map(ticks::ms);
    cfg
}

fn add(eng: &Engine, fx: &Fixture, peers: Vec<std::net::SocketAddr>) -> TorrentHandle {
    let options = AddOptions {
        peers,
        ..AddOptions::default()
    };
    eng.add(fx.meta(), options).unwrap()
}

/// Read `n` bytes, or to the end of the stream.
async fn read(r: &mut FileReader, n: usize) {
    let mut got = 0;
    while got < n {
        let frame = tokio::time::timeout(Duration::from_secs(30), r.next()).await;
        match frame.expect("stream stalled") {
            Some(frame) => got += frame.expect("stream error").len(),
            None => return,
        }
    }
}

/// The part of a line from `holders` on, without the stream.
fn fields(line: &str) -> &str {
    let from = line.find("holders=").unwrap_or_else(|| panic!("{line}"));
    &line[from..line.rfind(" stream=").unwrap()]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stuck_stream_that_goes_on_says_so_once() {
    let fx = Fixture::new(256 * 1024, &[64 * 1024, 1024 * 1024], 301);
    let (peer, open) = paused_seeder(&fx).await;
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![peer]);
    let mut r = t.open(FileIdx(1), 512 * 1024).unwrap();
    let id = r.id().0;
    let end = format!(" stream={id}");
    let reading = tokio::spawn(async move {
        read(&mut r, usize::MAX).await;
        r
    });
    let stuck = line(&["stream stuck", &end], 10).await;
    let fields = fields(&stuck);
    assert!(
        fields.starts_with("holders=1 unchoked=1 peers=1 known="),
        "{stuck}"
    );
    assert!(
        fields.contains(
            " down=0.0MB/s need=? file=1 at=50% piece=2 piece_size=256KiB served=0.0MB cache="
        ),
        "{stuck}"
    );
    open.send(true).unwrap();
    line(&["stream went on waited_s=", &end], 10).await;
    drop(reading.await.unwrap());
    let all = of(id);
    assert_eq!(all.len(), 2, "one warning, one ending: {all:#?}");
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stuck_stream_that_is_closed_says_so_once() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 302);
    let (peer, _shut) = paused_seeder(&fx).await;
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![peer]);
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let end = format!(" stream={id}");
    let waiting = tokio::spawn(async move { read(&mut r, 1).await });
    line(&["stream stuck", &end], 10).await;
    waiting.abort();
    line(&["stream closed while waiting waited_s=", &end], 10).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let all = of(id);
    assert_eq!(all.len(), 2, "one warning, one ending: {all:#?}");

    // One closed before the warning leaves nothing to end.
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    assert!(futures::poll!(r.next()).is_pending());
    drop(r);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(of(id), Vec::<String>::new());
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_stream_says_why_and_ends_there() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 303);
    let eng = engine(160).await;
    let t = add(&eng, &fx, vec![]);
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let failed = tokio::time::timeout(Duration::from_secs(10), r.next()).await;
    assert!(failed.unwrap().unwrap().is_err());
    drop(r);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let all = of(id);
    let [stuck, failed] = &all[..] else {
        panic!("the failure is the ending: {all:#?}");
    };
    assert!(stuck.contains("stream stuck"), "{stuck}");
    assert!(
        failed.contains("stream failed: no data, giving up cause=no_holder holders=0"),
        "{failed}"
    );
    assert_eq!(fields(stuck), fields(failed), "both say the same");
    assert!(fields(stuck).starts_with("holders=0 unchoked=0 peers=0 known=0 down="));
    eng.shutdown().await;
}

/// A stream waits for each piece. Its first wait is no pause, as every seek is a
/// new stream. The later ones make one line, also when the player connects again.
/// What came after it follows 5 minutes later, also when nobody watches by then:
/// not with the next film night.
#[tokio::test]
async fn a_film_that_keeps_pausing_makes_one_line() {
    const PIECE: usize = 256 * 1024;
    let fx = Fixture::new(PIECE as u32, &[8 * PIECE as u64], 304);
    let slow = Faults {
        rate_bps: Some(PIECE as u64),
        ..Faults::default()
    };
    let peer = seeder(&fx, slow).await;
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![peer]);

    let mut r = t.open(FileIdx(0), 0).unwrap();
    let first = r.id().0;
    read(&mut r, PIECE).await;
    // The actor looks at the readers every second.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let paused = |id: u64| of(id).iter().filter(|l| l.contains("paused")).count();
    assert_eq!(paused(first), 0, "the first wait: {:#?}", of(first));
    read(&mut r, 4 * PIECE).await;
    let said = line(&["stream paused", &format!(" stream={first}")], 5).await;
    assert!(
        said.contains("waits over 3 s, all streams waits="),
        "{said}"
    );
    assert!(
        said.contains(" waited_s=") && said.contains(" streams=1 "),
        "{said}"
    );
    assert!(fields(&said).contains(" file=0 "), "{said}");
    // The hosts keep 300 bytes of a line. This is the longest one, and larger
    // numbers need some room.
    assert!(said.len() < 250, "{} bytes: {said}", said.len());
    drop(r);

    let mut r = t.open(FileIdx(0), 5 * PIECE as u64).unwrap();
    let second = r.id().0;
    read(&mut r, usize::MAX).await;
    drop(r);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let went_on = of(second).iter().filter(|l| l.contains("went on")).count();
    assert!(went_on > 1, "it paused again: {:#?}", of(second));
    assert_eq!((paused(first), paused(second)), (1, 0));

    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(301)).await;
    tokio::time::resume();
    assert_eq!((paused(first), paused(second)), (1, 1), "{:#?}", of(second));
    eng.shutdown().await;
}

/// Two films of one torrent pause and go on to their ends. The line says where the
/// last of them stood still, not where it is by now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_is_told_as_it_was() {
    const PIECE: usize = 256 * 1024;
    let fx = Fixture::new(PIECE as u32, &[8 * PIECE as u64; 2], 311);
    let begins = Faults {
        has: Some(|piece| piece % 8 < 2),
        ..Faults::default()
    };
    let (rest, open) = paused_seeder(&fx).await;
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![seeder(&fx, begins).await, rest]);
    let mut reading = Vec::new();
    for file in 0..2 {
        let mut r = t.open(FileIdx(file), 0).unwrap();
        let end = format!(" stream={}", r.id().0);
        reading.push(tokio::spawn(async move {
            read(&mut r, usize::MAX).await;
            r
        }));
        line(&["stream stuck", &end], 10).await;
    }
    open.send(true).unwrap();
    let mut done = Vec::new();
    for r in reading {
        done.push(r.await.unwrap());
    }
    let ids = [done[0].id().0, done[1].id().0];
    let said = line(&["stream paused", &format!(" stream={}", ids[1])], 5).await;
    assert!(said.contains(" file=1 at=25% piece=10 "), "{said}");
    assert!(said.contains(" piece_size=256KiB served=0.5MB "), "{said}");
    assert!(said.contains(" holders=1 "), "{said}");
    eng.shutdown().await;
}

/// What the log waits with, it says when the server stops.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_pauses_are_logged_at_the_stop() {
    const PIECE: usize = 256 * 1024;
    let fx = Fixture::new(PIECE as u32, &[8 * PIECE as u64], 312);
    let slow = Faults {
        rate_bps: Some(PIECE as u64),
        ..Faults::default()
    };
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![seeder(&fx, slow).await]);
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let end = format!(" stream={}", r.id().0);
    read(&mut r, 3 * PIECE).await;
    line(&["stream paused", &end], 5).await;
    read(&mut r, 3 * PIECE).await;
    let paused = || {
        lines("stream paused")
            .iter()
            .filter(|l| l.ends_with(&end))
            .count()
    };
    assert_eq!(paused(), 1);
    eng.shutdown().await;
    assert_eq!(paused(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_film_is_named_by_its_stream() {
    let named = [("Secret.Movie.2026.mkv".to_owned(), 2 << 20)];
    let fx = Fixture::named(64 * 1024, &named, 305);
    let slow = Faults {
        rate_bps: Some(100 * 1024),
        ..Faults::default()
    };
    let peer = seeder(&fx, slow).await;
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![peer]);
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let reading = tokio::spawn(async move { read(&mut r, usize::MAX).await });
    let slow = line(&["connection too slow", &format!(" stream={id}")], 40).await;
    assert!(slow.contains("for smooth playback download_bps="), "{slow}");
    assert!(slow.contains(" file=0 stream="), "{slow}");
    assert!(!slow.contains("torrent="), "{slow}");
    reading.abort();
    eng.shutdown().await;
}

/// A player reads at the speed of the film, some seconds at a time, and once the
/// buffer is full the download is no faster than that: in a quiet part slower than the
/// film's average. This is no slow connection, as the peer can send twice as fast. When
/// it no longer can, it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_with_a_full_buffer_is_not_slow() {
    const SECOND: usize = 1 << 20;
    const LEN: usize = 60 * SECOND;
    let film = support::matroska(LEN, 48_000.0, 313);
    let fx = Fixture::with_data(64 * 1024, &[("film.mkv".to_owned(), LEN as u64)], film);
    let eng = Engine::start(EngineConfig {
        cache_bytes: 16 << 20,
        ..config(60_000)
    })
    .await;
    let fast = Faults {
        rate_bps: Some(2 * SECOND as u64),
        ..Faults::default()
    };
    let t = add(&eng, &fx, vec![seeder(&fx, fast).await]);
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let mut burst = tokio::time::interval(Duration::from_secs(5));
    for _ in 0..5 {
        burst.tick().await;
        read(&mut r, 5 * SECOND).await;
    }
    burst.tick().await;
    let needed = t.stream_statuses()[0].needed_bps;
    assert_eq!(needed, Some(SECOND as u64 * 5 / 4), "it is judged");
    let said = of(id);
    let slow = said.iter().any(|l| l.contains("connection too slow"));
    assert!(!slow, "{said:#?}");

    eng.set_rate_limits(SECOND as u64 / 2, 0);
    let reading = tokio::spawn(async move { read(&mut r, usize::MAX).await });
    line(&["connection too slow", &format!(" stream={id}")], 20).await;
    reading.abort();
    eng.shutdown().await;
}

/// Read a film of `rate` bytes/s as a player with a small buffer does, 200 ms at a time.
fn play(mut r: FileReader, rate: usize) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut part = tokio::time::interval(Duration::from_millis(200));
        part.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            part.tick().await;
            read(&mut r, rate / 5).await;
        }
    })
}

/// With large pieces in a small cache the buffer is low half of the time, and the peer
/// waits for the player nearly as long. Only what it sends when it is busy counts, also
/// while the web console asks for the telemetry every second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_with_large_pieces_is_not_slow() {
    const LEN: usize = 200 << 20;
    // The film needs 5 MiB/s.
    let film = support::matroska(LEN, 40_000.0, 315);
    let fx = Fixture::with_data(8 << 20, &[("film.mkv".to_owned(), LEN as u64)], film);
    let eng = Engine::start(EngineConfig {
        cache_bytes: 32 << 20,
        ..config(60_000)
    })
    .await;
    let fast = Faults {
        rate_bps: Some(8 << 20),
        ..Faults::default()
    };
    let t = add(&eng, &fx, vec![seeder(&fx, fast).await]);
    let r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let reading = play(r, 5 << 20);
    for _ in 0..25 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        t.telemetry().await.unwrap();
    }
    let stream = &t.stream_statuses()[0];
    assert_eq!(stream.needed_bps, Some(5 << 20), "it is judged");
    assert_ne!(stream.health, StreamHealth::TooSlow);
    let said = of(id);
    let slow = said.iter().any(|l| l.contains("connection too slow"));
    assert!(!slow, "{said:#?}");
    reading.abort();
    eng.shutdown().await;
}

/// Beside another open film the read-ahead is a single piece, less than what comes in a
/// second. Slow is slow there too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_film_with_a_short_read_ahead_is_named() {
    const LEN: usize = 100 << 20;
    // The film needs 5 MiB/s.
    let mut data = support::matroska(LEN, 20_000.0, 316);
    data.extend(support::matroska(LEN / 5, 20_000.0, 317));
    let files = [
        ("one.mkv".to_owned(), LEN as u64),
        ("two.mkv".to_owned(), LEN as u64 / 5),
    ];
    let fx = Fixture::with_data(4 << 20, &files, data);
    let eng = Engine::start(EngineConfig {
        cache_bytes: 32 << 20,
        ..config(60_000)
    })
    .await;
    let slow = Faults {
        rate_bps: Some(9 << 19),
        ..Faults::default()
    };
    let t = add(&eng, &fx, vec![seeder(&fx, slow).await]);
    let mut other = t.open(FileIdx(1), 0).unwrap();
    read(&mut other, 1).await;
    let r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let reading = play(r, 5 << 20);
    line(&["connection too slow", &format!(" stream={id}")], 20).await;
    reading.abort();
    eng.shutdown().await;
}

/// The player has little of its own, and stops for every piece.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_film_with_large_pieces_is_named() {
    const LEN: usize = 48 << 20;
    let film = support::matroska(LEN, 19_200.0, 314);
    let fx = Fixture::with_data(8 << 20, &[("film.mkv".to_owned(), LEN as u64)], film);
    let eng = Engine::start(EngineConfig {
        cache_bytes: 32 << 20,
        ..config(60_000)
    })
    .await;
    // The film needs 2.5 MiB/s.
    let slow = Faults {
        rate_bps: Some(2 << 20),
        ..Faults::default()
    };
    let t = add(&eng, &fx, vec![seeder(&fx, slow).await]);
    let r = t.open(FileIdx(0), 0).unwrap();
    let id = r.id().0;
    let reading = play(r, 5 << 19);
    line(&["connection too slow", &format!(" stream={id}")], 35).await;
    reading.abort();
    eng.shutdown().await;
}

/// Play the torrent's film from `at` until that is too slow, then close it. Returns
/// the stream's number.
async fn slow_from(t: &TorrentHandle, at: u64) -> u64 {
    let mut r = t.open(FileIdx(0), at).unwrap();
    let id = r.id().0;
    let reading = tokio::spawn(async move { read(&mut r, usize::MAX).await });
    let every = Duration::from_millis(20);
    tokio::time::timeout(Duration::from_secs(40), async {
        while t.stream_statuses()[0].health != StreamHealth::TooSlow {
            tokio::time::sleep(every).await;
        }
        reading.abort();
        while !t.stream_statuses().is_empty() {
            tokio::time::sleep(every).await;
        }
    })
    .await
    .expect("too slow, then closed");
    id
}

/// A film whose speed is near the one it needs gets too slow again and again, in a new
/// stream whenever the player connects again. That makes one line, and one with the
/// number of times: after a while, also when nobody watches by then, or when the
/// server stops.
#[tokio::test]
async fn a_film_that_is_slow_again_and_again_is_counted() {
    let slow = Faults {
        rate_bps: Some(100 * 1024),
        ..Faults::default()
    };
    let (one, two) = (
        Fixture::new(64 * 1024, &[4 << 20], 309),
        Fixture::new(64 * 1024, &[4 << 20], 310),
    );
    let eng = engine(60_000).await;
    let one = add(&eng, &one, vec![seeder(&one, slow).await]);
    let first = slow_from(&one, 0).await;
    let second = slow_from(&one, 1 << 20).await;
    let third = slow_from(&one, 2 << 20).await;
    let too_slow = |id| {
        let mut all = of(id);
        all.retain(|l| l.contains("connection too slow for smooth playback"));
        all
    };
    let said = too_slow(first);
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(!said[0].contains("times="), "{said:#?}");
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(301)).await;
    tokio::time::resume();
    let said = too_slow(first);
    assert_eq!(said.len(), 2, "{said:#?}");
    let sum = "for smooth playback times=3 within_s=";
    assert!(said[1].contains(sum), "{said:#?}");
    assert!(said[1].contains(" lowest_bps="), "{said:#?}");
    assert!(said[1].contains(" file=0 stream="), "{said:#?}");
    assert_eq!((too_slow(second), too_slow(third)), (vec![], vec![]));

    // Another film has lines of its own.
    let two = add(&eng, &two, vec![seeder(&two, slow).await]);
    let other = slow_from(&two, 0).await;
    slow_from(&two, 1 << 20).await;
    assert_eq!(too_slow(other).len(), 1);
    eng.shutdown().await;
    let said = too_slow(other);
    assert_eq!(said.len(), 2, "{said:#?}");
    assert!(said[1].contains(" times=2 "), "{said:#?}");
    assert_eq!(too_slow(first).len(), 2, "nothing left to say");
}

/// A pause that outlasts the warm phase drops the peers and what was read ahead. The
/// player goes on from its own buffer until they are back, so that is no slow
/// connection. One that stays without data is.
#[tokio::test]
async fn a_film_that_goes_on_after_a_long_pause_is_not_slow() {
    const SECOND: usize = 256 * 1024;
    let fx = Fixture::new(64 * 1024, &[24 << 20], 307);
    let (peer, open) = paused_seeder(&fx).await;
    let mut cfg = config(60_000);
    // Less than the film, so that it is not all in memory before the pause.
    cfg.cache_bytes = 16 << 20;
    let eng = Engine::start(cfg).await;
    let t = add(&eng, &fx, vec![peer]);
    open.send(true).unwrap();
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let end = format!(" stream={}", r.id().0);
    let slow = || {
        let all = lines("connection too slow");
        all.into_iter().filter(|l| l.ends_with(&end)).count()
    };
    let mut every = tokio::time::interval(Duration::from_millis(250));
    for _ in 0..24 {
        every.tick().await;
        read(&mut r, SECOND / 4).await;
    }
    let playing = &t.stream_statuses()[0];
    assert!(playing.needed_bps.is_some(), "it is judged: {playing:?}");

    for (back_after, warnings) in [(7, 0), (12, 1)] {
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(630)).await;
        tokio::time::resume();
        assert!(t.status().asleep);
        open.send(false).unwrap();
        let goes_on = tokio::time::Instant::now();
        let back = async {
            tokio::time::sleep_until(goes_on + Duration::from_secs(back_after)).await;
            open.send(true).unwrap();
        };
        tokio::join!(back, read(&mut r, 8 * SECOND));
        assert_eq!(slow(), warnings, "back after {back_after} s");
    }
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_banned_peer_is_not_named() {
    let fx = Fixture::new(64 * 1024, &[1024 * 1024], 306);
    let bad = Faults {
        corrupt_once: Some(3),
        ..Faults::default()
    };
    let peer = seeder(&fx, bad).await;
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![peer]);
    let mut r = t
        .open_range(FileIdx(0), 3 * 64 * 1024, 4 * 64 * 1024)
        .unwrap();
    read(&mut r, usize::MAX).await;
    let banned = line(&["peer banned"], 5).await;
    assert!(banned.ends_with(" piece=3"), "{banned}");
    assert!(!banned.contains("127.0.0.1"), "{banned}");
    eng.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_actor_panic_does_not_name_the_torrent() {
    let named = [("Secret.Movie.2026.mkv".to_owned(), 64 * 1024)];
    let fx = Fixture::named(64 * 1024, &named, 307);
    let eng = engine(60_000).await;
    let t = add(&eng, &fx, vec![]);
    t.inject_actor_panic();
    let panicked = line(&["torrent actor panicked"], 5).await;
    let end = ": torrent actor panicked panic=injected actor panic restart=true";
    assert!(panicked.ends_with(end), "{panicked}");
    eng.shutdown().await;
}

/// Five of six peers leave at once and nothing arrives, which the monitor takes for
/// a network change: it drops the last one too, and says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_network_change_during_playback_is_logged() {
    let fx = Fixture::new(256 * 1024, &[1024 * 1024], 308);
    let (stays, _shut) = paused_seeder(&fx).await;
    let mut peers = vec![stays];
    // On a runtime of their own, which takes them all away.
    let leaving = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    for _ in 0..5 {
        let fx = Fixture::new(256 * 1024, &[1024 * 1024], 308);
        let choking = Faults {
            never_unchoke: true,
            ..Faults::default()
        };
        let started = leaving.spawn(async move { seeder(&fx, choking).await });
        peers.push(started.await.unwrap());
    }
    let eng = engine(120_000).await;
    let t = add(&eng, &fx, peers);
    let mut r = t.open(FileIdx(0), 0).unwrap();
    let waiting = tokio::spawn(async move { read(&mut r, 1).await });
    let open = || {
        let peers = &t.counters().peers_open;
        peers.load(std::sync::atomic::Ordering::Relaxed)
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while open() < 6 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("six peers");
    // The monitor looks every 5 s: let it see them.
    tokio::time::sleep(Duration::from_millis(5500)).await;
    leaving.shutdown_background();
    let changed = line(&["network changed"], 15).await;
    assert!(
        changed.ends_with("network changed trigger=peer_loss dropped_peers=1"),
        "{changed}"
    );
    waiting.abort();
    eng.shutdown().await;
}
