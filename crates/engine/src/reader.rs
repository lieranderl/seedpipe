//! A stream over one file's bytes (DESIGN §9). The hit path loads the verified piece
//! lock-free and yields zero-copy slices; a miss registers the task's waker and
//! re-checks before returning Pending, so a publish in between is never missed.

use std::{
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    task::{Context, Poll, Waker},
    time::Duration,
};

use bytes::Bytes;
use futures::Stream;
use seedpipe_sched::StreamError;
use seedpipe_store::TorrentShared;
use seedpipe_types::{FileIdx, Geometry, PieceIdx, ReaderId, SLAB_LEN, Tick, ticks};
use tokio::{sync::mpsc, time::Instant};

use seedpipe_types::Clock;

use crate::{EngineMetrics, StreamHealth, actor::ActorMsg, clock::MonoClock};

/// Position updates are sent on piece boundaries, at most this often.
const MOVED_EVERY: Duration = Duration::from_millis(50);
/// How far it reads inside a large piece before the actor is told, while the played
/// part of pieces is freed.
const PLAYED_EVERY: u64 = 1 << 20;
/// Watchdog steps (DESIGN §10): a wait that reached this one (3 s) may have paused
/// the film, one that reached the next (10 s) is warned of.
pub(crate) const PAUSED: u8 = 2;
const STUCK: u8 = 3;

/// What the log is to say about a reader's waits.
#[derive(Debug, Default)]
struct WaitLog {
    /// The watchdog step that the wait under way reached. The end of one that was
    /// warned of is logged too, once.
    step: u8,
    /// The reader failed or was dropped: nothing more to say about it.
    over: bool,
    /// Pauses the actor has not taken yet ([`ReaderState::take_pauses`]).
    pauses: Pauses,
}

/// How many times a film paused, and for how long in all. The first wait of a
/// stream does not count: every seek is a new stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pauses {
    pub count: u32,
    pub waited: Tick,
}

/// State shared between a reader and its torrent's actor.
pub(crate) struct ReaderState {
    /// The file, its torrent-offset end (exclusive), and when the reader opened.
    pub file: FileIdx,
    pub end: u64,
    pub opened: Tick,
    /// A prebuffer session (DESIGN §9): the engine holds the reader so the scheduler
    /// fetches ahead of a player that has not connected yet. Nothing polls it, so it
    /// never goes idle and is never paused; its lease ends it.
    pub prebuffer: bool,
    failed: Mutex<Option<StreamError>>,
    waker: Mutex<Option<Waker>>,
    waits: Mutex<WaitLog>,
    /// Set when an event could not be sent (actor inbox full); the actor sweeps.
    pub moved_dirty: AtomicBool,
    /// Piece + 1 whose `ReaderWaiting` could not be sent (0 = none).
    pub waiting_dirty: AtomicU64,
    pub closed: AtomicBool,
    removed: AtomicBool,
    pub pos: AtomicU64,
    /// Clock tick of the last frame handed out while no poll has come since (the
    /// player is not reading); 0 while the reader is being polled or waits for data.
    pub idle_since: AtomicU64,
    /// The actor reported this reader Paused; the next poll resumes it.
    pub paused: AtomicBool,
    /// Clock tick of the first poll after the last pause (0 = never paused).
    pub resumed: AtomicU64,
    /// Clock tick since which the reader has waited for a piece (0 = not waiting).
    pub waiting_since: AtomicU64,
    /// Bytes handed to the player so far.
    pub served: AtomicU64,
    /// Clock tick when the reader last stopped waiting for a piece (0 = never).
    pub wait_ended: AtomicU64,
    /// Playback health verdict ([`StreamHealth`] as u8), its media rate (bytes/s,
    /// 0 = unknown) and the torrent's smoothed download rate. Written by the actor.
    pub health: AtomicU8,
    pub needed_bps: AtomicU64,
    pub download_bps: AtomicU64,
    /// Readahead bytes the scheduler fetches and protects for this reader (0 = not
    /// planned yet). Written by the actor.
    pub window: AtomicU64,
    /// Prebuffer: clock tick the lease runs out (refreshed by status calls), and the
    /// deadline set when a player opened the same file elsewhere (0 = none).
    pub lease_until: AtomicU64,
    pub handoff_by: AtomicU64,
    /// Prebuffer: the scheduler keeps what it has while that player opens the
    /// file (`Event::PrebufferHold`). Kept by the actor.
    pub held: AtomicBool,
    /// Prebuffer: the seconds of media asked for (`f64` bits; 0 = none, NaN =
    /// Auto: one word, so the actor never reads half of a change), set by the
    /// caller, and the bytes last told to the scheduler
    /// (`Event::PrebufferTarget`), kept by the actor.
    pub prebuffer_secs: AtomicU64,
    pub prebuffer_sent: AtomicU64,
    /// The file's container probe is over, with or without a media rate.
    /// Written by the actor.
    pub media_probed: AtomicBool,
    /// Prebuffer: it holds all it is going to get, as other films' readers keep the
    /// rest of the cache. Kept by the actor until it moves or is asked for another
    /// length, with what it held and was getting next (bytes), and when that last grew.
    pub crowded: AtomicBool,
    pub gained: AtomicU64,
    pub gained_at: AtomicU64,
    /// Prebuffer: where it warms from. Set by the caller, and by the actor once
    /// the film's index says where the caller's time is.
    aim: Mutex<Aim>,
}

/// Where a prebuffer warms from. The reader's `pos` changes only together with
/// it, under its lock.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Aim {
    /// File offset it warms from.
    pub start: u64,
    /// How much of what follows a player has before what it plays first
    /// ([`crate::places::Place`]): on top of the seconds asked for.
    pub lead: u64,
    /// The playback time wanted there, if the caller gave one.
    pub ms: Option<u64>,
    /// `start` was given, rather than a stand-in for a time with no byte to it.
    pub guessed: bool,
    /// Since when `start` waits for the film's index to say where `ms` is;
    /// `None` when it is not waiting.
    pub since: Option<Tick>,
    /// `start` is an estimate, as the index did not come in time. When it comes
    /// after all, `start` is corrected.
    pub estimated: bool,
    /// What the reader gets while it waits (torrent offsets), kept by the actor:
    /// the file's head, then the index.
    pub detour: Option<(u64, u64)>,
}

impl Aim {
    /// Whether it warms a place where playback goes on, also while that is not
    /// known yet, rather than the start of the file.
    pub fn resumes(&self) -> bool {
        self.start > 0 || self.since.is_some()
    }
}

impl ReaderState {
    pub fn new(file: FileIdx, end: u64, opened: Tick, prebuffer: bool) -> Self {
        Self {
            file,
            end,
            opened,
            prebuffer,
            failed: Mutex::default(),
            waker: Mutex::default(),
            waits: Mutex::default(),
            moved_dirty: AtomicBool::default(),
            waiting_dirty: AtomicU64::default(),
            closed: AtomicBool::default(),
            removed: AtomicBool::default(),
            pos: AtomicU64::default(),
            idle_since: AtomicU64::default(),
            paused: AtomicBool::default(),
            resumed: AtomicU64::default(),
            waiting_since: AtomicU64::default(),
            served: AtomicU64::default(),
            wait_ended: AtomicU64::default(),
            health: AtomicU8::default(),
            needed_bps: AtomicU64::default(),
            download_bps: AtomicU64::default(),
            window: AtomicU64::default(),
            lease_until: AtomicU64::default(),
            handoff_by: AtomicU64::default(),
            held: AtomicBool::default(),
            prebuffer_secs: AtomicU64::default(),
            prebuffer_sent: AtomicU64::default(),
            media_probed: AtomicBool::default(),
            crowded: AtomicBool::default(),
            gained: AtomicU64::default(),
            gained_at: AtomicU64::new(opened),
            aim: Mutex::default(),
        }
    }

    pub fn aim(&self) -> std::sync::MutexGuard<'_, Aim> {
        Self::lock(&self.aim)
    }

    pub fn health(&self) -> StreamHealth {
        StreamHealth::from_u8(self.health.load(Ordering::Relaxed))
    }

    /// The reader is over: closed by its owner or removed with the torrent.
    pub fn is_gone(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.removed.load(Ordering::Acquire)
    }

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Actor side: the wait under way reached watchdog step `step`. `warn` says so
    /// in the log if it is that long, unless the wait just ended or was warned of
    /// before: each warning gets one ending.
    pub fn escalate(&self, step: u8, warn: impl FnOnce()) {
        let mut waits = Self::lock(&self.waits);
        if waits.over || step <= waits.step || self.waiting_since.load(Ordering::Acquire) == 0 {
            return;
        }
        if step >= STUCK {
            warn();
        }
        waits.step = step;
    }

    /// Reader side: the wait under way, if any, is over at `now`. Returns how long
    /// it took if the actor warned of it.
    fn end_wait(&self, now: Tick, dropped: bool) -> Option<Tick> {
        let mut waits = Self::lock(&self.waits);
        let failed = waits.over;
        waits.over |= dropped;
        let since = self.waiting_since.swap(0, Ordering::AcqRel);
        let step = std::mem::take(&mut waits.step);
        if since == 0 || failed {
            return None;
        }
        let waited = now.saturating_sub(since);
        if step >= PAUSED && self.served.load(Ordering::Relaxed) > 0 {
            waits.pauses.count += 1;
            waits.pauses.waited += waited;
        }
        (step >= STUCK).then_some(waited)
    }

    /// Actor side: the pauses since the last call.
    pub fn take_pauses(&self) -> Pauses {
        std::mem::take(&mut Self::lock(&self.waits).pauses)
    }

    /// Actor side: end the stream with `err` and wake the reader. `warn` says so
    /// in the log, which is the ending of an earlier warning too.
    pub fn fail(&self, err: StreamError, warn: impl FnOnce()) {
        {
            let mut waits = Self::lock(&self.waits);
            if !waits.over {
                warn();
            }
            waits.over = true;
        }
        *Self::lock(&self.failed) = Some(err);
        if let Some(w) = Self::lock(&self.waker).take() {
            w.wake();
        }
    }

    /// Actor side: the torrent is going away; end the stream with an error.
    pub fn remove(&self) {
        self.removed.store(true, Ordering::Release);
        if let Some(w) = Self::lock(&self.waker).take() {
            w.wake();
        }
    }

    fn failure(&self) -> Option<ReadError> {
        if self.removed.load(Ordering::Acquire) {
            return Some(ReadError::Removed);
        }
        Self::lock(&self.failed).map(ReadError::Stalled)
    }
}

/// Error ending a stream after its headers went out. The HTTP layer resets the
/// connection on it rather than ending the body cleanly.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("stream stalled: {0:?}")]
    Stalled(StreamError),
    #[error("the torrent was removed")]
    Removed,
}

/// Bytes `start..end` (torrent offsets) of one file, as a stream of frames of at
/// most 64 KiB.
pub struct FileReader {
    id: ReaderId,
    shared: Arc<TorrentShared>,
    geom: Arc<Geometry>,
    ctl: mpsc::Sender<ActorMsg>,
    state: Arc<ReaderState>,
    clock: Arc<MonoClock>,
    metrics: Arc<EngineMetrics>,
    pos: u64,
    end: u64,
    last_moved: Option<(u32, Instant)>,
    /// The last position told to the actor.
    last_told: u64,
    waiting: Option<PieceIdx>,
    registered: Option<(PieceIdx, Waker)>,
}

impl FileReader {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        id: ReaderId,
        shared: Arc<TorrentShared>,
        geom: Arc<Geometry>,
        ctl: mpsc::Sender<ActorMsg>,
        state: Arc<ReaderState>,
        clock: Arc<MonoClock>,
        metrics: Arc<EngineMetrics>,
        start: u64,
        end: u64,
    ) -> Self {
        state.pos.store(start, Ordering::Release);
        Self {
            id,
            shared,
            geom,
            ctl,
            state,
            clock,
            metrics,
            pos: start,
            end,
            last_moved: None,
            last_told: start,
            waiting: None,
            registered: None,
        }
    }

    pub fn id(&self) -> ReaderId {
        self.id
    }

    /// Torrent offset of the next byte this reader yields.
    pub fn position(&self) -> u64 {
        self.pos
    }

    pub fn remaining(&self) -> u64 {
        self.end - self.pos
    }

    fn send(&self, msg: ActorMsg) -> bool {
        self.ctl.try_send(msg).is_ok()
    }

    fn moved(&mut self, piece: u32) {
        self.state.pos.store(self.pos, Ordering::Release);
        let now = Instant::now();
        let due = match self.last_moved {
            None => true,
            Some((p, at)) => p != piece && now.duration_since(at) >= MOVED_EVERY,
        };
        if due {
            self.last_moved = Some((piece, now));
            self.last_told = self.pos;
            if !self.send(ActorMsg::ReaderMoved(self.id)) {
                self.state.moved_dirty.store(true, Ordering::Release);
            }
        } else if self.pos - self.last_told >= PLAYED_EVERY && self.trims() {
            self.last_told = self.pos;
            self.send(ActorMsg::ReaderPlayed(self.id));
        }
    }

    /// Whether the cap holds fewer than 4 pieces: their played part is freed as
    /// this reader moves on (R3).
    fn trims(&self) -> bool {
        self.shared.cap_bytes() < 4 * u64::from(self.geom.piece_len())
    }

    fn unregister(&mut self) {
        if let Some((p, w)) = self.registered.take() {
            self.shared.waiters().unregister(p, &w);
        }
    }

    /// Try to yield the next frame from verified memory.
    fn hit(&mut self, piece: PieceIdx) -> Option<Bytes> {
        let v = self.shared.get(piece)?;
        let start = self.geom.piece_range(piece).start;
        let off = (self.pos - start) as u32;
        let max = (self.end - self.pos).min(SLAB_LEN as u64) as u32;
        let frame = v.slice(off, max);
        if frame.is_empty() {
            return None;
        }
        Some(frame)
    }
}

impl Stream for FileReader {
    type Item = Result<Bytes, ReadError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        // Being polled: not idle. A reader the actor paused resumes with its position.
        this.state.idle_since.store(0, Ordering::Release);
        if this.state.paused.swap(false, Ordering::AcqRel) {
            this.state
                .resumed
                .store(this.clock.now(), Ordering::Release);
            this.state.pos.store(this.pos, Ordering::Release);
            if !this.send(ActorMsg::ReaderMoved(this.id)) {
                this.state.moved_dirty.store(true, Ordering::Release);
            }
        }
        if let Some(err) = this.state.failure() {
            return Poll::Ready(Some(Err(err)));
        }
        if this.pos >= this.end {
            return Poll::Ready(None);
        }
        let Some(piece) = this.geom.piece_at(this.pos) else {
            return Poll::Ready(None);
        };
        for attempt in 0..2 {
            if let Some(frame) = this.hit(piece) {
                this.unregister();
                this.waiting = None;
                this.state.waiting_dirty.store(0, Ordering::Release);
                // Only this reader starts a wait: no lock on the way without one.
                if this.state.waiting_since.load(Ordering::Acquire) != 0 {
                    let now = this.clock.now().max(1);
                    let warned = this.state.end_wait(now, false);
                    this.state.wait_ended.store(now, Ordering::Release);
                    if let Some(waited) = warned {
                        tracing::warn!(
                            waited_s = waited / ticks::secs(1),
                            stream = this.id.0,
                            "stream went on"
                        );
                    }
                }
                let len = frame.len() as u64;
                if this.state.served.fetch_add(len, Ordering::Relaxed) == 0 {
                    let waited = this.clock.now().saturating_sub(this.state.opened);
                    this.metrics.stream_first_byte.observe_micros(waited);
                }
                this.metrics
                    .stream_served_bytes
                    .fetch_add(len, Ordering::Relaxed);
                this.pos += frame.len() as u64;
                this.moved(piece.get());
                // Until the next poll, the player holds the bytes: idle from now.
                this.state
                    .idle_since
                    .store(this.clock.now().max(1), Ordering::Release);
                return Poll::Ready(Some(Ok(frame)));
            }
            if attempt == 0 {
                // Register, then re-check (the publisher stores, then wakes).
                // Always register: a wake removes the entry, so `registered`
                // only says what to unregister later. If the piece was woken
                // for and then evicted before this poll, the entry is gone and
                // the scheduler forgot the wait: send ReaderWaiting again.
                // (The waker may differ from the last poll's, so ask the map.)
                let mut consumed = false;
                if let Some((p, w)) = this.registered.take() {
                    if p == piece && w.will_wake(cx.waker()) {
                        this.registered = Some((p, w));
                    } else {
                        let removed = this.shared.waiters().unregister(p, &w);
                        consumed = p == piece && !removed;
                    }
                }
                let inserted = this.shared.waiters().register(piece, cx.waker());
                if consumed || (inserted && this.registered.is_some()) {
                    this.waiting = None;
                }
                this.registered = Some((piece, cx.waker().clone()));
                *ReaderState::lock(&this.state.waker) = Some(cx.waker().clone());
                if let Some(err) = this.state.failure() {
                    return Poll::Ready(Some(Err(err)));
                }
            }
        }
        if this.state.waiting_since.load(Ordering::Acquire) == 0 {
            this.state
                .waiting_since
                .store(this.clock.now().max(1), Ordering::Release);
        }
        if this.waiting != Some(piece) {
            this.state.pos.store(this.pos, Ordering::Release);
            if this.send(ActorMsg::ReaderWaiting { id: this.id, piece }) {
                this.state.waiting_dirty.store(0, Ordering::Release);
            } else {
                // Inbox full: the actor sweeps this flag on its next turn.
                this.state
                    .waiting_dirty
                    .store(piece.get() as u64 + 1, Ordering::Release);
            }
            this.waiting = Some(piece);
        }
        Poll::Pending
    }
}

impl Drop for FileReader {
    fn drop(&mut self) {
        self.unregister();
        // "closed" is the player, a write that timed out, or the server's end:
        // they look the same from here.
        let why = match self.state.failure() {
            _ if self.pos >= self.end => "all_sent",
            Some(ReadError::Removed) => "removed",
            Some(ReadError::Stalled(_)) => "failed",
            None => "closed",
        };
        tracing::info!(
            stream = self.id.0,
            served = self.state.served.load(Ordering::Relaxed),
            %why,
            "stream closed"
        );
        if let Some(waited) = self.state.end_wait(self.clock.now(), true) {
            tracing::warn!(
                waited_s = waited / ticks::secs(1),
                stream = self.id.0,
                "stream closed while waiting"
            );
        }
        if !self.send(ActorMsg::ReaderClosed(self.id)) {
            self.state.closed.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use librqbit_sha1_wrapper::{ISha1, Sha1};
    use seedpipe_store::{PoolConfig, SlabPool, TorrentStore};
    use seedpipe_types::{Admit, BLOCK_LEN, Gen, ManualClock, PeerSlot, SlabBudget};

    use super::*;

    struct Flag(AtomicBool);
    impl std::task::Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    const P0: PieceIdx = PieceIdx(0);

    /// Reserve, fill, hash and publish `p`, as the actor would.
    fn download(store: &mut TorrentStore, p: PieceIdx, generation: Gen, data: &[u8]) {
        let piece = store.begin(p, generation).unwrap();
        store
            .budget()
            .try_reserve(piece.num_slabs(), Admit::Normal)
            .unwrap();
        for b in 0..piece.num_blocks() {
            let mut claim = piece.claim(b, piece.generation()).unwrap();
            let start = b as usize * BLOCK_LEN as usize;
            let len = claim.buf().len();
            claim.buf().copy_from_slice(&data[start..start + len]);
            assert!(claim.commit(PeerSlot(1)));
        }
        let mut h = Sha1::new();
        h.update(data);
        assert!(piece.finish_hash(&h.finish()).unwrap());
        store.publish(p, generation).unwrap();
    }

    fn waits(rx: &mut mpsc::Receiver<ActorMsg>) -> Vec<PieceIdx> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|m| match m {
                ActorMsg::ReaderWaiting { piece, .. } => Some(piece),
                _ => None,
            })
            .collect()
    }

    /// Each warning of a wait gets one ending, also when the wait ends or the
    /// reader goes while the actor is about to warn.
    #[test]
    fn a_warned_wait_ends_once() {
        const S: Tick = ticks::secs(1);
        let st = ReaderState::new(FileIdx(0), 1, 0, false);
        let warned = std::cell::Cell::new(0);
        let warn = || warned.set(warned.get() + 1);
        let wait = |from| st.waiting_since.store(from, Ordering::Release);

        st.escalate(STUCK, warn);
        assert_eq!(warned.get(), 0, "the data came first");
        wait(S);
        st.escalate(STUCK, warn);
        st.escalate(STUCK, warn);
        assert_eq!(warned.get(), 1, "one wait, one warning");
        assert_eq!(st.end_wait(20 * S, false), Some(19 * S));
        assert_eq!(st.end_wait(20 * S, false), None);
        wait(21 * S);
        assert_eq!(st.end_wait(24 * S, false), None, "not warned of");

        wait(30 * S);
        st.escalate(STUCK, warn);
        let err = StreamError::StallTimeout {
            holders: 0,
            peers: 0,
            cause: seedpipe_sched::StallCause::NoHolder,
        };
        st.fail(err, warn);
        assert_eq!(warned.get(), 3);
        assert_eq!(st.end_wait(60 * S, true), None, "the failure was the end");

        let st = ReaderState::new(FileIdx(0), 1, 0, false);
        st.waiting_since.store(S, Ordering::Release);
        assert_eq!(st.end_wait(5 * S, true), None);
        st.fail(err, warn);
        assert_eq!(warned.get(), 3, "dropped before it failed");
    }

    #[test]
    fn only_long_waits_after_the_first_bytes_are_pauses() {
        const S: Tick = ticks::secs(1);
        let st = ReaderState::new(FileIdx(0), 1, 0, false);
        let wait = |secs: Tick| {
            st.waiting_since.store(S, Ordering::Release);
            for (step, after) in [(1, 1), (PAUSED, 3), (STUCK, 10)] {
                if secs >= after {
                    st.escalate(step, || ());
                }
            }
            st.end_wait(S + secs * S, false);
        };
        wait(9);
        assert_eq!(st.take_pauses(), Pauses::default(), "a seek's own wait");
        st.served.store(1, Ordering::Relaxed);
        wait(2);
        wait(3);
        wait(12);
        let pauses = Pauses {
            count: 2,
            waited: 15 * S,
        };
        assert_eq!(st.take_pauses(), pauses);
        assert_eq!(st.take_pauses(), Pauses::default(), "taken");
    }

    /// A wake consumes the reader's registration. If the piece is evicted
    /// before the reader polls again, that poll must register again and tell
    /// the scheduler again, or the next publish wakes nobody.
    #[test]
    fn a_piece_evicted_between_wake_and_poll_still_wakes_the_reader() {
        evicted_between_wake_and_poll(false);
    }

    /// As above, polled with a new waker after the eviction (another task or
    /// a combinator): the wait must be sent again all the same.
    #[test]
    fn a_new_waker_after_the_eviction_still_resends_the_wait() {
        evicted_between_wake_and_poll(true);
    }

    fn evicted_between_wake_and_poll(new_waker: bool) {
        let cfg = PoolConfig {
            cap_bytes: 8 << 20,
            hot_bytes: 1 << 20,
            ..PoolConfig::default()
        };
        let pool = SlabPool::new(cfg, Arc::new(ManualClock::new(0)));
        let len = SLAB_LEN;
        let geom = Arc::new(Geometry::new(len, &[u64::from(len)]).unwrap());
        let mut store = TorrentStore::new(&pool, &geom, Box::new(|_, _| {}));
        store.begin_turn();
        let (tx, mut rx) = mpsc::channel(16);
        let mut reader = FileReader::new(
            ReaderId(1),
            store.shared().clone(),
            geom,
            tx,
            Arc::new(ReaderState::new(FileIdx(0), u64::from(len), 1, false)),
            Arc::new(MonoClock::new()),
            Arc::new(EngineMetrics::default()),
            0,
            u64::from(len),
        );
        let flag = Arc::new(Flag(AtomicBool::new(false)));
        let waker = Waker::from(flag.clone());
        let mut cx = Context::from_waker(&waker);
        let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();

        assert!(Pin::new(&mut reader).poll_next(&mut cx).is_pending());
        assert_eq!(waits(&mut rx), [P0]);

        download(&mut store, P0, Gen(0), &data);
        assert!(flag.0.swap(false, Ordering::SeqCst), "publish wakes");
        assert!(store.shared().evict(P0));

        let flag2 = Arc::new(Flag(AtomicBool::new(false)));
        let waker2 = Waker::from(flag2.clone());
        let (flag, waker) = if new_waker {
            (flag2, waker2)
        } else {
            (flag, waker)
        };
        let mut cx = Context::from_waker(&waker);
        assert!(Pin::new(&mut reader).poll_next(&mut cx).is_pending());
        assert_eq!(
            waits(&mut rx),
            [P0],
            "the scheduler hears of the wait again"
        );
        assert!(Pin::new(&mut reader).poll_next(&mut cx).is_pending());
        assert!(waits(&mut rx).is_empty(), "a spurious poll sends nothing");

        download(&mut store, P0, Gen(1), &data);
        assert!(
            flag.0.load(Ordering::SeqCst),
            "the second publish wakes too"
        );
        let Poll::Ready(Some(Ok(frame))) = Pin::new(&mut reader).poll_next(&mut cx) else {
            panic!("the piece is readable");
        };
        assert_eq!(frame[..], data[..frame.len()]);
    }
}
