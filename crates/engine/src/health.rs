//! Playback health: whether a stream's torrent downloads fast enough to play it
//! smoothly. The actor computes a verdict per open reader about once a second from
//! a few scalars and stores it in the reader's shared state.

use seedpipe_types::{FileIdx, ReaderId, Tick, ticks};

/// How well a stream keeps up. Ordered "worse is greater", so `max()` gives the
/// worst of several.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StreamHealth {
    /// Not enough evidence yet (warm-up, no media rate known).
    #[default]
    Unknown,
    Ok,
    /// Downloads only a little faster than the media plays.
    Marginal,
    /// Downloads slower than the media plays: playback will stall.
    TooSlow,
}

impl StreamHealth {
    /// `"unknown"`, `"ok"`, `"marginal"` or `"too_slow"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ok => "ok",
            Self::Marginal => "marginal",
            Self::TooSlow => "too_slow",
        }
    }

    pub(crate) fn to_u8(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Ok,
            2 => Self::Marginal,
            3 => Self::TooSlow,
            _ => Self::Unknown,
        }
    }
}

impl std::fmt::Display for StreamHealth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// No verdict before a reader is this old, or has read this long since a pause.
pub(crate) const WARM_UP: Tick = ticks::secs(5);
/// Nor before this while nothing has arrived, if the player has some of the film:
/// it plays from its own buffer while the peers come back. When it really waits,
/// the stall warning says so by then.
const NO_DATA: Tick = ticks::secs(10);
/// ρ = download / needed thresholds: enter below, leave above.
const TOO_SLOW_ENTER: f64 = 1.0;
const TOO_SLOW_LEAVE: f64 = 1.15;
const MARGINAL_ENTER: f64 = 1.3;
const MARGINAL_LEAVE: f64 = 1.45;
/// Without a media rate: flowing this long without a wait is Ok.
const FLOWING_OK: Tick = ticks::secs(10);

/// Time constant of the smoothed download rate the verdicts use.
const DL_TAU: Tick = ticks::secs(5);

/// The torrent download rate smoothed over its 1 s samples (EWMA, τ = 5 s), so one
/// bad second does not flip a verdict. It starts at the first non-zero sample: the
/// seconds before any data flows (peers still connecting) are the warm-up's to
/// cover, and would otherwise drag the first verdicts down for a while.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Smoothed {
    value: f64,
    /// Tick of the last sample (0 = no data yet).
    at: Tick,
}

impl Smoothed {
    pub fn update(&mut self, sample: u64, now: Tick) {
        let sample = sample as f64;
        if self.at == 0 {
            if sample > 0.0 {
                self.value = sample;
                self.at = now.max(1);
            }
            return;
        }
        let dt = now.saturating_sub(self.at);
        if dt == 0 {
            return;
        }
        let a = 1.0 - (-(dt as f64) / DL_TAU as f64).exp();
        self.value += a * (sample - self.value);
        self.at = now;
    }

    /// Bytes/s (0 before any data).
    pub fn get(&self) -> u64 {
        self.value as u64
    }
}

/// The torrent's speed while the buffer of one of its streams is low and its peers are
/// kept busy. Once the buffer is full, or all that is wanted is on its way, the download
/// goes at the film's pace, and that says nothing about the connection.
///
/// Measured from look to look. Only those times count, and they add up until the buffer
/// was good for [`WARM_UP`]: where one piece is half of it, it gets good and low in turns.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LowBuffer {
    /// The last look: when, whether the buffer was low, what was left to fetch into it
    /// and what the torrent had received.
    at: Tick,
    low: bool,
    left: u64,
    received: u64,
    /// Since when the buffer is good, or low.
    turned: Tick,
    /// Since the last look: a peer that sends had nothing to send,
    idle: bool,
    /// and none of them had.
    dry: bool,
    /// Whether they had nothing to send before it.
    was_dry: bool,
    /// The time measured so far, which is also the clock of `speed`.
    measured: Tick,
    speed: Smoothed,
}

impl LowBuffer {
    /// Whether it matters what the peers do until the next look.
    pub fn is_low(&self) -> bool {
        self.low
    }

    /// Between two looks: whether requests are on the wire, and whether a peer that
    /// would send has none.
    pub fn wire(&mut self, busy: bool, idle: bool) {
        self.idle |= idle;
        self.dry |= idle && !busy;
    }

    /// Whether a buffer is low at `now`, the bytes left to fetch into it, and what the
    /// torrent has received so far.
    pub fn look(&mut self, low: bool, left: u64, received: u64, now: Tick) {
        let took = now.saturating_sub(self.at);
        let came = received.saturating_sub(self.received);
        // More than was left can come without a pause too, as the player moves on.
        let paced = self.dry || self.idle && came >= self.left;
        if low && self.low && took > 0 && !paced {
            self.measured += took;
            let rate = u128::from(came) * u128::from(ticks::secs(1)) / u128::from(took);
            self.speed.update(rate as u64, self.measured);
        }
        if low != self.low {
            self.turned = now;
        } else if !low && now.saturating_sub(self.turned) >= WARM_UP {
            (self.measured, self.speed) = (0, Smoothed::default());
        }
        (self.at, self.low, self.left, self.received) = (now, low, left, received);
        self.was_dry = std::mem::take(&mut self.dry);
        self.idle = false;
    }

    /// Bytes/s (0 before any data).
    pub fn speed(&self) -> u64 {
        self.speed.get()
    }

    pub fn measured(&self) -> Tick {
        self.measured
    }

    /// The peers could have sent more than they were asked for before the last look.
    pub fn was_dry(&self) -> bool {
        self.was_dry
    }
}

/// What one verdict looks at.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Input {
    /// Time since the reader opened, or went on after a pause.
    pub age: Tick,
    /// Media rate (bytes/s): probed, else the sampled playback rate.
    pub needed: Option<u64>,
    /// Torrent download rate (bytes/s) while a buffer is low ([`LowBuffer`]),
    pub download: u64,
    /// and for how long that was measured.
    pub measured: Tick,
    /// A moment ago the peers had nothing left to send ([`LowBuffer::was_dry`]).
    pub dry: bool,
    /// Data arrives, whatever the buffer.
    pub arrives: bool,
    /// Every byte from the position to the reader's end is verified in memory.
    pub all_resident: bool,
    /// More than half of the readahead the scheduler protects is there, or nearly all
    /// that a prebuffer waits for: the download is not what limits the stream, whatever
    /// its rate says (the scheduler stops fetching when it is filled).
    pub buffer_full: bool,
    /// How long the reader has waited for a piece (None = not waiting).
    pub waiting: Option<Tick>,
    /// Bytes handed to the player.
    pub served: u64,
    /// Time since the reader last stopped waiting (or opened, or went on after a
    /// pause), while not waiting.
    pub flowing: Tick,
    /// The scheduler's stall threshold that pokes discovery (stall_ladder[1], 3 s).
    pub stall_after: Tick,
    /// The one that warns (stall_ladder[2], 10 s): past it the stream is stuck,
    /// however fast the torrent's other pieces arrive.
    pub stuck_after: Tick,
}

/// The next verdict for a reader whose last one was `prev`.
pub(crate) fn verdict(prev: StreamHealth, i: &Input) -> StreamHealth {
    if i.all_resident {
        return StreamHealth::Ok;
    }
    if i.age < WARM_UP || (i.age < NO_DATA && !i.arrives && i.served > 0) {
        return StreamHealth::Unknown;
    }
    match i.needed.filter(|&n| n > 0) {
        Some(needed) => {
            if i.buffer_full && i.waiting.is_none() {
                return StreamHealth::Ok;
            }
            let rho = i.download as f64 / needed as f64;
            // The buffer was fine a moment ago, or is but for the piece it waits for.
            let unproven = i.measured < WARM_UP;
            // The torrent's rate may be another file's, or that of pieces further on.
            if (unproven || rho >= TOO_SLOW_ENTER) && i.waiting.is_some_and(|w| w >= i.stuck_after)
            {
                return StreamHealth::Unknown;
            }
            if unproven {
                return match () {
                    // It stops, and not for the speed: a small cache, a rare piece.
                    () if i.flowing < WARM_UP => StreamHealth::Unknown,
                    // All that was wanted came: it is the film that takes no more.
                    () if i.dry => StreamHealth::Ok,
                    () => prev,
                };
            }
            match prev {
                StreamHealth::TooSlow if rho <= TOO_SLOW_LEAVE => StreamHealth::TooSlow,
                StreamHealth::TooSlow | StreamHealth::Marginal if rho <= MARGINAL_LEAVE => {
                    if rho < TOO_SLOW_ENTER {
                        StreamHealth::TooSlow
                    } else {
                        StreamHealth::Marginal
                    }
                }
                _ if rho < TOO_SLOW_ENTER => StreamHealth::TooSlow,
                _ if rho < MARGINAL_ENTER => StreamHealth::Marginal,
                _ => StreamHealth::Ok,
            }
        }
        None => {
            if i.waiting.is_some_and(|w| w >= i.stall_after) && i.served > 0 {
                StreamHealth::TooSlow
            } else if i.waiting.is_none() && i.served > 0 && i.flowing >= FLOWING_OK {
                StreamHealth::Ok
            } else {
                StreamHealth::Unknown
            }
        }
    }
}

/// A film that was not too slow for this long, as it was fast enough, paused or
/// closed, gets a warning of its own the next time. Until then its slow times are one
/// spell, which the log sums up for the first time after as long,
const SLOW_SPELL: Tick = ticks::secs(300);
/// and again after this long, while it goes on.
const SLOW_EVERY: Tick = ticks::secs(600);

/// A film that gets too slow again and again: its speed swings around the one it
/// needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SlowSpell {
    pub file: FileIdx,
    /// The first stream that was slow. Every line about the spell names it, so that
    /// the later ones can take the place of the first.
    pub stream: ReaderId,
    /// How often the film got too slow, in whichever stream,
    pub times: u32,
    /// the lowest download rate meanwhile, and the media rate.
    pub lowest: u64,
    pub needed: Option<u64>,
    since: Tick,
    /// When it was last too slow.
    last: Tick,
    /// The `times` that the log has, and when it gets the next ones.
    logged: u32,
    next: Tick,
}

impl SlowSpell {
    /// From the first time to the last.
    pub fn lasted(&self) -> Tick {
        self.last.saturating_sub(self.since)
    }
}

/// What a torrent's log has of its slow films, by file: a player that seeks or
/// connects again is a new stream each time.
#[derive(Debug, Default)]
pub(crate) struct SlowLog(Vec<SlowSpell>);

impl SlowLog {
    /// `stream` of `file` is too slow at `now`; the streams were last looked at at
    /// `before`. Returns the spell if it begins here, which is to be logged at once.
    /// Call [`SlowLog::due`] first: it ends the spells that are over.
    pub fn slow(
        &mut self,
        (before, now): (Tick, Tick),
        (file, stream): (FileIdx, ReaderId),
        download: u64,
        needed: Option<u64>,
    ) -> Option<SlowSpell> {
        if let Some(s) = self.0.iter_mut().find(|s| s.file == file) {
            // Not while another stream of the film still was: that is one time.
            s.times += u32::from(s.last < before);
            s.last = now;
            s.lowest = s.lowest.min(download);
            s.needed = needed.or(s.needed);
            return None;
        }
        let spell = SlowSpell {
            file,
            stream,
            times: 1,
            lowest: download,
            needed,
            since: now,
            last: now,
            logged: 1,
            next: now.saturating_add(SLOW_SPELL),
        };
        self.0.push(spell);
        Some(spell)
    }

    /// When [`SlowLog::due`] next has something to log.
    pub fn due_at(&self) -> Option<Tick> {
        let unsaid = self.0.iter().filter(|s| s.times > s.logged);
        unsaid
            .map(|s| s.next.min(s.last.saturating_add(SLOW_SPELL)))
            .min()
    }

    /// The spells to sum up in the log at `now`: those that went on, now and then,
    /// and those that are over.
    pub fn due(&mut self, now: Tick) -> Vec<SlowSpell> {
        let mut due = Vec::new();
        self.0.retain_mut(|s| {
            let over = now.saturating_sub(s.last) >= SLOW_SPELL;
            if s.times > s.logged && (over || now >= s.next) {
                s.logged = s.times;
                s.next = now.saturating_add(SLOW_EVERY);
                due.push(*s);
            }
            !over
        });
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn known(dl: u64) -> Input {
        Input {
            age: ticks::secs(30),
            needed: Some(MB),
            download: dl,
            measured: ticks::secs(30),
            arrives: dl > 0,
            flowing: ticks::secs(30),
            stall_after: ticks::secs(3),
            stuck_after: ticks::secs(10),
            ..Input::default()
        }
    }

    fn run(prev: StreamHealth, dl: f64) -> StreamHealth {
        verdict(prev, &known((dl * MB as f64) as u64))
    }

    #[test]
    fn names_and_order() {
        use StreamHealth::*;
        assert_eq!(
            [Unknown, Ok, Marginal, TooSlow].map(StreamHealth::as_str),
            ["unknown", "ok", "marginal", "too_slow"]
        );
        assert_eq!(
            [Ok, TooSlow, Unknown, Marginal].into_iter().max(),
            Some(TooSlow)
        );
        assert_eq!([Ok, Unknown].into_iter().max(), Some(Ok));
        for h in [Unknown, Ok, Marginal, TooSlow] {
            assert_eq!(StreamHealth::from_u8(h.to_u8()), h);
        }
    }

    #[test]
    fn thresholds_from_a_fresh_verdict() {
        use StreamHealth::*;
        for prev in [Unknown, Ok] {
            assert_eq!(run(prev, 0.5), TooSlow);
            assert_eq!(run(prev, 0.99), TooSlow);
            assert_eq!(run(prev, 1.0), Marginal);
            assert_eq!(run(prev, 1.29), Marginal);
            assert_eq!(run(prev, 1.3), Ok);
            assert_eq!(run(prev, 5.0), Ok);
        }
    }

    #[test]
    fn hysteresis() {
        use StreamHealth::*;
        // TooSlow holds up to 1.15, then goes to Marginal, and to Ok above 1.45.
        assert_eq!(run(TooSlow, 1.05), TooSlow);
        assert_eq!(run(TooSlow, 1.15), TooSlow);
        assert_eq!(run(TooSlow, 1.2), Marginal);
        assert_eq!(run(TooSlow, 1.45), Marginal);
        assert_eq!(run(TooSlow, 1.5), Ok);
        // Marginal holds up to 1.45, and drops to TooSlow below 1.0.
        assert_eq!(run(Marginal, 1.4), Marginal);
        assert_eq!(run(Marginal, 1.0), Marginal);
        assert_eq!(run(Marginal, 0.99), TooSlow);
        assert_eq!(run(Marginal, 1.46), Ok);
        // A ρ hovering around 1.0 does not flap.
        let mut h = Ok;
        let mut changes = 0;
        for (k, dl) in [0.98, 1.02, 0.99, 1.1, 0.97, 1.12, 1.01]
            .into_iter()
            .enumerate()
        {
            let next = run(h, dl);
            changes += usize::from(next != h);
            h = next;
            assert_eq!(h, TooSlow, "step {k}");
        }
        assert_eq!(changes, 1);
    }

    #[test]
    fn one_bad_second_does_not_flip_ok() {
        use StreamHealth::*;
        let mut dl = Smoothed::default();
        let mut h = Unknown;
        let mut t = ticks::secs(1);
        // Nothing flows while peers connect, then 2 MB/s for a needed 1 MB/s.
        for _ in 0..3 {
            dl.update(0, t);
            t += ticks::secs(1);
        }
        for _ in 0..20 {
            dl.update(2 * MB, t);
            h = verdict(h, &known(dl.get()));
            assert_eq!(h, Ok, "the connecting seconds do not count");
            t += ticks::secs(1);
        }
        // One second with nothing arriving.
        dl.update(0, t);
        t += ticks::secs(1);
        h = verdict(h, &known(dl.get()));
        assert_eq!(h, Ok, "one zero second: {} B/s", dl.get());
        // The raw sample would have said TooSlow.
        assert_eq!(verdict(Ok, &known(0)), TooSlow);
        // A sustained drop does get through, within a few seconds.
        let mut secs = 1;
        while h != TooSlow {
            dl.update(0, t);
            t += ticks::secs(1);
            h = verdict(h, &known(dl.get()));
            secs += 1;
            assert!(secs <= 6, "still {h:?} after {secs} s at 0");
        }
    }

    #[test]
    fn warm_up_and_resident() {
        use StreamHealth::*;
        let mut i = known(0);
        i.age = ticks::secs(4);
        assert_eq!(verdict(Unknown, &i), Unknown, "warm-up");
        i.age = ticks::secs(5);
        assert_eq!(
            verdict(Unknown, &i),
            TooSlow,
            "a player still without a byte"
        );
        i.served = MB;
        i.age = ticks::secs(9);
        assert_eq!(
            verdict(Ok, &i),
            Unknown,
            "it has a buffer, the peers may come"
        );
        (i.download, i.arrives) = (1, true);
        assert_eq!(verdict(Ok, &i), TooSlow, "data arrives, and slowly");
        (i.download, i.measured, i.buffer_full) = (0, 0, true);
        assert_eq!(verdict(Unknown, &i), Ok, "and the buffer is good");
        i = Input {
            served: MB,
            ..known(0)
        };
        i.age = ticks::secs(10);
        assert_eq!(verdict(Ok, &i), TooSlow, "nothing came");
        i.age = ticks::secs(4);
        i.all_resident = true;
        assert_eq!(verdict(Unknown, &i), Ok, "fully resident is Ok at once");
        i.age = ticks::secs(60);
        assert_eq!(verdict(TooSlow, &i), Ok);
        // A filled readahead is not a slow download, even at rate 0.
        let mut i = known(0);
        i.buffer_full = true;
        assert_eq!(verdict(TooSlow, &i), Ok);
        i.waiting = Some(ticks::secs(1));
        assert_eq!(verdict(Ok, &i), TooSlow);
    }

    /// A second of a low buffer at `rate`, and the look after it.
    fn low_second(m: &mut LowBuffer, rate: u64) {
        m.look(true, 4 * MB, m.received + rate, m.at + ticks::secs(1));
    }

    /// A second in which the player took `rate`, and the look at a good buffer.
    fn good_second(m: &mut LowBuffer, rate: u64) {
        m.look(false, 0, m.received + rate, m.at + ticks::secs(1));
    }

    #[test]
    fn only_a_low_buffer_is_measured() {
        const S: Tick = ticks::secs(1);
        use StreamHealth::*;
        let judged = |m: &LowBuffer| {
            let i = Input {
                measured: m.measured(),
                ..known(m.speed())
            };
            verdict(Ok, &i)
        };
        let mut m = LowBuffer::default();
        // The buffer is full: the film's own speed is not looked at.
        for _ in 0..10 {
            good_second(&mut m, MB / 2);
        }
        assert_eq!((m.speed(), m.measured()), (0, 0));
        // It gets low. The second before that does not count.
        low_second(&mut m, MB / 2);
        assert_eq!((m.speed(), m.measured()), (0, 0));
        for ago in 1..5 {
            low_second(&mut m, MB * 9 / 10);
            assert_eq!(judged(&m), Ok, "it was full {ago} s ago");
        }
        low_second(&mut m, MB * 9 / 10);
        assert_eq!(judged(&m), TooSlow);
        // Good for a moment and again: what is measured stays, and nothing is added.
        for _ in 0..4 {
            good_second(&mut m, 0);
        }
        low_second(&mut m, 0);
        assert_eq!((m.speed(), m.measured()), (MB * 9 / 10, 5 * S));
        for _ in 0..6 {
            good_second(&mut m, 0);
        }
        assert_eq!((m.speed(), m.measured()), (0, 0));
        // Where it is low for less than a second at a time, that is none without data.
        for _ in 0..10 {
            good_second(&mut m, MB);
            good_second(&mut m, 0);
            low_second(&mut m, 0);
        }
        assert_eq!((m.speed(), m.measured()), (0, 0));
    }

    #[test]
    fn only_busy_peers_are_measured() {
        const S: Tick = ticks::secs(1);
        let mut m = LowBuffer::default();
        low_second(&mut m, 0);
        // All that was wanted was on its way, or had come.
        m.wire(true, false);
        m.wire(false, true);
        m.wire(true, false);
        low_second(&mut m, MB);
        assert_eq!((m.measured(), m.was_dry()), (0, true));
        // One of several had nothing to do, and all that was left came.
        m.wire(true, true);
        low_second(&mut m, 4 * MB);
        assert_eq!((m.measured(), m.was_dry()), (0, false));
        // That may be a peer without the wanted pieces: less came than was left.
        m.wire(true, true);
        low_second(&mut m, 3 * MB);
        assert_eq!(m.measured(), S);
        // The player moved on meanwhile, so that more was wanted, and none was idle.
        m.wire(true, false);
        low_second(&mut m, 5 * MB);
        assert_eq!(m.measured(), 2 * S);
        // Nobody sends.
        m.wire(false, false);
        low_second(&mut m, 0);
        assert_eq!((m.measured(), m.was_dry()), (3 * S, false));
    }

    #[test]
    fn a_film_that_takes_no_more_is_ok() {
        use StreamHealth::*;
        let mut i = known(0);
        i.measured = 0;
        assert_eq!(verdict(Unknown, &i), Unknown);
        i.dry = true;
        assert_eq!(verdict(Unknown, &i), Ok);
        i.flowing = ticks::secs(4);
        assert_eq!(verdict(Ok, &i), Unknown, "it stopped a moment ago");
    }

    #[test]
    fn a_stuck_stream_is_not_ok() {
        use StreamHealth::*;
        let mut i = known(12 * MB);
        i.waiting = Some(ticks::secs(9));
        assert_eq!(verdict(Ok, &i), Ok);
        i.waiting = Some(ticks::secs(10));
        assert_eq!(verdict(Ok, &i), Unknown, "the speed is not what is missing");
        i.download = MB / 2;
        assert_eq!(verdict(Ok, &i), TooSlow, "a slow download is still named");
        // All but one piece is there: what was measured before that is no reason.
        i.measured = 0;
        assert_eq!(verdict(Ok, &i), Unknown);
        i = known(12 * MB);
        assert_eq!(verdict(Unknown, &i), Ok, "data flows again");
    }

    #[test]
    fn unknown_needed() {
        use StreamHealth::*;
        let base = Input {
            age: ticks::secs(30),
            needed: None,
            download: 10 * MB,
            stall_after: ticks::secs(3),
            ..Input::default()
        };
        assert_eq!(verdict(Ok, &base), Unknown, "nothing served yet");
        let waiting = |w: u64, served: u64| Input {
            waiting: Some(ticks::secs(w)),
            served,
            ..base
        };
        assert_eq!(verdict(Unknown, &waiting(3, 1)), TooSlow);
        assert_eq!(verdict(Unknown, &waiting(2, 1)), Unknown);
        assert_eq!(verdict(Unknown, &waiting(10, 0)), Unknown, "never served");
        let flowing = |f: u64| Input {
            flowing: ticks::secs(f),
            served: 5 * MB,
            ..base
        };
        assert_eq!(verdict(Unknown, &flowing(10)), Ok);
        assert_eq!(verdict(TooSlow, &flowing(9)), Unknown);
        let mut i = known(0);
        i.needed = Some(0);
        assert_eq!(verdict(Ok, &i), Unknown, "a zero rate is no rate");
    }

    const FILM: (FileIdx, ReaderId) = (FileIdx(0), ReaderId(7));

    /// A film whose speed swings around what it needs all evening: its first line at
    /// once, then the number of times now and then.
    #[test]
    fn a_film_at_its_limit_makes_few_lines() {
        const S: Tick = ticks::secs(1);
        let start = ticks::secs(1000);
        let mut log = SlowLog::default();
        let mut lines = Vec::new();
        for t in 0..7200 {
            let now = start + t * S;
            lines.extend(log.due(now).iter().map(|s| (t, s.times, s.lowest)));
            // Slow for 5 s of every 20, each time in another stream.
            if t % 20 < 5 {
                let stream = (FILM.0, ReaderId(7 + t / 20));
                let first = log.slow((now - S, now), stream, 9 * MB - t, Some(10 * MB));
                assert_eq!(first.is_some(), t == 0, "after {t} s");
                lines.extend(first.iter().map(|s| (t, s.times, s.lowest)));
            }
        }
        // Not 360 of them.
        let summed = (300..7200)
            .step_by(600)
            .map(|t| (t, t as u32 / 20, 9 * MB - (t - 16)));
        let expected: Vec<_> = [(0, 1, 9 * MB)].into_iter().chain(summed).collect();
        assert_eq!(expected.len(), 13);
        assert_eq!(lines, expected);
        // The film is over: the rest comes when the spell is, once.
        let at = log.due_at().unwrap();
        assert_eq!(at, start + 7184 * S + SLOW_SPELL);
        assert!(log.due(at - 1).is_empty());
        let [last] = log.due(at)[..] else {
            panic!("{log:?}");
        };
        assert_eq!((last.times, last.stream), (360, FILM.1));
        assert_eq!((last.lasted(), last.needed), (7184 * S, Some(10 * MB)));
        assert_eq!((log.due_at(), log.0.len()), (None, 0));
    }

    #[test]
    fn a_later_slow_time_and_another_film_have_their_own_lines() {
        const S: Tick = ticks::secs(1);
        let mut log = SlowLog::default();
        // The numbers summed up at `t` seconds, and whether `film` gets a first line.
        let mut slow = |t: u64, film| {
            let summed: Vec<u32> = log.due(t * S).iter().map(|s| s.times).collect();
            let look = ((t - 1) * S, t * S);
            (summed, log.slow(look, film, MB, None).is_some())
        };
        assert_eq!(slow(10, FILM), (vec![], true));
        assert_eq!(slow(10, (FileIdx(1), ReaderId(8))), (vec![], true));
        // Slow all the while is once, however long and in however many streams.
        let second = (FILM.0, ReaderId(9));
        for t in 11..700 {
            assert_eq!(slow(t, FILM), (vec![], false));
            if t > 12 {
                assert_eq!(slow(t, second), (vec![], false));
            }
        }
        assert_eq!(slow(998, second), (vec![], false));
        assert_eq!(slow(998, FILM), (vec![2], false));
        // Fine for 5 minutes, then slow again.
        assert_eq!(slow(1297, FILM), (vec![], false));
        assert_eq!(slow(1597, FILM), (vec![3], true));
        // One time only leaves nothing to say, two do when the torrent stops.
        assert_eq!(log.due_at(), None);
        log.slow((1599 * S, 1600 * S), FILM, MB, None);
        let times: Vec<u32> = log.due(Tick::MAX).iter().map(|s| s.times).collect();
        assert_eq!(times, [2]);
        assert!(log.due(Tick::MAX).is_empty());
    }
}
