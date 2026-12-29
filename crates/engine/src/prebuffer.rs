//! Prebuffer sessions (DESIGN §9): warm a file's start before a player connects,
//! so playback begins from memory. A session holds an internal reader that nobody
//! polls: the scheduler plans and fetches its readahead as it would a player's,
//! and protects it, while the caller watches the progress.
//!
//! A session ends when its lease runs out (no prebuffer call for 60 s), when it is
//! cancelled, or when a player opens the file: at once if the player starts inside
//! the warm range (the player inherits the plan through the scheduler's linger),
//! else 5 s later, or 30 s when it warms the middle of the file (players open a
//! film at its start, whatever time they go on to), unless it is a caller's own
//! and that caller still polls it.
//!
//! To resume a film, a session is asked for a playback time ([`WarmFrom::time`]).
//! The byte to it is only in the film's own index ([`crate::places`]), so such a
//! session first gets that, which the player reads too, and then moves to the
//! place it names. Without an index it stays at the caller's byte. A caller that
//! gives the byte the saved mark resumes at asks for the mark's time.
//!
//! Each file has one shared session, which every caller of
//! [`TorrentHandle::prebuffer`] refreshes and moves. A caller that must not be
//! moved by others (two clients warming different positions, CDX-11) opens a
//! session of its own with [`TorrentHandle::prebuffer_session`] and addresses
//! it by id; a torrent has at most four such sessions at once.

use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use seedpipe_sched::{AutoBuffer, BufferAsk};
use seedpipe_types::{Clock, FileIdx, ReaderId};

use crate::{
    EngineError, StreamEntry, StreamHealth, TorrentHandle,
    actor::ActorMsg,
    actor::ready_from,
    lock,
    reader::{Aim, ReaderState},
};

/// Seconds of media a fixed prebuffer warmed by default before Auto, and what
/// Auto warms when the prober cannot read the file's media rate.
pub const DEFAULT_PREBUFFER_SECS: f64 = 10.0;
/// Media rate assumed before the container is probed (bytes/s).
pub(crate) const DEFAULT_NEEDED: u64 = 1_000_000;
/// Smallest target (bytes), before the bounds of the window and the file.
const MIN_TARGET: u64 = 1 << 20;
/// Longest prebuffer asked for, in seconds of media.
const MAX_SECS: f64 = 600.0;
/// How far a client's sum of the byte a mark resumes at may be off the engine's:
/// it scales a time with other arithmetic.
const SAME_BYTE: u64 = 4096;
/// Most live sessions of callers' own per torrent: each holds a protected
/// readahead window.
const MAX_OWN_SESSIONS: usize = 4;

/// Where in its file a prebuffer starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WarmFrom {
    /// The byte, or the best guess at the one `ms` is at.
    byte: Option<u64>,
    /// The playback time.
    ms: Option<u64>,
}

impl WarmFrom {
    pub const START: Self = Self::byte(0);

    pub const fn byte(byte: u64) -> Self {
        Self {
            byte: Some(byte),
            ms: None,
        }
    }

    /// From where a player reads when it opens the file at `ms`: `guess` until
    /// the film's index says, and when it has none. A guess of 0 is none.
    pub fn time(ms: u64, guess: Option<u64>) -> Self {
        if ms == 0 {
            return Self::START;
        }
        Self {
            byte: guess.filter(|&byte| byte > 0),
            ms: Some(ms),
        }
    }
}

/// Which session a call warms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmSession {
    /// The file's shared session, opened if none is live.
    Shared,
    /// A new session of the caller's own.
    New,
    /// This live session.
    Id(ReaderId),
}

/// Progress of one prebuffer session.
#[derive(Clone, Debug, PartialEq)]
pub struct PrebufferStatus {
    /// The session's id (its reader's id in the torrent status).
    pub id: ReaderId,
    /// Whether the session is the file's shared one, rather than its own.
    pub shared: bool,
    pub file: FileIdx,
    /// File-relative offset the session warms from. For a playback time it moves
    /// when the film's index says where that is; `ready` waits for it, though not
    /// for an index that takes long: then it starts at an estimate, and moves if
    /// the index comes after all.
    pub start: u64,
    /// The playback time it was asked to start at, in milliseconds.
    pub start_ms: Option<u64>,
    /// Contiguous verified bytes from `start`, up to `target_bytes`.
    pub ready_bytes: u64,
    /// Bytes to warm: `seconds` of media at the media rate (1 MB/s while unknown),
    /// at least 1 MiB, at most what the scheduler protects for the reader and what
    /// is left of the file.
    pub target_bytes: u64,
    /// `ready_bytes >= target_bytes`, with the target what was asked or all the
    /// cache can hold of it (`memory_limited`).
    pub ready: bool,
    /// What the caller asked for: `seconds` of media at the media rate (1 MB/s
    /// while unknown), at least 1 MiB, at most the rest of the file.
    pub asked_bytes: u64,
    /// The target is below what was asked and the cache cannot grow any
    /// further (it is at the cache burst's limit, or there is no burst), or other
    /// films' readers keep the rest of it: the memory cache holds only
    /// `target_bytes` of it.
    pub memory_limited: bool,
    pub health: StreamHealth,
    /// Media bitrate estimate (bytes/s), if known.
    pub needed_bps: Option<u64>,
    /// Torrent download rate (bytes/s).
    pub download_bps: u64,
    /// Time to reach the target at the current download rate (None when it is
    /// reached, when nothing is arriving, and while the film's index is still to
    /// say where to start or what the media rate is).
    pub eta: Option<Duration>,
    /// The caller asked for Auto ([`BufferAsk::Auto`]).
    pub auto: bool,
    /// Seconds of media the session holds before it is ready: what was asked,
    /// or Auto's choice from the media and download rates, which moves as they
    /// do. None while Auto waits for the media rate (the container probe).
    pub seconds: Option<f64>,
}

/// One session, kept by the torrent handle.
pub(crate) struct Session {
    file: FileIdx,
    from: WarmFrom,
    ask: BufferAsk,
    id: ReaderId,
    state: Arc<ReaderState>,
    /// The file's shared session (moved by every caller) or one of its own.
    shared: bool,
}

impl Session {
    /// Whether it is asked for `from` already: the same time with another guess,
    /// the byte it was asked for (which may have stood for a time that the mark
    /// has moved from since), or the place its time turned out to be at.
    fn is_from(&self, from: WarmFrom) -> bool {
        match from.ms {
            Some(_) => self.from.ms == from.ms,
            None => from.byte == self.from.byte || from.byte == Some(self.state.aim().start),
        }
    }
}

impl TorrentHandle {
    /// Start warming `file` from `start` (file-relative) for `ask` (seconds of
    /// media, or Auto), or refresh the session already warming it (moving its
    /// start and length to these). Returns its progress. Each call (and each
    /// [`Self::prebuffer_status`]) extends the lease (60 s by default).
    pub fn prebuffer(
        &self,
        file: FileIdx,
        start: u64,
        ask: impl Into<BufferAsk>,
    ) -> Result<PrebufferStatus, EngineError> {
        self.warm(file, WarmFrom::byte(start), ask, WarmSession::Shared)
    }

    /// Open a session of the caller's own warming `file` from `start`: other
    /// callers do not move it. Address it by its id afterwards. Fails with
    /// [`EngineError::Busy`] while the torrent has four such sessions.
    pub fn prebuffer_session(
        &self,
        file: FileIdx,
        start: u64,
        ask: impl Into<BufferAsk>,
    ) -> Result<PrebufferStatus, EngineError> {
        self.warm(file, WarmFrom::byte(start), ask, WarmSession::New)
    }

    /// Refresh session `id` of `file`, moving it to `start` and `ask`.
    /// [`EngineError::NotFound`] when no such session is live.
    pub fn prebuffer_refresh(
        &self,
        id: ReaderId,
        file: FileIdx,
        start: u64,
        ask: impl Into<BufferAsk>,
    ) -> Result<PrebufferStatus, EngineError> {
        self.warm(file, WarmFrom::byte(start), ask, WarmSession::Id(id))
    }

    /// Any of the three above, also for a playback time.
    pub fn warm(
        &self,
        file: FileIdx,
        from: WarmFrom,
        ask: impl Into<BufferAsk>,
        session: WarmSession,
    ) -> Result<PrebufferStatus, EngineError> {
        if let Some(refused) = self.inner.refusal() {
            return Err(refused);
        }
        let f = self.inner.meta.file(file).ok_or(EngineError::NoSuchFile)?;
        if from.byte.unwrap_or(0) >= f.len {
            return Err(EngineError::BadRange);
        }
        let from = self.with_time(file, from);
        // A bad number of seconds is no preference: Auto.
        let ask = match ask.into() {
            BufferAsk::Secs(s) if s.is_finite() && s >= 0.0 => BufferAsk::Secs(s.min(MAX_SECS)),
            _ => BufferAsk::Auto,
        };
        let (offset, end) = (f.offset, f.offset + f.len);
        let now = self.inner.clock.now();
        let mut sessions = lock(&self.inner.prebuffers);
        sessions.retain(|s| !s.state.is_gone());
        let existing = sessions.iter_mut().find(|s| {
            s.file == file
                && match session {
                    WarmSession::Shared => s.shared,
                    WarmSession::New => false,
                    WarmSession::Id(id) => s.id == id,
                }
        });
        if let Some(s) = existing {
            s.state.lease_until.store(
                now.saturating_add(self.inner.prebuffer_lease),
                Ordering::Release,
            );
            // Asked for again: a player that opened the file elsewhere earlier no
            // longer ends this session (a player that starts inside it still does).
            s.state.handoff_by.store(0, Ordering::Release);
            if s.ask != ask {
                // More may fit by now. If not, the next look says so again.
                s.state.crowded.store(false, Ordering::Relaxed);
            }
            s.ask = ask;
            store_ask(&s.state, ask);
            if !s.is_from(from) {
                s.from = from;
                {
                    let mut aim = s.state.aim();
                    *aim = self.aim(file, from);
                    let pos = offset + aim.start;
                    s.state.pos.store(pos, Ordering::Release);
                    s.state.crowded.store(false, Ordering::Relaxed);
                }
                if self
                    .inner
                    .ctl
                    .try_send(ActorMsg::ReaderMoved(s.id))
                    .is_err()
                {
                    s.state.moved_dirty.store(true, Ordering::Release);
                }
            }
            return Ok(self.session_status(s));
        }
        if matches!(session, WarmSession::Id(_)) {
            return Err(EngineError::NotFound);
        }
        if matches!(session, WarmSession::New)
            && sessions.iter().filter(|s| !s.shared).count() >= MAX_OWN_SESSIONS
        {
            return Err(EngineError::Busy);
        }
        let id = self.inner.claim_reader()?;
        let state = Arc::new(ReaderState::new(file, end, now, true));
        let aim = self.aim(file, from);
        let start = aim.start;
        *state.aim() = aim;
        let pos = offset + start;
        state.pos.store(pos, Ordering::Release);
        store_ask(&state, ask);
        state.lease_until.store(
            now.saturating_add(self.inner.prebuffer_lease),
            Ordering::Release,
        );
        self.inner.enlist(StreamEntry {
            id,
            file,
            start,
            end: f.len,
            opened: now,
            state: Arc::downgrade(&state),
            track_resume: true,
        });
        self.inner
            .ctl
            .try_send(ActorMsg::ReaderOpen {
                id,
                file,
                pos,
                plays: false,
                state: state.clone(),
            })
            .map_err(|_| EngineError::Busy)?;
        tracing::info!(
            torrent = %self.inner.meta.name,
            stream = id.0,
            file = file.0,
            start,
            ms = aim.ms,
            ?ask,
            "prebuffer started"
        );
        self.inner
            .counters
            .engine
            .stream_opens
            .inc(crate::metrics::STREAM_PREBUFFER);
        let session = Session {
            file,
            from,
            ask,
            id,
            state,
            shared: matches!(session, WarmSession::Shared),
        };
        let status = self.session_status(&session);
        sessions.push(session);
        Ok(status)
    }

    /// `from` with the time it stands for when it is the byte `file`'s saved mark
    /// resumes at: a client that knows only the bytes of the listing.
    fn with_time(&self, file: FileIdx, from: WarmFrom) -> WarmFrom {
        let (Some(byte @ 1..), None) = (from.byte, from.ms) else {
            return from;
        };
        let mark = || {
            let engine = self.inner.engine.upgrade()?;
            let records = lock(&engine.records);
            let rec = &records.get(&self.info_hash())?.rec;
            let len = self.inner.meta.file(file)?.len;
            rec.resume_of(file.0)?.start(len)
        };
        match mark().filter(|start| start.bytes.abs_diff(byte) <= SAME_BYTE) {
            Some(start) => WarmFrom::time(start.ms, Some(byte)),
            None => from,
        }
    }

    /// Where a session asked for `from` starts now: already at its time's place
    /// when the film's index was read, else waiting for it.
    fn aim(&self, file: FileIdx, from: WarmFrom) -> Aim {
        let known = from.ms.and_then(|ms| self.place_of(file, ms));
        let len = self.inner.meta.file(file).map_or(0, |f| f.len);
        let start = known.map(|place| place.start).or(from.byte).unwrap_or(0);
        Aim {
            start: start.min(len.saturating_sub(1)),
            lead: known.map_or(0, |place| place.lead),
            ms: from.ms,
            guessed: from.byte.is_some(),
            since: (from.ms.is_some() && known.is_none()).then(|| self.inner.clock.now()),
            estimated: false,
            detour: None,
        }
    }

    /// Progress of the shared session warming `file`, if one is live; refreshes
    /// its lease.
    pub fn prebuffer_status(&self, file: FileIdx) -> Option<PrebufferStatus> {
        self.status_where(|s| s.file == file && s.shared)
    }

    /// Progress of session `id` of `file`, if it is live; refreshes its lease. Its
    /// owner still waits, so a player that opened the file elsewhere is another
    /// viewer's and does not end it (one of a caller's own, not the shared one).
    pub fn prebuffer_session_status(&self, id: ReaderId, file: FileIdx) -> Option<PrebufferStatus> {
        self.status_where(|s| {
            let found = s.file == file && s.id == id;
            if found && !s.shared {
                s.state.handoff_by.store(0, Ordering::Release);
            }
            found
        })
    }

    fn status_where(&self, matches: impl Fn(&Session) -> bool) -> Option<PrebufferStatus> {
        let now = self.inner.clock.now();
        let mut sessions = lock(&self.inner.prebuffers);
        sessions.retain(|s| !s.state.is_gone());
        let s = sessions.iter().find(|s| matches(s))?;
        s.state.lease_until.store(
            now.saturating_add(self.inner.prebuffer_lease),
            Ordering::Release,
        );
        Some(self.session_status(s))
    }

    /// Progress of the session warming `file`, if one is live, without refreshing
    /// its lease: for observers that poll on their own schedule (the web console
    /// samples every second), which must not keep a session alive that its owner
    /// abandoned. Otherwise the same as [`Self::prebuffer_status`].
    /// The shared session is preferred to one of a caller's own.
    pub fn prebuffer_peek(&self, file: FileIdx) -> Option<PrebufferStatus> {
        let sessions = lock(&self.inner.prebuffers);
        let live = |s: &&Session| s.file == file && !s.state.is_gone();
        let s = sessions
            .iter()
            .filter(live)
            .find(|s| s.shared)
            .or_else(|| sessions.iter().find(live))?;
        Some(self.session_status(s))
    }

    /// [`Self::prebuffer_peek`] for session `id` of `file` alone.
    pub fn prebuffer_session_peek(&self, id: ReaderId, file: FileIdx) -> Option<PrebufferStatus> {
        let sessions = lock(&self.inner.prebuffers);
        let s = sessions
            .iter()
            .find(|s| s.file == file && s.id == id && !s.state.is_gone())?;
        Some(self.session_status(s))
    }

    /// End the shared session warming `file`, if any. What it fetched stays
    /// cached (and protected for the scheduler's linger) but is no longer kept
    /// warm.
    pub fn cancel_prebuffer(&self, file: FileIdx) {
        self.cancel_where(|s| s.file == file && s.shared);
    }

    /// End session `id` of `file`; false when it was not live.
    pub fn cancel_prebuffer_session(&self, id: ReaderId, file: FileIdx) -> bool {
        self.cancel_where(|s| s.file == file && s.id == id)
    }

    fn cancel_where(&self, matches: impl Fn(&Session) -> bool) -> bool {
        let mut sessions = lock(&self.inner.prebuffers);
        sessions.retain(|s| !s.state.is_gone());
        let Some(i) = sessions.iter().position(matches) else {
            return false;
        };
        let s = sessions.swap_remove(i);
        drop(sessions);
        // The flag ends it even if the message is lost (inbox full): the actor's
        // sweep closes readers marked closed.
        s.state.closed.store(true, Ordering::Release);
        let _ = self.inner.ctl.try_send(ActorMsg::ReaderClosed(s.id));
        tracing::info!(stream = s.id.0, file = s.file.0, "prebuffer cancelled");
        true
    }

    fn session_status(&self, s: &Session) -> PrebufferStatus {
        let meta = &self.inner.meta;
        let (offset, len) = meta.file(s.file).map_or((0, 0), |f| (f.offset, f.len));
        let st = &s.state;
        let aim = *st.aim();
        let needed = Some(st.needed_bps.load(Ordering::Relaxed)).filter(|&n| n > 0);
        let download = st.download_bps.load(Ordering::Relaxed);
        let window = match st.window.load(Ordering::Relaxed) {
            0 => self.inner.min_window,
            w => w,
        };
        let remaining = len.saturating_sub(aim.start);
        let probed = st.media_probed.load(Ordering::Relaxed);
        let seconds = buffer_secs(s.ask, needed, download, probed);
        // While Auto waits for the media rate, show the default's size.
        let secs = seconds.unwrap_or(DEFAULT_PREBUFFER_SECS);
        let asked = target_bytes(secs, needed, aim.lead, u64::MAX, remaining);
        let target = match (aim.since, aim.detour) {
            (None, None) => target_bytes(secs, needed, aim.lead, window, remaining),
            // The window is not planned at its start yet.
            _ => asked,
        };
        // Within a piece of what was asked counts as all of it: the window is
        // planned in whole pieces.
        let piece = meta.geometry.piece_len() as u64;
        let short = target.saturating_add(piece) < asked;
        let memory_limited = short
            && self.inner.engine.upgrade().is_none_or(|engine| {
                let burst = lock(&engine.burst).status(&engine.pool);
                burst.cap >= burst.limit
            });
        let from = offset + aim.start;
        let ready_bytes = ready_from(&meta.geometry, &self.inner.shared(), from, from + target);
        let crowded = ready_bytes > 0
            && (ready_bytes < target || short)
            && st.crowded.load(Ordering::Relaxed);
        let (target, memory_limited) = if crowded {
            (ready_bytes, true)
        } else {
            (target, memory_limited)
        };
        // Ready once it holds what was asked, or all the cache can hold of it:
        // while the cache may still grow toward it, the target is not final. Nor
        // is the start while it waits for the film's index.
        let ready = aim.since.is_none()
            && seconds.is_some()
            && ready_bytes >= target
            && (!short || memory_limited);
        // None too while it waits for something else than these bytes: for the film's
        // index to say where to start, or for its media rate.
        let left = target.saturating_sub(ready_bytes);
        let waits = aim.since.is_some() || aim.detour.is_some();
        let eta = (left > 0 && download > 0 && !waits)
            .then(|| Duration::from_secs_f64(left as f64 / download as f64));
        PrebufferStatus {
            id: s.id,
            shared: s.shared,
            file: s.file,
            start: aim.start,
            start_ms: aim.ms,
            ready_bytes,
            target_bytes: target,
            ready,
            asked_bytes: asked,
            memory_limited,
            health: st.health(),
            needed_bps: needed,
            download_bps: download,
            eta,
            auto: s.ask == BufferAsk::Auto,
            seconds,
        }
    }
}

/// Tell the actor what was asked.
fn store_ask(state: &ReaderState, ask: BufferAsk) {
    let secs = match ask {
        BufferAsk::Secs(s) => s,
        BufferAsk::Auto => f64::NAN,
    };
    state
        .prebuffer_secs
        .store(secs.to_bits(), Ordering::Relaxed);
}

/// Seconds of media a prebuffer holds: what was asked, or Auto's choice from the
/// media rate `needed` and the download rate (bytes/s). Auto without a media rate:
/// None while the container is being probed (`probed` false), then
/// [`DEFAULT_PREBUFFER_SECS`] (a container the prober cannot read). Auto is rounded
/// up to whole seconds, so the scheduler's target moves only when it matters.
pub(crate) fn buffer_secs(
    ask: BufferAsk,
    needed: Option<u64>,
    download: u64,
    probed: bool,
) -> Option<f64> {
    match ask {
        BufferAsk::Secs(s) => Some(s),
        BufferAsk::Auto => match needed {
            Some(n) => AutoBuffer::default()
                .secs(Some(n as f64), download as f64)
                .map(f64::ceil),
            None => probed.then_some(DEFAULT_PREBUFFER_SECS),
        },
    }
}

/// `seconds` of media at `needed` bytes/s (1 MB/s unknown), at least 1 MiB, then
/// at most `window` (the readahead the scheduler protects: a larger target could be
/// evicted before the player arrives, R2) and `remaining` (the rest of the file).
fn target_bytes(seconds: f64, needed: Option<u64>, lead: u64, window: u64, remaining: u64) -> u64 {
    let rate = needed.unwrap_or(DEFAULT_NEEDED) as f64;
    let want = (seconds * rate).min(u64::MAX as f64 / 2.0) as u64;
    want.max(MIN_TARGET)
        .saturating_add(lead)
        .min(window)
        .min(remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_waits_for_the_probe_then_follows_the_rates() {
        let auto = BufferAsk::Auto;
        // Fixed seconds are what was asked, probe or not.
        assert_eq!(buffer_secs(BufferAsk::Secs(7.5), None, 0, false), Some(7.5));
        // Auto: not decided while the container is probed, then the default
        // for a container the prober cannot read.
        assert_eq!(buffer_secs(auto, None, 9_000_000, false), None);
        assert_eq!(
            buffer_secs(auto, None, 9_000_000, true),
            Some(DEFAULT_PREBUFFER_SECS)
        );
        // A known rate: the rule, rounded up to whole seconds.
        assert_eq!(
            buffer_secs(auto, Some(8_000_000), 20_000_000, false),
            Some(3.0)
        );
        assert_eq!(
            buffer_secs(auto, Some(8_000_000), 5_000_000, true),
            Some(18.0)
        );
        assert_eq!(buffer_secs(auto, Some(8_000_000), 0, true), Some(30.0));
    }

    const MIB: u64 = 1 << 20;

    #[test]
    fn target_is_clamped() {
        // 10 s at 2.5 MB/s.
        assert_eq!(
            target_bytes(10.0, Some(2_500_000), 0, 64 * MIB, u64::MAX),
            25_000_000
        );
        // Unknown rate: 1 MB/s.
        assert_eq!(target_bytes(10.0, None, 0, 64 * MIB, u64::MAX), 10_000_000);
        // Floor 1 MiB, but never past the window or the file.
        assert_eq!(target_bytes(0.0, None, 0, 64 * MIB, u64::MAX), MIB);
        assert_eq!(target_bytes(0.1, None, 0, 512 * 1024, u64::MAX), 512 * 1024);
        assert_eq!(
            target_bytes(60.0, Some(8_000_000), 0, 18 * MIB, u64::MAX),
            18 * MIB
        );
        assert_eq!(target_bytes(10.0, None, 0, 64 * MIB, 3000), 3000);
        // What a player has before what it plays first comes on top.
        assert_eq!(
            target_bytes(10.0, None, MIB, 64 * MIB, u64::MAX),
            10_000_000 + MIB
        );
        assert_eq!(target_bytes(0.0, None, MIB, 64 * MIB, u64::MAX), 2 * MIB);
        assert_eq!(target_bytes(10.0, None, u64::MAX, 64 * MIB, 3000), 3000);
        assert_eq!(
            target_bytes(1e300, Some(u64::MAX), 0, 7 * MIB, u64::MAX),
            7 * MIB
        );
    }
}
