//! Persistence seam (DESIGN §11.1): what the engine keeps across restarts.
//!
//! The engine calls a [`MetaStore`] from blocking threads only, never from an actor
//! or the reactor. [`NoStore`] keeps nothing and is what one-shot commands use.

use std::collections::HashMap;

use seedpipe_wire::Id20;

use crate::meta::{FileInfo, Meta};

/// A file of a stored torrent, enough to list it without the info dictionary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredFile {
    pub path: Vec<String>,
    pub len: u64,
    pub padding: bool,
}

/// How far from where the reporting player's stream was last seen another
/// stream may be before the reported time is dropped as stale: this much, or a
/// fortieth of a smaller file, whose last minutes are less.
const RESUME_KEEP_BYTES: u64 = 32 << 20;

/// A time that comes within this of the file's last stream is its player's,
/// which reports when it closes. A later one may be from elsewhere: another
/// device or source, which streamed nothing from here.
const RESUME_SEEN_SECS: u64 = 60;

/// How far a player reads ahead of the picture, in seconds of media at the
/// file's average rate: at least, and at most.
const READ_AHEAD_SECS: (u64, u64) = (5, 60);

/// Playback starts this much before an estimated time: a byte offset runs
/// ahead of the picture by the player's buffer.
const ESTIMATE_REWIND_MS: u64 = 10_000;

/// Where playback goes on: the time to open the file at, and the byte a player
/// reads from then, which is what to buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResumeStart {
    pub ms: u64,
    pub bytes: u64,
}

/// Where a player last was in one file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resume {
    pub file: u32,
    /// File-relative byte offset: where the picture of a reported time is, as
    /// near as the engine can tell; without one, where a stream was last seen,
    /// which runs ahead of the picture.
    pub offset: u64,
    /// Unix seconds.
    pub at: u64,
    /// Playback time the player reported when it stopped. Cleared once another
    /// stream moves on, since it no longer tells where the viewer is.
    pub position_ms: Option<u64>,
    /// Where the stream of the player that reported `position_ms` was last seen
    /// (`None`: about at `offset`), which tells another player's from it. In a
    /// sample: set for that player's own stream. Not stored.
    pub reported: Option<u64>,
    /// When a stream was last seen at `offset`, in Unix seconds. Not stored.
    pub seen: u64,
    /// The file's playback duration, as a player reported it.
    pub duration_ms: Option<u64>,
    /// The duration read from the file's container header (MKV/WebM, MP4/MOV),
    /// for players that report nothing. `Some(0)` once the header was read and
    /// held none, so it is not read again; `None` while not read yet.
    pub container_duration_ms: Option<u64>,
}

impl Resume {
    /// Where playback can resume, in milliseconds: the player's report, else
    /// the byte offset scaled by a known duration. `None` without either.
    pub fn time_ms(&self, file_len: u64) -> Option<u64> {
        self.position_ms.or_else(|| {
            let duration = self.duration()?;
            (file_len > 0).then(|| {
                let at = u128::from(self.offset.min(file_len)) * u128::from(duration)
                    / u128::from(file_len);
                at as u64
            })
        })
    }

    /// Whether [`Resume::time_ms`] is an estimate from the byte offset rather
    /// than a time a player reported.
    pub fn time_is_estimated(&self, file_len: u64) -> bool {
        self.position_ms.is_none() && self.time_ms(file_len).is_some()
    }

    /// Where Resume starts, the one rule for `POST /play`, the web console and
    /// the CLI. `None` is the beginning: the mark is not worth resuming
    /// ([`Resume::in_progress`]), no time is known to give a player, or an
    /// estimate is within its first 10 s.
    pub fn start(&self, file_len: u64) -> Option<ResumeStart> {
        if !self.in_progress(file_len) {
            return None;
        }
        let ms = match self.position_ms {
            Some(at) => at,
            None => self.time_ms(file_len)?.saturating_sub(ESTIMATE_REWIND_MS),
        };
        (ms > 0).then(|| ResumeStart {
            ms,
            bytes: self.byte_at(ms, file_len),
        })
    }

    /// About where the picture of the reported time is, when its player's stream
    /// was at `stream`: the time scaled by a known duration, but only as far from
    /// the stream as players read ahead. Films do not have an even bitrate.
    fn behind(&self, stream: u64, file_len: u64) -> u64 {
        let (Some(ms), Some(total)) = (self.position_ms, self.duration()) else {
            return stream;
        };
        let bytes = |ms: u64| (u128::from(file_len) * u128::from(ms) / u128::from(total)) as u64;
        let (least, most) = READ_AHEAD_SECS;
        bytes(ms.min(total)).clamp(
            stream.saturating_sub(bytes(most * 1000)),
            stream.saturating_sub(bytes(least * 1000)),
        )
    }

    /// Note where the picture of the reported time is. `place`: from the film's
    /// index. `stream`: where the reporting player's stream is now. Returns
    /// whether the offset changed.
    pub(crate) fn note_place(
        &mut self,
        place: Option<u64>,
        stream: Option<u64>,
        file_len: u64,
    ) -> bool {
        self.reported = stream.or(self.reported);
        let offset = match (place, stream) {
            (Some(place), _) if self.duration().is_some() => place,
            (_, Some(stream)) => self.behind(stream, file_len),
            (_, None) => self.offset,
        };
        std::mem::replace(&mut self.offset, offset) != offset
    }

    /// The byte a player reads from when it opens the file at `ms`: the offset
    /// noted with a reported time, else `ms` scaled by a known duration. An
    /// offset not worth resuming by itself is not where that time is: a peek at
    /// the file before another client sent the time, or a look at its index.
    /// It is still the answer when no duration is known to scale by.
    pub fn byte_at(&self, ms: u64, file_len: u64) -> u64 {
        if ms == 0 {
            return 0;
        }
        let by_offset = Self {
            position_ms: None,
            ..*self
        };
        let noted = self.position_ms == Some(ms) && by_offset.in_progress(file_len);
        let byte = match self.duration() {
            Some(total) if !noted => {
                (u128::from(file_len) * u128::from(ms.min(total)) / u128::from(total)) as u64
            }
            _ => self.offset,
        };
        byte.min(file_len.saturating_sub(1))
    }

    /// The file's playback duration: the player's report, else the container's.
    pub fn duration(&self) -> Option<u64> {
        self.duration_ms
            .or(self.container_duration_ms)
            .filter(|&d| d > 0)
    }

    /// How far into the file this mark is, 0 to 100: a player's reported time
    /// over the duration when both are known, else the byte offset over the
    /// file's length. `None` for an empty file without a reported time.
    pub fn percent(&self, file_len: u64) -> Option<u8> {
        let (at, total) = match (self.position_ms, self.duration()) {
            (Some(at), Some(total)) => (at, total),
            _ if file_len > 0 => (self.offset, file_len),
            _ => return None,
        };
        Some((u128::from(at.min(total)) * 100 / u128::from(total)) as u8)
    }

    /// Whether the file counts as watched to the end, so it leaves "Continue
    /// watching": a reported time at [`FINISHED_TIME_PERCENT`] of a known
    /// duration, else a byte offset at [`FINISHED_OFFSET_PERCENT`] of the file
    /// (higher: a player buffers ahead of the picture, and the tail holds
    /// credits and, for MP4, often the index).
    pub fn is_finished(&self, file_len: u64) -> bool {
        match (self.position_ms, self.duration()) {
            (Some(at), Some(total)) => {
                u128::from(at) * 100 >= u128::from(total) * u128::from(FINISHED_TIME_PERCENT)
            }
            _ => {
                file_len > 0
                    && u128::from(self.offset) * 100
                        >= u128::from(file_len) * u128::from(FINISHED_OFFSET_PERCENT)
            }
        }
    }

    /// Whether the mark is worth offering to resume: not finished, and with a
    /// reported time past zero or at least 1% read. A mark from a player that
    /// only read the headers and the first minute of a large file is not, even
    /// when a container duration turns its offset into an estimated time.
    pub fn in_progress(&self, file_len: u64) -> bool {
        !self.is_finished(file_len)
            && (self.position_ms.is_some_and(|ms| ms > 0)
                || (file_len > 0 && u128::from(self.offset) * 100 >= u128::from(file_len)))
    }
}

/// A file watched to the end. It stays watched when a later stream goes back
/// (a peek at an earlier scene, a rewatch): only forgetting the file or an
/// explicit "mark unwatched" clears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watched {
    pub file: u32,
    /// When it was first marked, in Unix seconds.
    pub at: u64,
}

/// A reported time at this share of the duration counts as finished.
pub const FINISHED_TIME_PERCENT: u8 = 95;
/// A byte offset at this share of the file counts as finished.
pub const FINISHED_OFFSET_PERCENT: u8 = 97;

/// A torrent's user-assigned library category.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TorrentCategory {
    #[default]
    None,
    Movie,
    Series,
    Music,
    Other,
}

impl TorrentCategory {
    pub const OPTIONS: [Self; 5] = [
        Self::None,
        Self::Movie,
        Self::Series,
        Self::Music,
        Self::Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Movie => "movie",
            Self::Series => "series",
            Self::Music => "music",
            Self::Other => "other",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "No category",
            Self::Movie => "Movie",
            Self::Series => "Series",
            Self::Music => "Music",
            Self::Other => "Other",
        }
    }
}

impl std::str::FromStr for TorrentCategory {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::OPTIONS
            .into_iter()
            .find(|category| category.as_str() == value)
            .ok_or("category must be movie, series, music, other or none")
    }
}

/// Optional display information supplied when registering a torrent.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct TorrentDetails {
    #[serde(default)]
    pub category: TorrentCategory,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_url: Option<String>,
}

impl TorrentDetails {
    /// Drops `email` parameters from the poster URL: Lampa adds its account's
    /// address to the posters it links, which no image host needs. The rest of
    /// the URL stays as it is. Returns whether there was one.
    pub fn remove_poster_email(&mut self) -> bool {
        let Some(url) = &self.poster_url else {
            return false;
        };
        let (rest, fragment) = match url.split_once('#') {
            Some((rest, fragment)) => (rest, Some(fragment)),
            None => (url.as_str(), None),
        };
        let Some((base, query)) = rest.split_once('?') else {
            return false;
        };
        let is_email = |pair: &&str| {
            let name = pair.split_once('=').map_or(*pair, |(name, _)| name);
            name.eq_ignore_ascii_case("email")
        };
        if !query.split('&').any(|pair| is_email(&pair)) {
            return false;
        }
        let kept: Vec<&str> = query.split('&').filter(|pair| !is_email(pair)).collect();
        let mut clean = base.to_owned();
        if !kept.is_empty() {
            clean.push('?');
            clean.push_str(&kept.join("&"));
        }
        if let Some(fragment) = fragment {
            clean.push('#');
            clean.push_str(fragment);
        }
        self.poster_url = Some(clean);
        true
    }
}

/// Everything about a torrent except its piece hashes: what listing, status and
/// playlists need, so a restored torrent costs only this until it is first used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TorrentRecord {
    pub info_hash: Id20,
    pub name: String,
    pub details: TorrentDetails,
    /// Unix seconds.
    pub added_at: u64,
    pub trackers: Vec<String>,
    pub piece_len: u32,
    pub pieces: u32,
    pub files: Vec<StoredFile>,
    /// At most one entry per file, newest last.
    pub resume: Vec<Resume>,
    /// Files watched to the end, at most one entry per file.
    pub watched: Vec<Watched>,
}

impl TorrentRecord {
    pub fn from_meta(meta: &Meta, added_at: u64) -> Self {
        Self {
            info_hash: meta.info_hash,
            name: meta.name.clone(),
            details: TorrentDetails::default(),
            added_at,
            trackers: meta.trackers.clone(),
            piece_len: meta.geometry.piece_len(),
            pieces: meta.geometry.num_pieces(),
            files: meta.files.iter().map(StoredFile::from).collect(),
            resume: Vec::new(),
            watched: Vec::new(),
        }
    }

    /// What the record says of `file`: where it stopped, without when that was
    /// noted, and when it was watched.
    pub(crate) fn mark(&self, file: u32) -> (Option<Resume>, Option<u64>) {
        let place = self.resume_of(file).map(|mark| Resume {
            at: 0,
            seen: 0,
            reported: None,
            ..mark
        });
        (place, self.watched_at(file))
    }

    /// Total payload bytes.
    pub fn total_len(&self) -> u64 {
        self.files.iter().map(|f| f.len).sum()
    }

    /// Record where a stream is in `file`. Returns whether anything changed. A
    /// known duration is kept; a reported position is dropped once a stream
    /// other than the reporting player's has moved on, as it no longer describes
    /// where the viewer is. A mark that reaches the end marks the file watched.
    pub fn set_resume(&mut self, r: Resume) -> bool {
        let changed = self.put_resume(r);
        self.watch_if_finished(r.file, r.at) || changed
    }

    fn put_resume(&mut self, r: Resume) -> bool {
        let len = self.files.get(r.file as usize).map_or(u64::MAX, |f| f.len);
        // A paused stream says nothing new, also where its player told the time.
        let still = |x: &Resume| {
            let told = r.position_ms.is_none() && x.position_ms.is_some();
            x.offset == r.offset || told && x.reported == Some(r.offset)
        };
        match self.resume.iter_mut().find(|x| x.file == r.file) {
            Some(x) if still(x) => {
                x.seen = r.seen;
                false
            }
            Some(x) => {
                // A reported time survives small moves (a player draining its
                // connection after it stopped); real playback adds up to more,
                // however short each step.
                let reported = r.reported.or(x.reported).unwrap_or(x.offset);
                let moved = reported.abs_diff(r.offset) > RESUME_KEEP_BYTES.min(len / 40);
                let position_ms = r.position_ms.or(x.position_ms.filter(|_| !moved));
                // The offset stays where that time's picture is. Without a duration
                // it alone tells how far playback got.
                let stays = r.position_ms.is_none() && position_ms.is_some();
                let offset = match x.duration() {
                    Some(_) if stays => x.offset,
                    _ => r.offset,
                };
                let before = (x.offset, x.position_ms);
                *x = Resume {
                    offset,
                    duration_ms: r.duration_ms.or(x.duration_ms),
                    container_duration_ms: r.container_duration_ms.or(x.container_duration_ms),
                    position_ms,
                    reported: position_ms.map(|_| reported),
                    ..r
                };
                before != (offset, position_ms)
            }
            None => {
                self.resume.push(r);
                true
            }
        }
    }

    /// Record the time a player reported when it stopped. Returns whether
    /// anything changed. A time at the end marks the file watched.
    pub fn set_resume_time(
        &mut self,
        file: u32,
        position_ms: u64,
        duration_ms: Option<u64>,
        at: u64,
    ) -> bool {
        let changed = self.put_resume_time(file, position_ms, duration_ms, at);
        self.watch_if_finished(file, at) || changed
    }

    fn put_resume_time(
        &mut self,
        file: u32,
        position_ms: u64,
        duration_ms: Option<u64>,
        at: u64,
    ) -> bool {
        let x = self.resume_of(file).unwrap_or_default();
        let mut next = Resume {
            file,
            position_ms: Some(position_ms),
            reported: None,
            duration_ms: duration_ms.or(x.duration_ms),
            at,
            ..x
        };
        // Where a stream was earlier says nothing about a new time from elsewhere.
        // One near it stays its player's: paused for minutes, that has no
        // connection left, and the byte it was at is better than an estimate.
        let len = self.files.get(file as usize).map_or(0, |f| f.len);
        let place = Resume { offset: 0, ..next }.byte_at(position_ms, len);
        let stream = match x.position_ms {
            None => (x.offset > 0).then_some(x.offset),
            Some(_) => x.reported,
        };
        if x.position_ms == next.position_ms {
            next.reported = x.reported;
        } else if at.saturating_sub(x.seen) > RESUME_SEEN_SECS
            && next.duration().is_some()
            && place.abs_diff(stream.unwrap_or(x.offset)) > len / 20
        {
            next.offset = 0; // `byte_at` scales this time, and each one after it
        } else {
            next.note_place(None, stream, len);
        }
        match self.resume.iter_mut().find(|x| x.file == file) {
            Some(x) => *x = next,
            None => self.resume.push(next),
        }
        (x.position_ms, x.duration_ms) != (next.position_ms, next.duration_ms)
    }

    /// Forget where `file` stopped. Returns whether there was a mark.
    pub fn clear_resume(&mut self, file: u32) -> bool {
        let before = self.resume.len();
        self.resume.retain(|x| x.file != file);
        self.resume.len() != before
    }

    pub fn resume_of(&self, file: u32) -> Option<Resume> {
        self.resume.iter().copied().find(|r| r.file == file)
    }

    /// Forget where `file` stopped and that it was watched. Returns whether
    /// there was either.
    pub fn forget(&mut self, file: u32) -> bool {
        let mark = self.clear_resume(file);
        self.clear_watched(file) || mark
    }

    /// When `file` was marked watched, if it is.
    pub fn watched_at(&self, file: u32) -> Option<u64> {
        self.watched.iter().find(|w| w.file == file).map(|w| w.at)
    }

    /// Mark `file` watched at `at`, keeping an earlier time. Returns whether it
    /// was not watched before.
    pub fn set_watched(&mut self, file: u32, at: u64) -> bool {
        if self.watched_at(file).is_some() {
            return false;
        }
        self.watched.push(Watched { file, at });
        true
    }

    /// Mark `file` unwatched. A mark at the end goes too, or the file would
    /// still read as finished. Returns whether anything changed.
    pub fn clear_watched(&mut self, file: u32) -> bool {
        let before = self.watched.len();
        self.watched.retain(|w| w.file != file);
        let len = self.files.get(file as usize).map_or(0, |f| f.len);
        let finished = self.resume_of(file).is_some_and(|m| m.is_finished(len));
        let cleared = finished && self.clear_resume(file);
        self.watched.len() != before || cleared
    }

    fn watch_if_finished(&mut self, file: u32, at: u64) -> bool {
        let Some(len) = self.files.get(file as usize).map(|f| f.len) else {
            return false;
        };
        self.resume_of(file).is_some_and(|m| m.is_finished(len)) && self.set_watched(file, at)
    }
}

impl From<&FileInfo> for StoredFile {
    fn from(f: &FileInfo) -> Self {
        Self {
            path: f.path.clone(),
            len: f.len,
            padding: f.padding,
        }
    }
}

/// What a store held at startup.
#[derive(Debug, Default)]
pub struct Restored {
    pub torrents: Vec<TorrentRecord>,
    /// Records the store could not decode (skipped, not fatal).
    pub skipped: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

/// Durable storage for torrents and a few named values. Implementations must be
/// crash-safe: after a crash, every call that returned `Ok` from a durable method
/// is visible, and none half-applied.
pub trait MetaStore: Send + Sync + 'static {
    /// Every stored torrent record (not the info dictionaries).
    fn load_all(&self) -> Result<Restored, StoreError>;
    /// A torrent's raw info dictionary.
    fn load_info(&self, info_hash: &Id20) -> Result<Option<Vec<u8>>, StoreError>;
    /// Store a new torrent. Durable when it returns.
    fn save_meta(&self, record: &TorrentRecord, info: &[u8]) -> Result<(), StoreError>;
    /// Update a record (resume positions). Not durable until [`MetaStore::flush`]
    /// or the next durable call.
    fn save_record(&self, record: &TorrentRecord) -> Result<(), StoreError>;
    /// Update an existing record in one durable operation.
    fn save_record_durable(&self, record: &TorrentRecord) -> Result<(), StoreError> {
        let info = self
            .load_info(&record.info_hash)?
            .ok_or_else(|| StoreError("torrent info is missing".into()))?;
        self.save_meta(record, &info)
    }
    /// Forget a torrent. Durable when it returns.
    fn remove(&self, info_hash: &Id20) -> Result<(), StoreError>;
    /// The value of each of `keys`, all as of one moment.
    fn get_values(&self, keys: &[&str]) -> Result<Vec<Option<Vec<u8>>>, StoreError>;
    /// Store every `(key, value)`, or none of them. Durable when it returns.
    fn put_values(&self, values: &[(&str, &[u8])]) -> Result<(), StoreError>;
    fn get_value(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.get_values(&[key])?.pop().flatten())
    }
    /// Durable when it returns.
    fn put_value(&self, key: &str, value: &[u8]) -> Result<(), StoreError> {
        self.put_values(&[(key, value)])
    }
    /// Make earlier non-durable writes durable.
    fn flush(&self) -> Result<(), StoreError>;
}

/// Keeps nothing.
#[derive(Debug, Default)]
pub struct NoStore;

impl MetaStore for NoStore {
    fn load_all(&self) -> Result<Restored, StoreError> {
        Ok(Restored::default())
    }
    fn load_info(&self, _: &Id20) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(None)
    }
    fn save_meta(&self, _: &TorrentRecord, _: &[u8]) -> Result<(), StoreError> {
        Ok(())
    }
    fn save_record(&self, _: &TorrentRecord) -> Result<(), StoreError> {
        Ok(())
    }
    fn save_record_durable(&self, record: &TorrentRecord) -> Result<(), StoreError> {
        self.save_record(record)
    }
    fn remove(&self, _: &Id20) -> Result<(), StoreError> {
        Ok(())
    }
    fn get_values(&self, keys: &[&str]) -> Result<Vec<Option<Vec<u8>>>, StoreError> {
        Ok(vec![None; keys.len()])
    }
    fn put_values(&self, _: &[(&str, &[u8])]) -> Result<(), StoreError> {
        Ok(())
    }
    fn flush(&self) -> Result<(), StoreError> {
        Ok(())
    }
}

/// In-memory store for tests: durable means "kept in the map".
#[derive(Debug, Default)]
pub struct MemStore {
    inner: std::sync::Mutex<MemInner>,
}

#[derive(Debug, Default)]
struct MemInner {
    records: HashMap<Id20, TorrentRecord>,
    info: HashMap<Id20, Vec<u8>>,
    values: HashMap<String, Vec<u8>>,
    /// Fail every write from now on (tests of the failure policy).
    fail_writes: bool,
}

impl MemStore {
    pub fn fail_writes(&self, fail: bool) {
        self.lock().fail_writes = fail;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> Result<std::sync::MutexGuard<'_, MemInner>, StoreError> {
        let g = self.lock();
        if g.fail_writes {
            return Err(StoreError("write failed (test)".into()));
        }
        Ok(g)
    }
}

impl MetaStore for MemStore {
    fn load_all(&self) -> Result<Restored, StoreError> {
        let g = self.lock();
        let mut torrents: Vec<TorrentRecord> = g.records.values().cloned().collect();
        torrents.sort_by_key(|r| r.added_at);
        Ok(Restored {
            torrents,
            skipped: 0,
        })
    }
    fn load_info(&self, ih: &Id20) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.lock().info.get(ih).cloned())
    }
    fn save_meta(&self, r: &TorrentRecord, info: &[u8]) -> Result<(), StoreError> {
        let mut g = self.write()?;
        g.info.insert(r.info_hash, info.to_vec());
        g.records.insert(r.info_hash, r.clone());
        Ok(())
    }
    fn save_record(&self, r: &TorrentRecord) -> Result<(), StoreError> {
        let mut g = self.write()?;
        if g.records.contains_key(&r.info_hash) {
            g.records.insert(r.info_hash, r.clone());
        }
        Ok(())
    }
    fn save_record_durable(&self, record: &TorrentRecord) -> Result<(), StoreError> {
        self.save_record(record)
    }
    fn remove(&self, ih: &Id20) -> Result<(), StoreError> {
        let mut g = self.write()?;
        g.records.remove(ih);
        g.info.remove(ih);
        Ok(())
    }
    fn get_values(&self, keys: &[&str]) -> Result<Vec<Option<Vec<u8>>>, StoreError> {
        let inner = self.lock();
        Ok(keys.iter().map(|k| inner.values.get(*k).cloned()).collect())
    }
    fn put_values(&self, values: &[(&str, &[u8])]) -> Result<(), StoreError> {
        let mut inner = self.write()?;
        for (key, value) in values {
            inner.values.insert((*key).to_owned(), value.to_vec());
        }
        Ok(())
    }
    fn flush(&self) -> Result<(), StoreError> {
        self.write().map(|_| ())
    }
}

#[cfg(test)]
mod resume_tests {
    use super::*;

    fn record() -> TorrentRecord {
        TorrentRecord {
            info_hash: Id20::new([7; 20]),
            name: "t".into(),
            details: TorrentDetails::default(),
            added_at: 0,
            trackers: Vec::new(),
            piece_len: 1 << 20,
            pieces: 1,
            files: Vec::new(),
            resume: Vec::new(),
            watched: Vec::new(),
        }
    }

    fn sample(offset: u64) -> Resume {
        Resume {
            file: 0,
            offset,
            at: 9,
            ..Resume::default()
        }
    }

    #[test]
    fn reported_time_survives_drain_but_not_playback() {
        let mut r = record();
        r.set_resume(sample(100 << 20));
        r.set_resume_time(0, 60_000, Some(3_600_000), 5);
        let mark = r.resume_of(0).unwrap();
        // A player draining its connection moves a little: the time stays.
        assert!(!r.set_resume(sample((100 << 20) + (4 << 20))));
        assert_eq!(r.resume_of(0).unwrap().position_ms, Some(60_000));
        assert_eq!(r.resume_of(0).unwrap().offset, mark.offset);
        // Watching on moves far: the time is stale, the duration is kept.
        assert!(r.set_resume(sample(300 << 20)));
        let mark = r.resume_of(0).unwrap();
        assert_eq!(mark.position_ms, None);
        assert_eq!(mark.duration_ms, Some(3_600_000));
        assert_eq!(mark.time_ms(3_600 << 20), Some(300_000));
        assert!(r.clear_resume(0));
        assert!(!r.clear_resume(0));
    }

    /// A player reported its time; the viewer goes on in one that reports
    /// nothing. The engine notes the stream every 2 s, in steps of any size.
    #[test]
    fn a_reported_time_goes_stale_however_slowly_the_stream_moves() {
        const MIB: u64 = 1 << 20;
        const HOUR: u64 = 3_600_000;
        // (file, step, share of the file played, all in MiB or percent)
        for (len, step, played) in [
            (4000, 1, 10),
            (4000, 8, 10),
            (4000, 30, 10),
            (4000, 200, 10),
            (175, 1, 85),
            (175, 1, 94),
            (30, 1, 50),
        ] {
            let what = format!("{len} MiB in steps of {step} from {played}%");
            let len = len * MIB;
            let mut r = record();
            r.files.push(StoredFile {
                path: vec!["e01.mkv".into()],
                len,
                padding: false,
            });
            let mut offset = len / 100 * played;
            r.set_resume(sample(offset));
            r.set_resume_time(0, HOUR / 100 * played, Some(HOUR), 9);
            assert!(r.resume_of(0).unwrap().in_progress(len), "{what}");
            while offset < len {
                offset = (offset + step * MIB).min(len);
                r.set_resume(sample(offset));
            }
            let mark = r.resume_of(0).unwrap();
            assert_eq!((mark.position_ms, mark.offset), (None, len), "{what}");
            assert!(mark.is_finished(len) && r.watched_at(0).is_some(), "{what}");
        }
    }

    /// A player that reports while it plays (Lampa, every 2 minutes) keeps its
    /// exact time in between, however far its own stream goes. The place noted
    /// with the time stays as well: playback goes on there.
    #[test]
    fn the_reporting_player_keeps_its_time() {
        let mut r = record();
        r.files.push(StoredFile {
            path: vec!["film.mkv".into()],
            len: 3600 << 20,
            padding: false,
        });
        let mark = |r: &TorrentRecord| {
            let mark = r.resume_of(0).unwrap();
            (mark.position_ms, mark.offset)
        };
        r.set_resume(sample(100 << 20));
        r.set_resume_time(0, 60_000, Some(3_600_000), 5);
        // 60 s of 3600 MiB in an hour, and the stream 40 s ahead.
        let reported = (Some(60_000), 60 << 20);
        assert_eq!(mark(&r), reported);
        for mib in (150..=1000).step_by(50) {
            assert!(!r.set_resume(Resume {
                reported: Some(mib << 20),
                ..sample(mib << 20)
            }));
            assert_eq!(mark(&r), reported);
        }
        // Paused there, it says nothing new: the mark is no later than it was.
        let at = r.resume_of(0).unwrap().at;
        assert!(!r.set_resume(Resume {
            reported: Some(1000 << 20),
            at: at + 60,
            seen: at + 60,
            ..sample(1000 << 20)
        }));
        let paused = r.resume_of(0).unwrap();
        assert_eq!((paused.at, paused.seen), (at, at + 60));
        // Another stream is measured from there: 32 MiB on, and no further.
        assert!(!r.set_resume(sample(1032 << 20)));
        assert_eq!(mark(&r), reported);
        assert!(r.set_resume(sample((1032 << 20) + 1)));
        assert_eq!(mark(&r), (None, (1032 << 20) + 1));
        // A new report counts from its own place.
        r.set_resume_time(0, 70_000, None, 5);
        r.set_resume(sample(1060 << 20));
        assert_eq!(mark(&r).0, Some(70_000));
    }

    /// A player reports as it closes, after a long pause too. A new time long
    /// after the last stream and far from it comes from another device or
    /// source: Resume buffers where that time is, not where the stream was.
    #[test]
    fn a_time_from_elsewhere_is_not_where_the_last_stream_was() {
        const HOUR: u64 = 3_600_000;
        const LEN: u64 = 1_000_000;
        const NOW: u64 = 1_800_000_000;
        // The stream was seen at 800,000 of 1,000,000 bytes, then a time comes:
        // (seconds later, time, duration, the container's, offset, start)
        for (later, ms, duration, container, offset, start) in [
            (2, 900_000, Some(HOUR), None, 800_000, 800_000),
            (60, 900_000, Some(HOUR), None, 800_000, 800_000),
            (61, 900_000, Some(HOUR), None, 0, 250_000),
            (61, 900_000, None, Some(HOUR), 0, 250_000),
            // Paused until its connection was dropped, then closed: near it.
            (3600, 2_800_000, Some(HOUR), None, 800_000, 800_000),
            // Nothing to scale it by.
            (61, 900_000, None, None, 800_000, 800_000),
            // The time the mark has: still where the stream was.
            (61, 2_400_000, Some(HOUR), None, 800_000, 800_000),
        ] {
            let what = format!("{ms} ms, {later} s later, {duration:?} {container:?}");
            let mut r = record();
            r.files.push(StoredFile {
                path: vec!["film.mkv".into()],
                len: LEN,
                padding: false,
            });
            let seen = |seen| Resume {
                seen,
                container_duration_ms: container,
                ..sample(800_000)
            };
            // Paused for an hour with its stream open.
            assert!(r.set_resume(seen(NOW - 3600)), "{what}");
            r.resume[0].position_ms = Some(2_400_000);
            assert!(!r.set_resume(seen(NOW)), "{what}");
            r.set_resume_time(0, ms, duration, NOW + later);
            let mark = r.resume_of(0).unwrap();
            assert_eq!(
                (mark.position_ms, mark.offset),
                (Some(ms), offset),
                "{what}"
            );
            let at = ResumeStart { ms, bytes: start };
            assert_eq!(mark.start(LEN), Some(at), "{what}");
        }
    }

    #[test]
    fn container_duration_scales_an_offset_and_the_player_wins() {
        let mut r = record();
        r.set_resume(sample(250 << 20));
        let mut mark = r.resume_of(0).unwrap();
        assert_eq!(mark.time_ms(1000 << 20), None);
        assert!(!mark.time_is_estimated(1000 << 20));
        r.resume[0].container_duration_ms = Some(4_000_000);
        // A later sample keeps the container duration.
        assert!(r.set_resume(sample(500 << 20)));
        mark = r.resume_of(0).unwrap();
        assert_eq!(mark.container_duration_ms, Some(4_000_000));
        assert_eq!(mark.time_ms(1000 << 20), Some(2_000_000));
        assert!(mark.time_is_estimated(1000 << 20));
        assert_eq!(mark.duration(), Some(4_000_000));
        // A player's duration and position win over the container's.
        r.set_resume_time(0, 60_000, Some(3_000_000), 10);
        mark = r.resume_of(0).unwrap();
        assert_eq!(mark.time_ms(1000 << 20), Some(60_000));
        assert!(!mark.time_is_estimated(1000 << 20));
        assert_eq!(mark.duration(), Some(3_000_000));
        // "Read, none there" is not a duration.
        let none = Resume {
            container_duration_ms: Some(0),
            ..sample(5)
        };
        assert_eq!((none.duration(), none.time_ms(10)), (None, None));
    }

    #[test]
    fn resume_starts_at_a_time_and_the_byte_to_buffer() {
        const HOUR: u64 = 3_600_000;
        let len = 1_000_000;
        let mark = |offset, position_ms, duration_ms, container_duration_ms| Resume {
            position_ms,
            duration_ms,
            container_duration_ms,
            ..sample(offset)
        };
        let at = |ms, bytes| Some(ResumeStart { ms, bytes });
        for (mark, start, what) in [
            (
                mark(400_000, Some(1_200_000), Some(HOUR), None),
                at(1_200_000, 400_000),
                "reported",
            ),
            (
                mark(500_000, None, None, Some(HOUR)),
                at(1_790_000, 497_222),
                "estimated",
            ),
            (
                mark(500_000, None, Some(HOUR), None),
                at(1_790_000, 497_222),
                "a stale report",
            ),
            (mark(500_000, None, None, None), None, "no time"),
            (
                mark(500_000, None, None, Some(0)),
                None,
                "none in the header",
            ),
            (
                mark(0, Some(900_000), Some(HOUR), None),
                at(900_000, 250_000),
                "only a time",
            ),
            (
                mark(0, Some(900_000), None, None),
                at(900_000, 0),
                "nothing to scale it by",
            ),
            (
                mark(5_000, Some(900_000), None, Some(HOUR)),
                at(900_000, 250_000),
                "a peek before",
            ),
            (
                mark(5_000, Some(20_000), None, None),
                at(20_000, 5_000),
                "its first seconds",
            ),
            (
                mark(len, Some(900_000), Some(HOUR), None),
                at(900_000, 250_000),
                "at its index",
            ),
            (
                mark(len, Some(900_000), None, None),
                None,
                "read to its end",
            ),
            (
                mark(500_000, Some(0), Some(HOUR), None),
                None,
                "reported at 0",
            ),
            (
                mark(500_000, None, None, Some(15_000)),
                None,
                "a clip, 10 s earlier",
            ),
            (mark(5_000, None, None, Some(HOUR)), None, "barely started"),
            (mark(990_000, None, None, Some(HOUR)), None, "finished"),
        ] {
            assert_eq!(mark.start(len), start, "{what}");
        }
        // A click on a page drawn before the mark moved on.
        let moved = mark(400_000, Some(1_200_000), Some(HOUR), None);
        assert_eq!(moved.byte_at(900_000, len), 250_000);
        assert_eq!(
            (
                mark(500_000, None, None, None).byte_at(0, len),
                moved.byte_at(u64::MAX, len)
            ),
            (0, len - 1)
        );
        assert_eq!(
            (moved.byte_at(900_000, 0), moved.start(0)),
            (0, at(1_200_000, 0))
        );
    }

    #[test]
    fn finished_and_in_progress_thresholds() {
        let len = 1000 << 20;
        // Offset only: 97% of the bytes.
        let at = |percent: u64| sample(len / 100 * percent);
        assert!(at(50).in_progress(len));
        assert_eq!(at(50).percent(len), Some(50));
        assert!(!at(96).is_finished(len) && at(97).is_finished(len));
        assert!(!at(97).in_progress(len));
        // Under 1% read and no time: nothing to resume, even with an
        // estimated time from the container.
        assert!(!sample(4 << 20).in_progress(len));
        let early = Resume {
            container_duration_ms: Some(1_000_000),
            ..sample(4 << 20)
        };
        assert!(early.time_ms(len).is_some_and(|ms| ms > 0));
        assert!(!early.in_progress(len));
        let past = Resume {
            container_duration_ms: Some(1_000_000),
            ..at(2)
        };
        assert!(past.in_progress(len));
        // A reported time: 95% of the duration, whatever the offset.
        let timed = |ms: u64| Resume {
            position_ms: Some(ms),
            duration_ms: Some(1_000_000),
            ..sample(len / 2)
        };
        assert!(!timed(949_999).is_finished(len) && timed(950_000).is_finished(len));
        assert_eq!(timed(400_000).percent(len), Some(40));
        assert!(timed(5_000).in_progress(len));
        // An estimated time from the container duration follows the offset.
        let estimated = Resume {
            container_duration_ms: Some(1_000_000),
            ..at(98)
        };
        assert!(estimated.is_finished(len));
        assert_eq!(sample(0).percent(0), None);
        assert!(!sample(0).in_progress(0));
    }

    #[test]
    fn watched_survives_a_peek_and_clears_only_on_request() {
        let len = 1000 << 20;
        let mut r = record();
        r.files.push(StoredFile {
            path: vec!["e01.mkv".into()],
            len,
            padding: false,
        });
        // Read to the end by bytes: watched, at the sample's time.
        assert!(r.set_resume(sample(len / 100 * 98)));
        assert_eq!(r.watched_at(0), Some(9));
        // A later backwards stream (a peek) moves the mark, not the watched state.
        assert!(r.set_resume(Resume {
            at: 20,
            ..sample(len / 10)
        }));
        assert!(r.resume_of(0).unwrap().in_progress(len));
        assert_eq!(r.watched_at(0), Some(9));
        // Finishing again keeps the first time.
        assert!(r.set_resume(Resume {
            at: 30,
            ..sample(len)
        }));
        assert_eq!(r.watched_at(0), Some(9));
        // Marking unwatched drops a mark at the end too, so it reads as new.
        assert!(r.clear_watched(0));
        assert_eq!((r.watched_at(0), r.resume_of(0)), (None, None));
        assert!(!r.clear_watched(0));
        // A reported time at the end marks it watched as well.
        assert!(r.set_resume_time(0, 3_500_000, Some(3_600_000), 40));
        assert_eq!(r.watched_at(0), Some(40));
        // Unwatching keeps a mark part-way through (a rewatch in progress).
        r.set_resume(Resume {
            at: 41,
            ..sample(len / 2)
        });
        assert!(r.clear_watched(0));
        assert!(r.resume_of(0).is_some());
        // Forget clears both.
        assert!(r.set_watched(0, 50) && !r.set_watched(0, 60));
        assert!(r.forget(0));
        assert_eq!((r.watched_at(0), r.resume_of(0)), (None, None));
        assert!(!r.forget(0));
        // A file the record does not list is never marked by a sample.
        assert!(r.set_resume(Resume {
            file: 5,
            ..sample(len)
        }));
        assert_eq!(r.watched_at(5), None);
    }
}

#[cfg(test)]
mod details_tests {
    use super::TorrentDetails;

    #[test]
    fn a_poster_loses_only_its_email() {
        for (url, expected) in [
            ("https://h/a.jpg?email=me%40h.test", "https://h/a.jpg"),
            ("https://h/a.jpg?email=", "https://h/a.jpg"),
            (
                "https://h/a.jpg?w=1&Email=x&k=%20y#f",
                "https://h/a.jpg?w=1&k=%20y#f",
            ),
            ("https://h/a.jpg?emails=1", "https://h/a.jpg?emails=1"),
            ("https://h/email=x/a.jpg", "https://h/email=x/a.jpg"),
        ] {
            let mut details = TorrentDetails {
                poster_url: Some(url.into()),
                ..TorrentDetails::default()
            };
            assert_eq!(details.remove_poster_email(), url != expected, "{url}");
            assert_eq!(details.poster_url.as_deref(), Some(expected));
        }
        assert!(!TorrentDetails::default().remove_poster_email());
    }
}
