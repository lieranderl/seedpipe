//! Persistence in the engine (DESIGN §11.1): saving added torrents, restoring them
//! lazily, resume positions and the background writer.
//!
//! A restored torrent is only a [`TorrentRecord`] (name, file list, resume) until
//! it is first used: no scheduler, store, actor or piece hashes. [`Engine::torrent`]
//! loads its info dictionary from the store, verifies it and starts it.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use seedpipe_types::{FileIdx, ReaderId};
use seedpipe_wire::Id20;
use tokio_util::sync::CancellationToken;

use crate::{
    AddOptions, Engine, EngineError, EngineInner, Link, Meta, MetaStore, StoreError, StoredFile,
    StreamStatus, TorrentDetails, TorrentHandle, TorrentRecord, TorrentStatus, lock, store::Resume,
};

/// Sampling period of resume positions (in memory only).
const SAMPLE_EVERY: Duration = Duration::from_secs(2);
/// The background writer looks this often for records to save.
const WRITE_EVERY: u32 = 15; // samples: 30 s

// Each save is a synced commit of 20 KiB and more, and routers and TV boxes keep
// the store on flash. So a changed position waits: for `EngineConfig::save_every`
// while it keeps moving, and for one of these once it stands still. The end of
// playback and a jump are saved early: whoever closes a film may switch the
// device off next.

/// With a stream open, a position that stood still this long is a pause: longer
/// than a player goes between filling its buffer.
const SAVE_PAUSED: Duration = Duration::from_secs(2 * 60);
/// With no stream open, one that stood still this long has stopped: longer than
/// the web player goes between reports, or a seek takes to reconnect.
const SAVE_STOPPED: Duration = Duration::from_secs(30);
/// An early save comes no sooner after the last one: some players close their
/// stream between requests, and two viewers of a file take turns.
const SAVES_APART: Duration = Duration::from_secs(2 * 60);
/// A position this far behind the stored one, or this much further ahead of it
/// than playing on at normal speed gets in `save_every`, has jumped. Lampa takes
/// the server's position when it is ahead of its own, so after a power cut an
/// older save would undo a rewind there too.
const JUMP: Duration = Duration::from_secs(60);

/// Reports of a file closer together than this come from a player that reports
/// as it plays (the web player every 12 s, Lampa every 2 minutes), not from
/// one that stopped.
const REPORTS_APART: Duration = Duration::from_secs(3 * 60);
/// Until this run has saved the DHT's routing table, it tries this often.
const DHT_CHECK_EVERY: u32 = 150; // samples: 5 min
/// After that the table is saved this often, and at shutdown.
const DHT_SAVE_EVERY: Duration = Duration::from_secs(24 * 3600);

/// Since when a loaded torrent has been idle, and its reader count then: a
/// stream opened in between (even one that closed again) restarts the wait.
pub(crate) struct Idle {
    pub(crate) since: Instant,
    pub(crate) opened: u64,
}
/// A stream counts for resume once it has been open this long and served this much:
/// players probe the index and the tail with short reads that must not move it.
const RESUME_MIN_AGE: Duration = Duration::from_secs(10);
const RESUME_MIN_SERVED: u64 = 4 << 20;
/// A player that has read nothing for this long is as good as gone for resume,
/// though its stream may stay open for hours. It must not undo what is played,
/// told or cleared elsewhere meanwhile, and where it goes on counts anew.
const LONG_PAUSE: Duration = Duration::from_secs(5 * 60);

pub(crate) struct RecState {
    /// Shared with whoever lists or saves it, file list and all. A change
    /// (`Arc::make_mut`) copies it only while someone else still holds it.
    pub rec: Arc<TorrentRecord>,
    /// The store confirmed `save_meta`.
    pub persisted: bool,
    /// The files whose marks changed since the last write.
    pub unsaved: Vec<Unsaved>,
    /// The next write is due at once: one was started and never confirmed, or
    /// playback ended.
    pub owed: bool,
    /// Streams that were open when their file's mark was cleared (finished or
    /// forgotten). The sampler skips them, or a player still draining its
    /// connection would re-create a mark near the end; dropped once they close.
    pub cleared: Vec<ReaderId>,
    /// Streams that were open when a player reported a time. They are that
    /// player's, so the time stays wherever they go; dropped once they close.
    pub reporting: Vec<ReaderId>,
    /// The last report: file, time and duration. A player left paused repeats
    /// it, which must not undo what another has played since.
    pub last_report: Option<(u32, u64, Option<u64>)>,
    /// The files reported within [`REPORTS_APART`], and when each last was.
    pub reported_at: Vec<(u32, tokio::time::Instant)>,
    /// When this run last saved the marks.
    saved_at: Option<tokio::time::Instant>,
    /// Where each file resumes in the store.
    saved_times: HashMap<u32, Duration>,
}

impl RecState {
    fn new(rec: Arc<TorrentRecord>, persisted: bool) -> Self {
        Self {
            saved_times: resume_times(&rec),
            rec,
            persisted,
            unsaved: Vec::new(),
            owed: false,
            cleared: Vec::new(),
            reporting: Vec::new(),
            last_report: None,
            reported_at: Vec::new(),
            saved_at: None,
        }
    }

    /// The mark of `file` changed just now.
    fn touch(&mut self, file: u32) {
        let last = tokio::time::Instant::now();
        match self.unsaved.iter_mut().find(|u| u.file == file) {
            Some(unsaved) => unsaved.last = last,
            None => self.unsaved.push(Unsaved {
                file,
                since: last,
                last,
            }),
        }
    }

    /// The store has `saved`; marks that changed meanwhile stay unsaved. Only
    /// while the lifecycle lock is still held for that write: a later one that
    /// has begun is owed.
    fn confirm(&mut self, saved: &TorrentRecord) {
        self.persisted = true;
        self.owed = false;
        self.saved_at = Some(tokio::time::Instant::now());
        self.saved_times = resume_times(saved);
        let rec = &self.rec;
        self.unsaved.retain_mut(|u| {
            u.since = u.last;
            rec.mark(u.file) != saved.mark(u.file)
        });
    }

    /// A write of the marks failed, or has yet to be confirmed.
    fn owes(&self) -> bool {
        !self.persisted || self.owed
    }

    /// The store does not have the record as it is now.
    fn pending(&self) -> bool {
        self.owes() || !self.unsaved.is_empty()
    }

    /// How an update of `file` that must be in the store once it returns is
    /// saved; it may have found what it sets already there, but not yet saved.
    fn durably(&self, file: u32, changed: bool) -> Save {
        if changed || self.unsaved.iter().any(|u| u.file == file) {
            Save::Now
        } else {
            Save::Unchanged
        }
    }

    /// Whether the background writer saves the record now. `every`:
    /// [`EngineConfig::save_every`](crate::EngineConfig::save_every). `open`:
    /// whether a player has a stream of that file open.
    fn due(&self, every: Option<Duration>, open: impl Fn(u32) -> bool) -> bool {
        let rested = |u: &Unsaved, every| {
            let still = if open(u.file) {
                SAVE_PAUSED
            } else {
                SAVE_STOPPED
            };
            u.since.elapsed() >= every || u.last.elapsed() >= still
        };
        let due = |every| {
            self.unsaved.iter().any(|u| rested(u, every))
                || (self.may_save_early() && self.jumped(every))
        };
        self.owed || every.is_some_and(due)
    }

    /// Whether the last save is long enough ago for an early one ([`SAVES_APART`]).
    fn may_save_early(&self) -> bool {
        self.saved_at.is_none_or(|at| at.elapsed() >= SAVES_APART)
    }

    /// Whether an unsaved mark is far from what the store has ([`JUMP`]).
    fn jumped(&self, every: Duration) -> bool {
        let now = resume_times(&self.rec);
        self.unsaved.iter().any(|u| {
            // A file the store has no time for is at its beginning there.
            let saved = self.saved_times.get(&u.file).copied().unwrap_or_default();
            now.get(&u.file).is_some_and(|now| {
                saved.saturating_sub(*now) > JUMP
                    || now.saturating_sub(saved).saturating_sub(JUMP) > every
            })
        })
    }
}

/// Where each file with a mark resumes, as far as its time is known.
fn resume_times(rec: &TorrentRecord) -> HashMap<u32, Duration> {
    let time = |mark: &Resume| {
        let len = rec.files.get(mark.file as usize)?.len;
        Some((mark.file, Duration::from_millis(mark.time_ms(len)?)))
    };
    rec.resume.iter().filter_map(time).collect()
}

/// Changes to a file's mark that the store does not have: when the first of
/// them was, and the last.
#[derive(Clone, Copy)]
pub(crate) struct Unsaved {
    file: u32,
    since: tokio::time::Instant,
    last: tokio::time::Instant,
}

/// When an update of a record's marks has to be in the store.
enum Save {
    /// Nothing changed.
    Unchanged,
    /// With the background writer's next save.
    Later,
    /// Before the update returns.
    Now,
}

/// A file with a resume mark, for a "Continue watching" list
/// ([`Engine::continue_watching`]).
#[derive(Clone, Debug)]
pub struct ResumeItem {
    pub info_hash: Id20,
    /// The torrent's own name.
    pub name: String,
    pub details: TorrentDetails,
    /// How many real (non-padding) files the torrent has.
    pub files: usize,
    pub file: u32,
    pub path: Vec<String>,
    pub len: u64,
    pub mark: Resume,
}

/// A torrent the engine knows: running, or stored and not loaded yet.
#[derive(Clone)]
pub enum Entry {
    Active(TorrentHandle),
    Stored(Arc<TorrentRecord>),
}

impl Entry {
    /// Whether the torrent is loaded and temporary ([`TorrentHandle::is_temporary`]).
    pub fn is_temporary(&self) -> bool {
        matches!(self, Self::Active(t) if t.is_temporary())
    }

    pub fn info_hash(&self) -> Id20 {
        match self {
            Self::Active(t) => t.info_hash(),
            Self::Stored(r) => r.info_hash,
        }
    }

    pub fn details(&self) -> TorrentDetails {
        match self {
            Self::Active(t) => lock(&t.inner.details).clone(),
            Self::Stored(r) => r.details.clone(),
        }
    }

    pub fn total_len(&self) -> u64 {
        match self {
            Self::Active(t) => t.meta().geometry.total_len(),
            Self::Stored(r) => r.total_len(),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Active(t) => &t.meta().name,
            Self::Stored(r) => &r.name,
        }
    }

    /// Files in torrent order (index = `FileIdx`).
    pub fn files(&self) -> Vec<StoredFile> {
        match self {
            Self::Active(t) => t.meta().files.iter().map(StoredFile::from).collect(),
            Self::Stored(r) => r.files.clone(),
        }
    }

    /// Files a listing shows (padding files left out), without copying paths.
    pub fn file_count(&self) -> usize {
        match self {
            Self::Active(t) => t.meta().files.iter().filter(|f| !f.padding).count(),
            Self::Stored(r) => r.files.iter().filter(|f| !f.padding).count(),
        }
    }

    /// Tracker URLs from the magnet link or .torrent file, in their original order.
    pub fn trackers(&self) -> &[String] {
        match self {
            Self::Active(t) => &t.meta().trackers,
            Self::Stored(r) => &r.trackers,
        }
    }

    pub fn file(&self, index: u32) -> Option<StoredFile> {
        match self {
            Self::Active(t) => t.meta().files.get(index as usize).map(StoredFile::from),
            Self::Stored(r) => r.files.get(index as usize).cloned(),
        }
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Active(_))
    }

    /// A status snapshot; a stored torrent is asleep with nothing resident.
    pub fn status(&self) -> TorrentStatus {
        match self {
            Self::Active(t) => t.status(),
            Self::Stored(r) => TorrentStatus {
                info_hash: r.info_hash,
                name: r.name.clone(),
                peers: 0,
                connected_seeders: 0,
                known_peers: 0,
                asleep: true,
                peer_target: 0,
                bytes_received: 0,
                bytes_sent: 0,
                dup_bytes: 0,
                pieces_verified: 0,
                pieces_failed: 0,
                pieces_resident: 0,
                pieces_total: r.pieces,
                health: crate::StreamHealth::Unknown,
                streams: Vec::new(),
                error: None,
            },
        }
    }
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Engine {
    /// Load every stored torrent's record (not its metadata). Returns how many.
    pub async fn restore(&self) -> Result<usize, StoreError> {
        if !self.inner.persistent {
            return Ok(0);
        }
        let _lifecycle = self.inner.wake.lock().await;
        let restored = self.blocking(|s| s.load_all()).await?;
        if restored.skipped > 0 {
            tracing::error!(
                skipped = restored.skipped,
                "stored torrents could not be read"
            );
        }
        let active: std::collections::HashSet<Id20> =
            self.list().iter().map(TorrentHandle::info_hash).collect();
        let mut records = lock(&self.inner.records);
        let mut n = 0;
        for mut rec in restored.torrents {
            if active.contains(&rec.info_hash) {
                continue;
            }
            // Posters saved before the address was dropped on adding: the next
            // flush writes the clean record.
            let cleaned = rec.details.remove_poster_email();
            let state = records
                .entry(rec.info_hash)
                .or_insert_with(|| RecState::new(Arc::new(rec), true));
            state.owed |= cleaned;
            n += 1;
        }
        Ok(n)
    }

    /// A running torrent or a stored one, without loading it.
    pub fn entry(&self, info_hash: &Id20) -> Option<Entry> {
        if let Some(t) = self.get(info_hash) {
            return Some(Entry::Active(t));
        }
        lock(&self.inner.records)
            .get(info_hash)
            .map(|s| Entry::Stored(s.rec.clone()))
    }

    /// Every running and stored torrent, without loading any or copying their
    /// file lists.
    pub fn entries(&self) -> Vec<Entry> {
        let active = self.list();
        let ids: std::collections::HashSet<Id20> =
            active.iter().map(TorrentHandle::info_hash).collect();
        let mut out: Vec<Entry> = active.into_iter().map(Entry::Active).collect();
        out.extend(
            lock(&self.inner.records)
                .values()
                .filter(|s| !ids.contains(&s.rec.info_hash))
                .map(|s| Entry::Stored(s.rec.clone())),
        );
        out
    }

    /// A torrent's name, its details and how many of its real (non-padding)
    /// files `keep` accepts by file name, without copying its file list.
    pub fn file_summary(
        &self,
        info_hash: &Id20,
        keep: impl Fn(&str) -> bool,
    ) -> Option<(String, TorrentDetails, usize)> {
        let kept = |name: Option<&String>| name.is_some_and(|name| keep(name));
        if let Some(t) = self.get(info_hash) {
            let meta = t.meta();
            let count = meta
                .files
                .iter()
                .filter(|f| !f.padding && kept(f.path.last()))
                .count();
            return Some((meta.name.clone(), lock(&t.inner.details).clone(), count));
        }
        let records = lock(&self.inner.records);
        let rec = &records.get(info_hash)?.rec;
        let count = rec
            .files
            .iter()
            .filter(|f| !f.padding && kept(f.path.last()))
            .count();
        Some((rec.name.clone(), rec.details.clone(), count))
    }

    /// When `entry` was added, in Unix seconds: its record's time when it has
    /// one, else when this process registered it.
    pub fn added_at(&self, entry: &Entry) -> u64 {
        match entry {
            Entry::Stored(r) => r.added_at,
            Entry::Active(t) => lock(&self.inner.records)
                .get(&t.info_hash())
                .map_or(t.inner.added_at, |s| s.rec.added_at),
        }
    }

    /// The stored record of a torrent (resume positions), if persisted.
    pub fn record(&self, info_hash: &Id20) -> Option<Arc<TorrentRecord>> {
        lock(&self.inner.records)
            .get(info_hash)
            .map(|s| s.rec.clone())
    }

    /// Files with a resume mark still in progress ([`Resume::in_progress`])
    /// and not watched ([`TorrentRecord::watched_at`]: a peek at a watched
    /// file does not bring it back) across the library, newest first (by
    /// `at`), at most `limit`. Read from
    /// the in-memory records under one lock: no store reads, no actor messages,
    /// and only the returned items are cloned.
    pub fn continue_watching(&self, limit: usize) -> Vec<ResumeItem> {
        let records = lock(&self.inner.records);
        let mut marks: Vec<(u64, Id20, u32)> = records
            .values()
            .flat_map(|s| {
                s.rec.resume.iter().filter_map(|mark| {
                    let file = s.rec.files.get(mark.file as usize)?;
                    (!file.padding
                        && mark.in_progress(file.len)
                        && s.rec.watched_at(mark.file).is_none())
                    .then_some((mark.at, s.rec.info_hash, mark.file))
                })
            })
            .collect();
        marks.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        marks.truncate(limit);
        marks
            .into_iter()
            .filter_map(|(_, ih, file)| {
                let rec = &records.get(&ih)?.rec;
                let stored = rec.files.get(file as usize)?;
                Some(ResumeItem {
                    info_hash: ih,
                    name: rec.name.clone(),
                    details: rec.details.clone(),
                    files: rec.files.iter().filter(|f| !f.padding).count(),
                    file,
                    path: stored.path.clone(),
                    len: stored.len,
                    mark: rec.resume_of(file)?,
                })
            })
            .collect()
    }

    /// Whether the store confirmed the torrent. `None` without a store or for an
    /// unknown torrent.
    pub fn persisted(&self, info_hash: &Id20) -> Option<bool> {
        if !self.inner.persistent {
            return None;
        }
        lock(&self.inner.records)
            .get(info_hash)
            .map(|s| s.persisted)
    }

    /// How many torrents the store holds records for, loaded or not.
    pub fn stored_count(&self) -> usize {
        lock(&self.inner.records).len()
    }

    /// Records not yet durable: never saved, or with resume changes pending.
    pub fn pending_records(&self) -> usize {
        lock(&self.inner.records)
            .values()
            .filter(|s| s.pending())
            .count()
    }

    /// Count a store write of torrent state for `/metrics`. That such writes
    /// fail is logged here for all of them, as [`Outage`](seedpipe_types::Outage)
    /// says: a full disk fails each one, for days.
    fn note_write<T>(&self, result: &Result<T, StoreError>) {
        match result {
            Ok(_) => self.note_saved(),
            Err(error) => self.note_failed(1, error),
        }
    }

    fn note_saved(&self) {
        let over = lock(&self.inner.saving).worked(running_now());
        tell_saving(over);
        self.inner
            .metrics
            .store_last_save
            .fetch_max(unix_now(), std::sync::atomic::Ordering::Relaxed);
    }

    /// Say that such writes work again also when there is nothing to write.
    fn note_quiet(&self) {
        let over = lock(&self.inner.saving).over(running_now());
        tell_saving(over);
    }

    fn note_failed(&self, writes: u64, error: &StoreError) {
        if let Some(failing) = lock(&self.inner.saving).failed(running_now()) {
            tracing::error!(%error, failing_s = failing.map(|d| d.as_secs()), "cannot save torrents; will retry");
        }
        self.inner
            .metrics
            .store_write_failures
            .fetch_add(writes, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn is_stored(&self, info_hash: &Id20) -> bool {
        lock(&self.inner.records).contains_key(info_hash)
    }

    /// The running torrent, loading a stored one first (from the store; from the
    /// swarm if its stored metadata is missing or does not verify).
    pub async fn torrent(&self, info_hash: &Id20) -> Result<TorrentHandle, EngineError> {
        if let Some(t) = self.get(info_hash) {
            return Ok(t);
        }
        if !self.is_stored(info_hash) {
            return Err(EngineError::NotFound);
        }
        let lifecycle = self.inner.wake.clone().lock_owned().await;
        self.load_torrent(info_hash, lifecycle).await
    }

    /// The live handle for `t`'s torrent: `t` itself while it runs, or the
    /// torrent loaded again when an idle unload took it after the caller got it
    /// (CDX-6), so a stream racing the unload still opens. `NotFound` once it was
    /// removed.
    pub async fn reload(&self, t: &TorrentHandle) -> Result<TorrentHandle, EngineError> {
        if !t.inner.closing.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(t.clone());
        }
        self.torrent(&t.info_hash()).await
    }

    pub(crate) async fn load_torrent(
        &self,
        info_hash: &Id20,
        lifecycle: tokio::sync::OwnedMutexGuard<()>,
    ) -> Result<TorrentHandle, EngineError> {
        if let Some(t) = self.get(info_hash) {
            return Ok(t);
        }
        let rec = self.record(info_hash).ok_or(EngineError::NotFound)?;
        let ih = *info_hash;
        let loaded = self.blocking(move |s| s.load_info(&ih)).await;
        let meta = match loaded {
            Ok(Some(info)) => {
                Meta::from_info(ih, &info, rec.trackers.clone()).map_err(|e| e.to_string())
            }
            Ok(None) => Err("not in the store".to_owned()),
            Err(e) => Err(e.to_string()),
        };
        let (meta, rec, repair, lifecycle) = match meta {
            Ok(meta) => (meta, rec, false, lifecycle),
            Err(why) => {
                // Network recovery can take seconds. Let other torrents progress.
                drop(lifecycle);
                tracing::warn!(info_hash = %ih.as_string(), %why, "stored metadata unusable; fetching it from peers");
                let link = Link::Magnet {
                    info_hash: ih,
                    trackers: rec.trackers.clone(),
                };
                let meta = self.resolve_meta(&link, &AddOptions::default()).await?;
                let lifecycle = self.inner.wake.clone().lock_owned().await;
                if let Some(t) = self.get(info_hash) {
                    return Ok(t);
                }
                let rec = self.record(info_hash).ok_or(EngineError::NotFound)?;
                (meta, rec, true, lifecycle)
            }
        };
        let sources = self
            .sources(&meta.trackers, &AddOptions::default(), meta.private)
            .await;
        let details = rec.details.clone();
        let repair = repair.then(|| (rec, meta.info_bytes.to_vec()));
        let t = match self.add_with_details(
            Arc::new(meta),
            AddOptions {
                peers: Vec::new(),
                sources,
                temporary: false,
            },
            details,
        ) {
            Ok(t) => t,
            Err(EngineError::Exists) => self.get(&ih).ok_or(EngineError::Busy)?,
            Err(e) => return Err(e),
        };
        if let Some((rec, info)) = repair
            && let Err(error) = {
                let written = self
                    .blocking(move |s| {
                        let _lifecycle = lifecycle;
                        s.save_meta(&rec, &info)
                    })
                    .await;
                self.note_write(&written);
                written
            }
        {
            // `note_write` has told it.
            tracing::debug!(info_hash = %ih.as_string(), %error, "could not repair stored metadata");
        }
        Ok(t)
    }

    /// Save a newly added torrent (durable before this returns, unless it fails).
    pub(crate) async fn persist_new(&self, t: &TorrentHandle) {
        if !self.inner.persistent || t.is_temporary() {
            return;
        }
        let ih = t.info_hash();
        let mut rec = TorrentRecord::from_meta(t.meta(), unix_now());
        rec.details = lock(&t.inner.details).clone();
        let rec = Arc::new(rec);
        lock(&self.inner.records).insert(ih, RecState::new(rec.clone(), false));
        let meta = t.meta().clone();
        let saved = self
            .blocking(move |s| s.save_meta(&rec, &meta.info_bytes))
            .await;
        self.note_write(&saved);
        let ok = match saved {
            Ok(()) => true,
            Err(e) => {
                // `note_write` has told it.
                tracing::debug!(info_hash = %ih.as_string(), error = %e, "could not save torrent; will retry");
                false
            }
        };
        if let Some(s) = lock(&self.inner.records).get_mut(&ih) {
            s.persisted = ok;
        }
    }

    /// Update display information while keeping the torrent and its readers intact.
    pub async fn edit_details(
        &self,
        info_hash: Id20,
        edit: impl FnOnce(&mut TorrentDetails) + Send + 'static,
    ) -> Result<Entry, EngineError> {
        let engine = self.clone();
        // A client disconnect must not split the durable write from the in-memory update.
        tokio::spawn(async move { engine.commit_details(info_hash, edit).await })
            .await
            .map_err(|_| EngineError::Busy)?
    }

    async fn commit_details(
        &self,
        info_hash: Id20,
        edit: impl FnOnce(&mut TorrentDetails),
    ) -> Result<Entry, EngineError> {
        let _lifecycle = self.inner.wake.lock().await;
        let active = self.get(&info_hash);
        // A temporary torrent's details live as long as it does.
        if !self.inner.persistent || active.as_ref().is_some_and(TorrentHandle::is_temporary) {
            let t = active.ok_or(EngineError::NotFound)?;
            edit(&mut lock(&t.inner.details));
            return Ok(Entry::Active(t));
        }

        let stored = lock(&self.inner.records)
            .get(&info_hash)
            .map(|state| (state.rec.clone(), state.persisted));
        let (mut record, persisted) = match stored {
            Some(stored) => stored,
            None => {
                let t = active.as_ref().ok_or(EngineError::NotFound)?;
                let mut record = TorrentRecord::from_meta(t.meta(), unix_now());
                record.details = lock(&t.inner.details).clone();
                (Arc::new(record), false)
            }
        };
        edit(&mut Arc::make_mut(&mut record).details);
        let metadata = if persisted {
            None
        } else {
            Some(active.as_ref().ok_or(EngineError::NotFound)?.meta().clone())
        };
        let saved = record.clone();
        let written = self
            .blocking(move |store| match metadata {
                Some(meta) => store.save_meta(&saved, &meta.info_bytes),
                None => store.save_record_durable(&saved),
            })
            .await;
        self.note_write(&written);
        written?;

        let entry = {
            let mut records = lock(&self.inner.records);
            let state = records
                .entry(info_hash)
                .or_insert_with(|| RecState::new(record.clone(), true));
            state.confirm(&record);
            Arc::make_mut(&mut state.rec).details = record.details.clone();
            match active {
                Some(t) => {
                    *lock(&t.inner.details) = state.rec.details.clone();
                    Entry::Active(t)
                }
                None => Entry::Stored(state.rec.clone()),
            }
        };
        Ok(entry)
    }

    /// Save the time a player reported for `file`. Near the end
    /// ([`stopped_at_end`]) the file counts as finished: its mark is cleared and
    /// it is marked watched instead. Durable when it returns, unless the player
    /// reports as it plays ([`REPORTS_APART`]): then the background writer saves
    /// it, soon after the reports end. While writes fail, each report tries again.
    /// Without [`save_every`](crate::EngineConfig::save_every) this, like every
    /// change of a mark, is saved at shutdown only.
    pub async fn set_resume_time(
        &self,
        info_hash: Id20,
        file: u32,
        position_ms: u64,
        duration_ms: Option<u64>,
    ) -> Result<(), EngineError> {
        let finished = duration_ms.is_some_and(|d| stopped_at_end(position_ms, d));
        let position_ms = duration_ms.map_or(position_ms, |d| position_ms.min(d));
        let now = unix_now();
        let open = self.open_streams(&info_hash, file);
        // Note where the stream is now, so its last samples (a player draining its
        // connection) read as "not moved" and keep the reported time, and where the
        // picture is: that is where playback goes on. A prebuffer is no player.
        let live = open
            .iter()
            .filter(|st| !st.prebuffer)
            .map(|st| st.pos)
            .max();
        let place = self
            .get(&info_hash)
            .and_then(|t| t.place_of(FileIdx(file), position_ms))
            .map(|place| place.start);
        let (quiet, reporting) = if finished {
            (open, Vec::new())
        } else {
            (Vec::new(), open)
        };
        self.update_resume(info_hash, file, quiet, move |state| {
            let rec = Arc::make_mut(&mut state.rec);
            if finished {
                let changed = finish(rec, file, now);
                return state.durably(file, changed);
            }
            let report = Some((file, position_ms, duration_ms));
            let before = std::mem::replace(&mut state.last_report, report);
            let recent = &mut state.reported_at;
            recent.retain(|(_, at)| at.elapsed() < REPORTS_APART);
            let reports = recent.len();
            recent.retain(|(reported, _)| *reported != file);
            let playing = recent.len() < reports;
            recent.push((file, tokio::time::Instant::now()));
            let save = |state: &RecState, changed| match (playing, changed) {
                (true, true) => Save::Later,
                (true, false) => Save::Unchanged,
                (false, _) => state.durably(file, changed),
            };
            if before == report && rec.resume_of(file).is_some() {
                return save(state, false);
            }
            for st in reporting {
                if !state.reporting.contains(&st.id) {
                    state.reporting.push(st.id);
                }
            }
            let mut changed = rec.set_resume_time(file, position_ms, duration_ms, now);
            let len = rec.files.get(file as usize).map_or(0, |f| f.len);
            if let Some(mark) = rec.resume.iter_mut().find(|r| r.file == file) {
                if live.is_some() {
                    mark.seen = now;
                }
                changed |= mark.note_place(place, live, len);
            }
            save(state, changed)
        })
        .await
    }

    /// Forget where `file` stopped and that it was watched. Durable when it
    /// returns.
    pub async fn clear_resume(&self, info_hash: Id20, file: u32) -> Result<(), EngineError> {
        let open = self.open_streams(&info_hash, file);
        self.update_resume(info_hash, file, open, move |state| {
            let changed = Arc::make_mut(&mut state.rec).forget(file);
            state.durably(file, changed)
        })
        .await
    }

    /// Mark `file` watched, as when a player finishes it (its resume mark is
    /// cleared), or unwatched (a mark at the end goes too). Open streams of the
    /// file stop counting for resume, so a player still draining its connection
    /// does not undo it. Durable when it returns.
    pub async fn set_watched(
        &self,
        info_hash: Id20,
        file: u32,
        watched: bool,
    ) -> Result<(), EngineError> {
        let now = unix_now();
        let open = self.open_streams(&info_hash, file);
        self.update_resume(info_hash, file, open, move |state| {
            let rec = Arc::make_mut(&mut state.rec);
            let changed = if watched {
                finish(rec, file, now)
            } else {
                rec.clear_watched(file)
            };
            state.durably(file, changed)
        })
        .await
    }

    /// Whether the engine keeps torrents and resume positions in a store.
    pub fn is_persistent(&self) -> bool {
        self.inner.persistent
    }

    /// Why persistence is off although it was wanted (the store failed to open).
    pub fn store_error(&self) -> Option<&str> {
        (!self.inner.persistent)
            .then_some(self.inner.cfg.store_error.as_deref())
            .flatten()
    }

    /// Persistence as `/metrics` and the status report name it: `ok` (a store is
    /// open), `error` (one was wanted and failed to open) or `off`.
    pub fn persistence(&self) -> &'static str {
        match (self.inner.persistent, self.store_error()) {
            (true, _) => "ok",
            (false, Some(_)) => "error",
            (false, None) => "off",
        }
    }

    /// The open streams of `file`, without those paused for long ([`LONG_PAUSE`]).
    fn open_streams(&self, info_hash: &Id20, file: u32) -> Vec<StreamStatus> {
        let mut open = self
            .get(info_hash)
            .map_or_else(Vec::new, |t| t.stream_statuses());
        open.retain(|st| st.file.0 == file && st.idle < LONG_PAUSE);
        open
    }

    async fn update_resume(
        &self,
        info_hash: Id20,
        file: u32,
        quiet: Vec<StreamStatus>,
        change: impl FnOnce(&mut RecState) -> Save,
    ) -> Result<(), EngineError> {
        if !self.inner.persistent {
            return Err(EngineError::Store(StoreError(
                "persistence is off, so resume positions are not kept".into(),
            )));
        }
        if self.get(&info_hash).is_some_and(|t| t.is_temporary()) {
            return Err(EngineError::Temporary);
        }
        // Owned, and moved into the write: a caller that goes away mid-write
        // must not let a newer update start (and finish) before this write does.
        let lifecycle = self.inner.wake.clone().lock_owned().await;
        let (record, persisted) = {
            let mut records = lock(&self.inner.records);
            let state = records.get_mut(&info_hash).ok_or(EngineError::NotFound)?;
            let real = state
                .rec
                .files
                .get(file as usize)
                .is_some_and(|f| !f.padding);
            if !real {
                return Err(EngineError::NoSuchFile);
            }
            // Even when there was no mark to clear: a sample could add one.
            state.cleared.extend(quiet.into_iter().map(|st| st.id));
            // The shutdown cancels first and then saves what is pending, under
            // the lock held here: what comes after that has no later save.
            let stopping = self.inner.cancel.is_cancelled();
            let save = match change(state) {
                Save::Later if stopping => Save::Now,
                Save::Now if self.inner.cfg.save_every.is_none() && !stopping => Save::Later,
                save => save,
            };
            // After a write that failed, even a change that could wait, or a
            // retry that changes nothing, answers only once it is durable.
            let wait = !state.owes();
            match save {
                Save::Unchanged if wait => return Ok(()),
                Save::Later if wait => {
                    state.touch(file);
                    return Ok(());
                }
                _ => {
                    state.touch(file);
                    state.owed = true;
                }
            }
            (state.rec.clone(), state.persisted)
        };
        // A record the store never confirmed goes in with its metadata.
        let metadata = if persisted {
            None
        } else {
            Some(
                self.get(&info_hash)
                    .ok_or(EngineError::NotFound)?
                    .meta()
                    .clone(),
            )
        };
        let saved = record.clone();
        let written = self
            .blocking(move |store| {
                match metadata {
                    Some(meta) => store.save_meta(&saved, &meta.info_bytes),
                    None => store.save_record_durable(&saved),
                }?;
                Ok(lifecycle)
            })
            .await;
        self.note_write(&written);
        let _lifecycle = written?;
        if let Some(state) = lock(&self.inner.records).get_mut(&info_hash) {
            state.confirm(&record);
        }
        Ok(())
    }

    pub(crate) fn forget_record(&self, info_hash: &Id20) {
        lock(&self.inner.records).remove(info_hash);
    }

    pub(crate) async fn unstore(&self, ih: Id20) -> Result<(), StoreError> {
        let removed = self.blocking(move |s| s.remove(&ih)).await;
        self.note_write(&removed);
        removed
    }

    /// Forget a removed torrent's known peers; after it stopped, which saves them.
    pub(crate) async fn forget_known_peers(&self, ih: Id20) {
        if let Some(held) = &self.inner.held_peers
            && let Some(lists) = held.lock().await.as_mut()
        {
            lists.remove(&ih);
        }
        // A hint only: a leftover entry just costs a few bytes.
        let _ = self
            .blocking(move |s| s.put_value(&crate::known_peers::key(&ih), &[]))
            .await;
    }

    /// Save the known peers held until now. From here on each torrent saves its
    /// own as it stops, without waiting for the others' trackers.
    pub(crate) async fn save_held_peers(&self) {
        let Some(held) = &self.inner.held_peers else {
            return;
        };
        // Until they are written: the torrents are stopping already.
        let mut lists = held.lock().await;
        let held: Vec<(String, Vec<u8>)> = lists
            .take()
            .into_iter()
            .flatten()
            .map(|(ih, bytes)| (crate::known_peers::key(&ih), bytes))
            .collect();
        if held.is_empty() || !self.inner.persistent {
            return;
        }
        let saved = self
            .blocking(move |s| {
                let values: Vec<(&str, &[u8])> = held
                    .iter()
                    .map(|(key, bytes)| (key.as_str(), bytes.as_slice()))
                    .collect();
                s.put_values(&values)
            })
            .await;
        if let Err(error) = saved {
            tracing::debug!(%error, "could not save known peers");
        }
    }

    /// Note where long-running streams are, in memory.
    pub(crate) fn sample_resume(&self) {
        let now = unix_now();
        let active = self.list();
        let mut records = lock(&self.inner.records);
        for t in active {
            let Some(s) = records.get_mut(&t.info_hash()) else {
                continue;
            };
            let mut streams = t.snapshot_streams(true);
            streams.retain(|st| st.idle < LONG_PAUSE);
            for ids in [&mut s.cleared, &mut s.reporting] {
                ids.retain(|id| streams.iter().any(|st| st.id == *id));
            }
            let before: Vec<_> = streams.iter().map(|st| s.rec.mark(st.file.0)).collect();
            for st in &streams {
                if st.age >= RESUME_MIN_AGE
                    && !s.cleared.contains(&st.id)
                    && st.served >= RESUME_MIN_SERVED
                {
                    Arc::make_mut(&mut s.rec).set_resume(Resume {
                        file: st.file.0,
                        offset: st.pos,
                        at: now,
                        reported: s.reporting.contains(&st.id).then_some(st.pos),
                        seen: now,
                        ..Resume::default()
                    });
                }
            }
            // After all of them: two paused streams of a file take turns, and
            // leave its mark where it was.
            for (st, before) in streams.iter().zip(before) {
                if s.rec.mark(st.file.0) != before {
                    s.touch(st.file.0);
                }
            }
            // Times reported before the film's index was read, and by an earlier
            // version, which noted where the player's stream was.
            let off = |mark: &Resume| {
                mark.duration()?;
                let place = t.place_of(FileIdx(mark.file), mark.position_ms?)?.start;
                (place != mark.offset).then_some((mark.file, place))
            };
            let off: Vec<_> = s.rec.resume.iter().filter_map(off).collect();
            for (file, place) in off {
                let rec = Arc::make_mut(&mut s.rec);
                if let Some(mark) = rec.resume.iter_mut().find(|r| r.file == file) {
                    mark.reported = mark.reported.or(Some(mark.offset));
                    mark.offset = place;
                    s.touch(file);
                }
            }
        }
    }

    /// Read the container duration (MKV/WebM, MP4/MOV) of files whose resume mark
    /// has no duration, so a mark with only a byte offset (a player that reports
    /// nothing, like VLC) still yields a time. Only from pieces already in memory:
    /// never fetches and never blocks; a header not in memory is tried again on a
    /// later call. Each mark is read at most once (the answer, even "none", is
    /// kept in the record). `only` limits it to one torrent.
    pub fn probe_container_durations(&self, only: Option<&Id20>) {
        let wanted: Vec<(Id20, u32, u64)> = {
            let records = lock(&self.inner.records);
            records
                .values()
                .filter(|s| only.is_none_or(|ih| *ih == s.rec.info_hash))
                .flat_map(|s| {
                    s.rec
                        .resume
                        .iter()
                        .filter(|m| m.duration_ms.is_none() && m.container_duration_ms.is_none())
                        .filter_map(|m| {
                            Some((
                                s.rec.info_hash,
                                m.file,
                                s.rec.files.get(m.file as usize)?.len,
                            ))
                        })
                })
                .collect()
        };
        if wanted.is_empty() {
            return;
        }
        let mut found = Vec::new();
        for (ih, file, len) in wanted {
            // A torrent not loaded has nothing in memory.
            let Some(t) = self.get(&ih) else { continue };
            let idx = seedpipe_types::FileIdx(file);
            let probed =
                crate::container::duration_ms(len, &mut |off, buf| t.copy_resident(idx, off, buf));
            match probed {
                crate::container::Probed::Ms(ms) => found.push((ih, file, ms)),
                crate::container::Probed::Absent => found.push((ih, file, 0)),
                crate::container::Probed::Later => {}
            }
        }
        let mut records = lock(&self.inner.records);
        for (ih, file, ms) in found {
            if let Some(s) = records.get_mut(&ih)
                && let Some(mark) = Arc::make_mut(&mut s.rec)
                    .resume
                    .iter_mut()
                    .find(|m| m.file == file)
                && mark.container_duration_ms.is_none()
            {
                mark.container_duration_ms = Some(ms);
                s.touch(file);
            }
        }
    }

    /// Make the unsaved marks of torrents that fell asleep since the last call due
    /// at once. `awake`: those that were not idle then. Returns whether any are.
    fn playback_ended(&self, awake: &mut HashSet<Id20>) -> bool {
        let loaded = self.list();
        let now = loaded.iter().filter(|t| !t.is_idle());
        let before = std::mem::replace(awake, now.map(TorrentHandle::info_hash).collect());
        if self.inner.cfg.save_every.is_none() {
            return false;
        }
        let mut records = lock(&self.inner.records);
        let mut ended = false;
        for ih in before.difference(awake) {
            if let Some(s) = records.get_mut(ih)
                && !s.unsaved.is_empty()
                && s.may_save_early()
            {
                s.owed = true;
                ended = true;
            }
        }
        ended
    }

    /// Retry failed adds and make changed resume records durable: `all` of
    /// them, or those due ([`RecState::due`]).
    pub(crate) async fn persist_pending(&self, all: bool) {
        let lifecycle = self.inner.wake.clone().lock_owned().await;
        let every = self.inner.cfg.save_every;
        // Before the records' lock: an unload takes the registry's first.
        let mut playing: Vec<(Id20, u32)> = Vec::new();
        for t in self.list() {
            let open = t.stream_statuses().into_iter().filter(|st| !st.prebuffer);
            playing.extend(open.map(|st| (t.info_hash(), st.file.0)));
        }
        let (saves, updates): (Vec<_>, Vec<_>) = {
            let mut records = lock(&self.inner.records);
            (
                records
                    .values()
                    .filter(|s| !s.persisted)
                    .map(|s| s.rec.clone())
                    .collect(),
                records
                    .values_mut()
                    .filter(|s| s.persisted)
                    .filter(|s| {
                        let open = |file| playing.contains(&(s.rec.info_hash, file));
                        (all && s.pending()) || s.due(every, open)
                    })
                    .map(|s| {
                        s.owed = true;
                        s.rec.clone()
                    })
                    .collect(),
            )
        };
        let saves: Vec<_> = saves
            .into_iter()
            .filter_map(|rec| self.get(&rec.info_hash).map(|t| (rec, t.meta().clone())))
            .collect();
        if saves.is_empty() && updates.is_empty() {
            return;
        }
        let result = self
            .blocking(move |store| {
                let mut out = Outcome::default();
                for (rec, meta) in saves {
                    match store.save_meta(&rec, &meta.info_bytes) {
                        Ok(()) => out.saved.push(rec),
                        Err(e) => out.fail(e),
                    }
                }
                for rec in updates {
                    match store.save_record(&rec) {
                        Ok(()) => out.updated.push(rec),
                        Err(e) => out.fail(e),
                    }
                }
                if !out.updated.is_empty()
                    && let Err(e) = store.flush()
                {
                    out.updated.clear();
                    out.fail(e);
                }
                Ok((out, lifecycle))
            })
            .await;
        let (out, _lifecycle) = match result {
            Ok(out) => out,
            Err(e) => {
                self.note_failed(1, &e);
                return;
            }
        };
        if let Some(e) = &out.error {
            self.note_failed(out.failures, e);
        }
        if !out.saved.is_empty() || !out.updated.is_empty() {
            self.note_saved();
        }
        let mut records = lock(&self.inner.records);
        for rec in out.saved.into_iter().chain(out.updated) {
            if let Some(s) = records.get_mut(&rec.info_hash) {
                s.confirm(&rec);
            }
        }
    }

    /// Unload torrents idle ([`TorrentHandle::is_idle`]) for `idle_unload`
    /// whose record is durable (CDX-6). Looked at every sample: a few atomics
    /// and locks per loaded torrent.
    async fn unload_idle(&self, idle: &mut HashMap<Id20, Idle>) {
        let Some(after) = self.inner.cfg.idle_unload else {
            return;
        };
        let now = Instant::now();
        let mut due = Vec::new();
        let loaded = self.list();
        idle.retain(|ih, _| loaded.iter().any(|t| t.info_hash() == *ih));
        for t in loaded {
            let ih = t.info_hash();
            if !t.is_idle() {
                idle.remove(&ih);
                continue;
            }
            let opened = t.opened();
            let seen = idle.entry(ih).or_insert(Idle { since: now, opened });
            if seen.opened != opened {
                *seen = Idle { since: now, opened };
            }
            if now.duration_since(seen.since) >= after && self.persisted(&ih) == Some(true) {
                due.push((ih, opened));
            }
        }
        for (ih, opened) in due {
            idle.remove(&ih);
            self.unload(&ih, opened).await;
        }
    }

    /// Stop a loaded torrent and keep only its record, unless it was used since
    /// it was found idle (`opened` streams then). Its next use loads it again.
    async fn unload(&self, ih: &Id20, opened: u64) {
        let _lifecycle = self.inner.wake.lock().await;
        let handle = {
            let mut registry = self.registry_mut();
            let Some(t) = registry.get(ih) else { return };
            if !t.is_idle() || t.opened() != opened || self.persisted(ih) != Some(true) {
                return;
            }
            // Refuse new streams first, as removal does, then look again for one
            // that took its reader id before seeing `closing` (see `claim_reader`).
            t.inner
                .closing
                .store(true, std::sync::atomic::Ordering::SeqCst);
            if t.opened() != opened {
                t.inner
                    .closing
                    .store(false, std::sync::atomic::Ordering::SeqCst);
                return;
            }
            let handle = registry.remove(ih);
            self.lower_payload_cap(&registry);
            handle
        };
        let Some(handle) = handle else { return };
        tracing::info!(torrent = %handle.meta().name, "idle torrent unloaded");
        handle.stop().await;
    }

    /// Keep `t` from now on if it was temporary: store it as a new add would.
    /// False when `t` was temporary and is no longer registered (the idle
    /// sweep removed it first): nothing was kept.
    pub(crate) async fn keep(&self, t: &TorrentHandle) -> bool {
        if !t.is_temporary() {
            return true;
        }
        let _lifecycle = self.inner.wake.lock().await;
        let current = self.get(&t.info_hash());
        if !current.is_some_and(|c| Arc::ptr_eq(&c.inner, &t.inner)) {
            return !t.is_temporary();
        }
        if !t
            .inner
            .temporary
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return true;
        }
        tracing::info!(torrent = %t.meta().name, "temporary torrent kept");
        self.persist_new(t).await;
        true
    }

    /// Run a store call on a blocking thread.
    async fn blocking<R: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn MetaStore) -> Result<R, StoreError> + Send + 'static,
    ) -> Result<R, StoreError> {
        let store = self.inner.store.clone();
        tokio::task::spawn_blocking(move || f(store.as_ref()))
            .await
            .map_err(|e| StoreError(format!("store task: {e}")))?
    }
}

/// The end of an outage of the store, which had lasted for `failed`.
fn tell_saving(failed: Option<Duration>) {
    if let Some(failed) = failed {
        tracing::warn!(failed_s = failed.as_secs(), "torrents are saved again");
    }
}

/// The runtime's clock, which tests move.
fn running_now() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// Whether a player that stopped at `position_ms` of `duration_ms` was at the
/// end: in the last 2%, or with under a minute left, but no more than the last
/// tenth, so a short clip or a song is not over when it has barely begun.
fn stopped_at_end(position_ms: u64, duration_ms: u64) -> bool {
    duration_ms > 0
        && (position_ms.saturating_mul(50) >= duration_ms.saturating_mul(49)
            || duration_ms.saturating_sub(position_ms) < (duration_ms / 10).min(60_000))
}

/// A file played to the end: nothing left to resume, and it is watched.
fn finish(rec: &mut TorrentRecord, file: u32, now: u64) -> bool {
    let cleared = rec.clear_resume(file);
    rec.set_watched(file, now) || cleared
}

#[derive(Default)]
struct Outcome {
    saved: Vec<Arc<TorrentRecord>>,
    updated: Vec<Arc<TorrentRecord>>,
    error: Option<StoreError>,
    /// Failed writes (each record, and the flush).
    failures: u64,
}

impl Outcome {
    fn fail(&mut self, e: StoreError) {
        self.failures += 1;
        self.error = Some(e);
    }
}

/// The background writer: samples resume positions and writes what is pending.
pub(crate) async fn run(inner: Weak<EngineInner>, cancel: CancellationToken) {
    let mut every = tokio::time::interval(SAMPLE_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut n = 0u32;
    let mut idle = HashMap::new();
    let mut awake = HashSet::new();
    let mut dht_saved: Option<tokio::time::Instant> = None;
    let mut dht_ran = false;
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = every.tick() => {}
        }
        let Some(inner) = inner.upgrade() else { return };
        let engine = Engine {
            inner: Arc::clone(&inner),
        };
        engine.sample_resume();
        engine.probe_container_durations(None);
        n = n.wrapping_add(1);
        if engine.playback_ended(&mut awake) || n.is_multiple_of(WRITE_EVERY) {
            engine.persist_pending(false).await;
            engine.note_quiet();
        }
        if n.is_multiple_of(DHT_CHECK_EVERY) {
            // One that has just started knows few nodes yet.
            let running = lock(&inner.dht).is_some();
            let ran = std::mem::replace(&mut dht_ran, running);
            if ran
                && inner.cfg.save_every.is_some()
                && dht_saved.is_none_or(|at| at.elapsed() >= DHT_SAVE_EVERY)
                && engine.save_dht_nodes().await
            {
                dht_saved = Some(tokio::time::Instant::now());
            }
        }
        engine.unload_idle(&mut idle).await;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::net::SocketAddr;

    use seedpipe_discovery::DhtNodes;

    use super::*;
    use crate::{DHT_NODES_KEY, EngineConfig, MemStore};

    #[test]
    fn the_end_of_a_short_file_is_its_last_tenth() {
        for (secs, still, over) in [
            (45, 40, 41),
            (90, 81, 82),
            (180, 162, 163),
            // From 10 minutes the last minute, from 50 the last 2%.
            (600, 540, 541),
            (2700, 2640, 2641),
            (7200, 7055, 7056),
        ] {
            let ends = |at: u64| stopped_at_end(at * 1000, secs * 1000);
            assert!(!ends(1) && !ends(still), "{still} s of {secs} s");
            assert!(ends(over) && ends(secs), "{over} s of {secs} s");
        }
        assert!(!stopped_at_end(5, 0), "no duration");
        assert!(stopped_at_end(u64::MAX, u64::MAX));
    }

    /// CORE-25: the DHT starts from the node id and routing table the last run
    /// saved, and saves them again at shutdown. Without persistence nothing is read.
    #[tokio::test]
    async fn the_dht_routing_table_survives_a_restart() {
        let bootstrap = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let cfg = || EngineConfig {
            dht: true,
            public_trackers: false,
            dht_bootstrap: Some(vec![bootstrap.local_addr().unwrap().to_string()]),
            listen: None,
            upnp: false,
            hash_threads: Some(1),
            ..EngineConfig::default()
        };
        let saved = DhtNodes {
            id: Id20::new([9; 20]),
            nodes: (0..40u16)
                .map(|i| {
                    let mut id = [0xA5; 20];
                    id[..2].copy_from_slice(&i.to_be_bytes());
                    (
                        Id20::new(id),
                        SocketAddr::from(([127, 0, 0, 1], 21_000 + i)),
                    )
                })
                .collect(),
        };
        let store = Arc::new(MemStore::default());
        store.put_value(DHT_NODES_KEY, &saved.encode()).unwrap();

        let eng = Engine::start_with_store(cfg(), store.clone()).await;
        let dht = eng.dht().await.unwrap();
        assert!(eng.dht_nodes().unwrap() >= 8, "seeded before any answer");
        assert_eq!(dht.nodes().unwrap().id, saved.id);
        drop(dht);
        store.put_value(DHT_NODES_KEY, b"").unwrap();
        eng.shutdown().await;
        let again = store.get_value(DHT_NODES_KEY).unwrap().unwrap();
        let again = DhtNodes::decode(&again).unwrap();
        assert_eq!(again.id, saved.id);
        assert!(again.nodes.len() >= 8);

        let plain = Engine::start(cfg()).await;
        let dht = plain.dht().await.unwrap();
        assert_eq!(dht.nodes().unwrap().id, plain.config().peer_id);
        assert_eq!(plain.dht_nodes(), Some(0));
        drop(dht);
        plain.shutdown().await;
    }

    /// The periodic save skips a table that has not changed since the last write,
    /// so an idle daemon does not fsync the same nodes every 5 minutes.
    #[tokio::test]
    async fn an_unchanged_dht_table_is_not_rewritten() {
        let bootstrap = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let saved = DhtNodes {
            id: Id20::new([3; 20]),
            nodes: (0..20u16)
                .map(|i| {
                    let mut id = [0x5A; 20];
                    id[..2].copy_from_slice(&i.to_be_bytes());
                    (
                        Id20::new(id),
                        SocketAddr::from(([127, 0, 0, 1], 22_000 + i)),
                    )
                })
                .collect(),
        };
        let store = Arc::new(MemStore::default());
        store.put_value(DHT_NODES_KEY, &saved.encode()).unwrap();
        let eng = Engine::start_with_store(
            EngineConfig {
                dht: true,
                public_trackers: false,
                dht_bootstrap: Some(vec![bootstrap.local_addr().unwrap().to_string()]),
                listen: None,
                upnp: false,
                hash_threads: Some(1),
                ..EngineConfig::default()
            },
            store.clone(),
        )
        .await;
        let dht = eng.dht().await.unwrap();
        eng.save_dht_nodes().await;
        let first = store.get_value(DHT_NODES_KEY).unwrap().unwrap();
        assert_eq!(DhtNodes::decode(&first).unwrap().id, saved.id);
        store.put_value(DHT_NODES_KEY, b"marker").unwrap();
        eng.save_dht_nodes().await;
        assert_eq!(
            store.get_value(DHT_NODES_KEY).unwrap().unwrap(),
            b"marker",
            "rewritten though unchanged"
        );
        drop(dht);
        eng.shutdown().await;
    }

    #[test]
    fn file_count_leaves_padding_out() {
        let file = |name: &str, padding| StoredFile {
            path: vec![name.into()],
            len: 10,
            padding,
        };
        let entry = Entry::Stored(Arc::new(TorrentRecord {
            info_hash: Id20::new([7; 20]),
            name: "pack".into(),
            details: TorrentDetails::default(),
            added_at: 1,
            trackers: Vec::new(),
            piece_len: 16384,
            pieces: 1,
            files: vec![
                file("a.mkv", false),
                file(".pad", true),
                file("b.srt", false),
            ],
            resume: Vec::new(),
            watched: Vec::new(),
        }));
        assert_eq!(entry.file_count(), 2);
    }
}
