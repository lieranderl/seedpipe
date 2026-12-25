use super::*;
use std::{
    ops::Bound,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use redb::{BackendError, StorageBackend};

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "seedpipe-redb-{}-{}-{name}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("seedpipe.redb")
}

fn record(byte: u8) -> TorrentRecord {
    TorrentRecord {
        info_hash: Id20::new([byte; 20]),
        name: format!("Show {byte}"),
        details: TorrentDetails::default(),
        added_at: 1_700_000_000 + u64::from(byte),
        trackers: vec!["udp://tracker.example:6969/announce".into()],
        piece_len: 4 << 20,
        pieces: 1250,
        files: vec![
            StoredFile {
                path: vec!["Season 1".into(), "E01.mkv".into()],
                len: 2_000_000_000,
                padding: false,
            },
            StoredFile {
                path: vec![".pad".into(), "0".into()],
                len: 1234,
                padding: true,
            },
        ],
        resume: vec![Resume {
            file: 0,
            offset: 123_456_789,
            at: 1_700_000_100,
            ..Resume::default()
        }],
        watched: Vec::new(),
    }
}

const MIB: usize = 1 << 20;

#[test]
fn record_round_trip_and_rejects_malformed() {
    let r = record(7);
    let b = encode(&r);
    assert_eq!(decode(&b), Some(r));
    // Every truncation fails cleanly, and so does trailing garbage.
    for n in 0..b.len() {
        assert_eq!(decode(&b[..n]), None, "truncated at {n}");
    }
    let mut longer = b.clone();
    longer.push(0);
    assert_eq!(decode(&longer), None);
    let mut future = b.clone();
    future[0] = 99;
    assert_eq!(decode(&future), None, "unknown versions are not misread");
    // A huge list length must not allocate or loop: it exceeds what is left.
    let mut huge = b;
    let off = 1 + 20 + 8 + 4 + 4;
    huge[off..off + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode(&huge), None);
}

#[test]
fn record_details_round_trip_and_remain_optional_in_legacy_records() {
    let mut record = record(8);
    let legacy = encode(&record);
    assert_eq!(legacy[0], RECORD_V1);
    assert_eq!(decode(&legacy).unwrap().details, TorrentDetails::default());
    record.details = TorrentDetails {
        category: TorrentCategory::None,
        title: Some("映画".into()),
        original_title: None,
        poster_url: Some("https://example.test/poster.jpg".into()),
        description_url: Some("https://example.test/film".into()),
    };
    let encoded = encode(&record);
    assert_eq!(encoded[0], RECORD_V2);
    assert_eq!(decode(&encoded), Some(record));
    for n in 0..encoded.len() {
        assert_eq!(decode(&encoded[..n]), None, "truncated at {n}");
    }
}

#[test]
fn categorized_records_round_trip_without_downgrading_the_store() {
    let path = tmp("categories");
    let store = RedbStore::open(&path, MIB).unwrap();
    let mut movie = record(10);
    movie.details.category = TorrentCategory::Movie;
    let bytes = encode(&movie);
    assert_eq!(bytes[0], RECORD_V3);
    assert_eq!(decode(&bytes), Some(movie.clone()));
    store.save_meta(&movie, b"categorized info").unwrap();
    let mut old = record(11);
    old.details.title = Some("Old record".into());
    assert_eq!(encode(&old)[0], RECORD_V2);
    store.save_meta(&old, b"old info").unwrap();
    assert_eq!(
        store.get_value("schema").unwrap().as_deref(),
        Some(&u32::from(RECORD_V3).to_le_bytes()[..])
    );
    assert_eq!(store.load_all().unwrap().torrents, vec![movie.clone(), old]);
    // A record with resume times needs, and raises the store to, schema 4.
    movie.set_resume_time(0, 1_000, None, 2);
    store.save_record(&movie).unwrap();
    store.flush().unwrap();
    assert_eq!(
        store.get_value("schema").unwrap().as_deref(),
        Some(&u32::from(RECORD_V4).to_le_bytes()[..])
    );
    // One with a container duration, to schema 5.
    movie.resume[0].container_duration_ms = Some(0);
    store.save_record(&movie).unwrap();
    store.flush().unwrap();
    assert_eq!(
        store.get_value("schema").unwrap().as_deref(),
        Some(&u32::from(RECORD_V5).to_le_bytes()[..])
    );
    // One with a watched file, to the newest.
    movie.set_watched(0, 3);
    store.save_record(&movie).unwrap();
    store.flush().unwrap();
    assert_eq!(
        store.get_value("schema").unwrap().as_deref(),
        Some(&SCHEMA.to_le_bytes()[..])
    );
}

#[test]
fn saves_survive_reopen_and_remove_is_durable() {
    let path = tmp("reopen");
    {
        let s = RedbStore::open(&path, MIB).unwrap();
        s.save_meta(&record(1), b"info-1").unwrap();
        s.save_meta(&record(2), b"info-2").unwrap();
        s.put_value("playback_key", &[9; 32]).unwrap();
        s.remove(&Id20::new([1; 20])).unwrap();
    }
    let s = RedbStore::open(&path, MIB).unwrap();
    let all = s.load_all().unwrap();
    assert_eq!(all.torrents, vec![record(2)]);
    assert_eq!(all.skipped, 0);
    assert_eq!(
        s.load_info(&Id20::new([2; 20])).unwrap().as_deref(),
        Some(&b"info-2"[..])
    );
    assert_eq!(s.load_info(&Id20::new([1; 20])).unwrap(), None);
    assert_eq!(s.get_value("playback_key").unwrap(), Some(vec![9; 32]));
    assert_eq!(s.get_value("missing").unwrap(), None);
}

#[test]
fn record_updates_are_kept_after_flush_and_never_resurrect() {
    let path = tmp("update");
    let mut r = record(3);
    {
        let s = RedbStore::open(&path, MIB).unwrap();
        s.save_meta(&r, b"info").unwrap();
        r.set_resume(Resume {
            file: 0,
            offset: 42,
            at: 1,
            ..Resume::default()
        });
        s.save_record(&r).unwrap();
        s.flush().unwrap();
        // Updating a removed record must not bring it back.
        s.save_record(&record(4)).unwrap();
        s.flush().unwrap();
    }
    let s = RedbStore::open(&path, MIB).unwrap();
    assert_eq!(s.load_all().unwrap().torrents, vec![r]);
}

#[test]
fn malformed_records_are_skipped_not_fatal() {
    let path = tmp("skip");
    {
        let s = RedbStore::open(&path, MIB).unwrap();
        s.save_meta(&record(5), b"i").unwrap();
        // A record under the wrong key and a garbage one.
        let db = s.db.read().unwrap();
        let w = db.as_ref().unwrap().begin_write().unwrap();
        {
            let mut t = w.open_table(TORRENTS).unwrap();
            t.insert([6u8; 20].as_slice(), encode(&record(5)).as_slice())
                .unwrap();
            t.insert([7u8; 20].as_slice(), [1u8, 2, 3].as_slice())
                .unwrap();
        }
        w.commit().unwrap();
    }
    let s = RedbStore::open(&path, MIB).unwrap();
    let all = s.load_all().unwrap();
    assert_eq!(all.torrents, vec![record(5)]);
    assert_eq!(all.skipped, 2);
}

#[test]
fn newer_schema_is_refused() {
    let path = tmp("schema");
    {
        let s = RedbStore::open(&path, MIB).unwrap();
        s.put_value("schema", &(SCHEMA + 1).to_le_bytes()).unwrap();
    }
    match RedbStore::open(&path, MIB) {
        Err(OpenError::NewerSchema { found, .. }) => assert_eq!(found, SCHEMA + 1),
        Err(e) => panic!("unexpected error: {e}"),
        Ok(_) => panic!("a newer schema must not open"),
    }
}

#[test]
fn second_open_reports_in_use() {
    let path = tmp("lock");
    let _first = RedbStore::open(&path, MIB).unwrap();
    match RedbStore::open(&path, MIB) {
        Err(OpenError::InUse(p)) => assert_eq!(p, path),
        Err(e) => panic!("unexpected error: {e}"),
        Ok(_) => panic!("a second writer must be refused"),
    }
}

#[test]
fn garbage_file_is_moved_aside() {
    let path = tmp("corrupt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, vec![0xAB; 64 * 1024]).unwrap();
    let (s, aside) = RedbStore::open_or_reset(&path, MIB).unwrap();
    let aside = aside.expect("the bad file is kept for inspection");
    assert!(aside.exists());
    assert!(s.load_all().unwrap().torrents.is_empty());
}

#[cfg(unix)]
#[test]
fn file_and_directory_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let path = tmp("perm");
    let _s = RedbStore::open(&path, MIB).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
}

#[test]
fn resume_times_round_trip_and_raise_the_schema() {
    let mut r = record(5);
    r.details.category = seedpipe_engine::TorrentCategory::Movie;
    assert!(r.set_resume_time(0, 1_234_000, Some(5_400_000), 1_700_000_200));
    let mut second = r.clone();
    second.resume.push(Resume {
        file: 1,
        offset: 7,
        at: 3,
        duration_ms: Some(60_000),
        ..Resume::default()
    });
    for rec in [r, second] {
        let bytes = encode(&rec);
        assert_eq!(bytes[0], 4, "times need record v4");
        assert_eq!(decode(&bytes), Some(rec.clone()));
        // Truncated or bad flags are rejected, not misread.
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
    }
    let mut cleared = record(6);
    cleared.set_resume_time(0, 10, None, 1);
    assert!(cleared.clear_resume(0));
    assert_eq!(encode(&cleared)[0], 1, "no times: the old encoding");
}

#[test]
fn container_durations_round_trip_in_record_v5() {
    let mut r = record(9);
    r.resume[0].container_duration_ms = Some(5_400_000);
    r.resume.push(Resume {
        file: 1,
        offset: 8,
        at: 4,
        position_ms: Some(1_000),
        duration_ms: Some(60_000),
        container_duration_ms: Some(0),
        ..Resume::default()
    });
    let bytes = encode(&r);
    assert_eq!(bytes[0], RECORD_V5);
    assert_eq!(decode(&bytes), Some(r.clone()));
    for n in 0..bytes.len() {
        assert_eq!(decode(&bytes[..n]), None, "truncated at {n}");
    }
    // A v4 record never carries bit 2.
    let mut v4 = r.clone();
    for x in &mut v4.resume {
        x.container_duration_ms = None;
    }
    let mut v4 = encode(&v4);
    assert_eq!(v4[0], RECORD_V4);
    // The last bytes: entry 0 flags, entry 1 flags, its two times.
    let flags = v4.len() - 1 - 1 - 8 - 8;
    assert_eq!(v4[flags], 0);
    v4[flags] = 4;
    assert_eq!(decode(&v4), None);
}

#[test]
fn watched_files_round_trip_in_record_v6_and_old_records_load_unwatched() {
    let mut r = record(12);
    let old = encode(&r);
    assert_eq!(old[0], RECORD_V1);
    assert!(
        decode(&old).unwrap().watched.is_empty(),
        "an old record loads as unwatched"
    );
    // Every older version loads unwatched too.
    r.resume[0].container_duration_ms = Some(1);
    let v5 = encode(&r);
    assert_eq!(v5[0], RECORD_V5);
    assert!(decode(&v5).unwrap().watched.is_empty());

    r.watched = vec![
        Watched {
            file: 0,
            at: 1_700_000_300,
        },
        Watched { file: 1, at: 7 },
    ];
    let bytes = encode(&r);
    assert_eq!(bytes[0], RECORD_V6);
    assert_eq!(decode(&bytes), Some(r.clone()));
    for n in 0..bytes.len() {
        assert_eq!(decode(&bytes[..n]), None, "truncated at {n}");
    }
    // A watched file alone (no times) still needs, and writes, v6.
    let mut plain = record(13);
    plain.resume.clear();
    plain.set_watched(0, 5);
    let bytes = encode(&plain);
    assert_eq!(bytes[0], RECORD_V6);
    assert_eq!(decode(&bytes), Some(plain.clone()));
    // Unwatching returns to the old encoding.
    assert!(plain.clear_watched(0));
    assert_eq!(encode(&plain)[0], RECORD_V1);

    // Through the store: an old record reopens unwatched, a watched one stays.
    let path = tmp("watched");
    {
        let store = RedbStore::open(&path, MIB).unwrap();
        store.save_meta(&record(14), b"old").unwrap();
        store.save_meta(&r, b"watched").unwrap();
    }
    let store = RedbStore::open(&path, MIB).unwrap();
    let loaded = store.load_all().unwrap();
    assert_eq!(loaded.skipped, 0);
    let by_hash = |b: u8| {
        loaded
            .torrents
            .iter()
            .find(|t| t.info_hash.0 == [b; 20])
            .unwrap()
    };
    assert!(by_hash(14).watched.is_empty());
    assert_eq!(by_hash(12).watched_at(0), Some(1_700_000_300));
}

/// The file, failing on demand as a full or missing drive does.
#[derive(Debug)]
struct Flaky {
    file: redb::backends::FileBackend,
    fail: Arc<AtomicBool>,
}

impl Flaky {
    fn check(&self) -> Result<(), BackendError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into());
        }
        Ok(())
    }
}

type Range = Bound<u64>;

impl StorageBackend for Flaky {
    fn len(&self) -> Result<u64, BackendError> {
        self.file.len()
    }
    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        self.file.read(offset, out)
    }
    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.check()?;
        self.file.set_len(len)
    }
    fn sync_data(&self) -> Result<(), BackendError> {
        self.check()?;
        self.file.sync_data()
    }
    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        self.check()?;
        self.file.write(offset, data)
    }
    fn close(&self) -> Result<(), BackendError> {
        self.file.close()
    }
    fn try_lock_range(&self, start: Range, end: Range) -> Result<bool, BackendError> {
        self.file.try_lock_range(start, end)
    }
    fn try_lock_shared_range(&self, start: Range, end: Range) -> Result<bool, BackendError> {
        self.file.try_lock_shared_range(start, end)
    }
    fn lock_range(&self, start: Range, end: Range) -> Result<(), BackendError> {
        self.file.lock_range(start, end)
    }
    fn lock_shared_range(&self, start: Range, end: Range) -> Result<(), BackendError> {
        self.file.lock_shared_range(start, end)
    }
    fn unlock_range(&self, start: Range, end: Range) -> Result<(), BackendError> {
        self.file.unlock_range(start, end)
    }
    fn query_lock_range(&self, start: Range, end: Range) -> Result<bool, BackendError> {
        self.file.query_lock_range(start, end)
    }
}

/// A store at `path` whose disk can be made to fail. It locks the file as ever,
/// so opening it again works only once it is closed.
fn flaky(path: &Path) -> (RedbStore, Arc<AtomicBool>) {
    drop(RedbStore::open(path, MIB).unwrap());
    let fail = Arc::new(AtomicBool::new(false));
    let (path, failing) = (path.to_owned(), fail.clone());
    let mut store = RedbStore::open(&path, MIB).unwrap();
    store.reopen = Box::new(move || {
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        redb::Builder::new()
            .set_cache_size(0)
            .create_with_backend(Flaky {
                file: redb::backends::FileBackend::new(file),
                fail: failing.clone(),
            })
    });
    store.open_again(&mut store.writer()).unwrap();
    (store, fail)
}

fn stopped_at(byte: u8, offset: u64) -> TorrentRecord {
    let mut record = record(byte);
    record.resume[0].offset = offset;
    record
}

#[test]
fn the_store_recovers_once_the_disk_does() {
    let path = tmp("recover");
    let (s, fail) = flaky(&path);
    s.save_meta(&record(1), b"info-1").unwrap();
    fail.store(true, Ordering::SeqCst);
    for _ in 0..3 {
        assert!(s.save_meta(&record(2), b"info-2").is_err());
        assert!(s.remove(&Id20::new([1; 20])).is_err());
        assert!(s.put_value("key", b"value").is_err());
    }
    fail.store(false, Ordering::SeqCst);
    // Reads need the file opened again too: nothing of it is cached here.
    assert_eq!(s.load_all().unwrap().torrents, vec![record(1)]);
    s.save_meta(&record(2), b"info-2").unwrap();
    s.put_value("key", b"value").unwrap();
    drop(s);
    let s = RedbStore::open(&path, MIB).unwrap();
    assert_eq!(s.load_all().unwrap().torrents, vec![record(1), record(2)]);
    let info = s.load_info(&Id20::new([2; 20])).unwrap();
    assert_eq!(info.as_deref(), Some(&b"info-2"[..]));
    assert_eq!(s.get_value("key").unwrap().as_deref(), Some(&b"value"[..]));
}

/// Marks go in one by one and count as saved once `flush` says so.
#[test]
fn flush_reports_updates_that_a_failed_write_dropped() {
    let path = tmp("dropped");
    let (s, fail) = flaky(&path);
    s.save_meta(&record(1), b"info-1").unwrap();
    s.save_record(&stopped_at(1, 42)).unwrap();
    fail.store(true, Ordering::SeqCst);
    assert!(s.put_value("key", b"value").is_err());
    fail.store(false, Ordering::SeqCst);
    // This opens the file again, without the update above.
    s.put_value("key", b"value").unwrap();
    assert_eq!(s.load_all().unwrap().torrents, vec![record(1)]);
    assert!(s.flush().is_err());
    // Told once, the engine saves it again.
    s.save_record(&stopped_at(1, 42)).unwrap();
    s.flush().unwrap();
    drop(s);
    let s = RedbStore::open(&path, MIB).unwrap();
    assert_eq!(s.load_all().unwrap().torrents, vec![stopped_at(1, 42)]);
}

#[test]
fn a_missing_file_is_waited_for_not_replaced() {
    let path = tmp("missing");
    let away = path.with_extension("away");
    let s = RedbStore::open(&path, MIB).unwrap();
    s.save_meta(&record(1), b"info-1").unwrap();
    // As after a failed attempt to open it again.
    *s.db.write().unwrap() = None;
    std::fs::rename(&path, &away).unwrap();
    assert!(s.put_value("key", b"value").is_err());
    assert!(s.load_all().is_err());
    assert!(!path.exists(), "no empty store in its place");
    std::fs::rename(&away, &path).unwrap();
    assert_eq!(s.load_all().unwrap().torrents, vec![record(1)]);
    s.put_value("key", b"value").unwrap();
}
