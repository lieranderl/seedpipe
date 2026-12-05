//! The scheduler's contract with the engine: events in, commands out.
//!
//! The engine (a torrent actor) turns network and HTTP activity into [`Event`]s,
//! calls [`crate::Scheduler::on`] and executes the [`Command`]s it gets back. The
//! scheduler never does I/O and never reads a clock: time arrives as `now`.

use std::net::SocketAddr;

use seedpipe_types::{
    BitSet, BlockKey, ByteRange, FileIdx, Gen, PeerSlot, PieceIdx, ReaderId, Tick, ticks,
};
use smallvec::SmallVec;

/// Hints from the container prober (MP4 moov, MKV cues, ...) for one file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaHints {
    /// Average bitrate in bytes per second, if the container says.
    pub bytes_per_sec: Option<u64>,
    /// Byte ranges (torrent coordinates) a player will read early: indexes, headers.
    pub index: SmallVec<[ByteRange; 4]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A peer finished the handshake. `has` is its bitfield (all false if it sent none),
    /// `fast` = BEP 6 support, `reqq` = the request queue size it advertised (or 250).
    /// `origin` is who the peer is across connections, for the parole takeover
    /// bound: its listen address if we dialled it; for a peer that connected to
    /// us, its IP and the listen port it announced (BEP 10 `p`), else its IP
    /// with port 0. Unlike the ban key, an announced port counts, so that NAT
    /// neighbours do not share their lost takeovers (engine `parole_key`).
    PeerJoined {
        peer: PeerSlot,
        has: BitSet,
        fast: bool,
        reqq: u16,
        origin: SocketAddr,
    },
    /// The peer advertised its request queue size (BEP 10 `reqq`) after it
    /// joined: its pipeline never holds more requests than that.
    PeerReqq {
        peer: PeerSlot,
        reqq: u16,
    },
    Have {
        peer: PeerSlot,
        piece: PieceIdx,
    },
    /// The peer has every piece (BEP 6 HaveAll, or a complete bitfield).
    HaveAll {
        peer: PeerSlot,
    },
    Choked(PeerSlot),
    Unchoked(PeerSlot),
    /// The peer rejected a request (BEP 6) or dropped it on choke.
    Rejected {
        peer: PeerSlot,
        key: BlockKey,
        /// The peer refused it (a BEP 6 Reject message). False when the request
        /// was dropped here: unsent at a choke, or its block could not be stored.
        refused: bool,
    },
    PeerLeft(PeerSlot),
    /// A block arrived and was committed into the piece's memory of generation `generation`.
    /// `dup` is true if another copy got there first (the claim was denied).
    BlockDone {
        peer: PeerSlot,
        key: BlockKey,
        generation: Gen,
        dup: bool,
    },
    /// The hash pool hashed `piece` up to byte `upto`; `verdict` is set when complete.
    HashProgress {
        piece: PieceIdx,
        generation: Gen,
        upto: u32,
        verdict: Option<bool>,
    },
    /// An HTTP stream started reading `file` at absolute torrent offset `pos`.
    ReaderOpen {
        id: ReaderId,
        file: FileIdx,
        pos: u64,
        hints: MediaHints,
    },
    /// Like `ReaderOpen`, for a reader nobody consumes from: a prebuffer that warms
    /// a file before its player connects. Its moves are seeks, never playback-rate
    /// samples, and a player that takes over its plan (continuation) inherits its
    /// window but no consumption state.
    PrebufferOpen {
        id: ReaderId,
        file: FileIdx,
        pos: u64,
        hints: MediaHints,
    },
    /// The reader's position moved (sent on piece boundaries or discontinuities).
    ReaderMoved {
        id: ReaderId,
        pos: u64,
    },
    /// The reader is blocked waiting for `piece`.
    ReaderWaiting {
        id: ReaderId,
        piece: PieceIdx,
    },
    /// The container prober learned `hints` for `file` after its readers opened.
    /// Every reader of the file takes them; one whose playback rate is not sampled
    /// yet seeds it from `hints.bytes_per_sec`.
    ReaderHints {
        file: FileIdx,
        hints: MediaHints,
    },
    /// The player stopped pulling bytes (socket backpressure for a long time).
    ReaderPaused(ReaderId),
    ReaderClosed(ReaderId),
    /// The store evicted a piece on its own (cross-torrent pressure).
    Evicted(PieceIdx),
    /// Timer: the engine calls this at or after [`crate::Scheduler::next_wakeup`].
    Tick,
    /// The peer task wrote the Request for `key`, and with it every earlier Request to
    /// this peer (the request lane of the outbox is FIFO). Optional: without it the
    /// scheduler still learns from arrivals, since a block or a reject for one request
    /// proves that all earlier requests to that peer went out. Requests it believes are
    /// unsent are dropped with `Retract`, the others with `Cancel`.
    Sent {
        peer: PeerSlot,
        key: BlockKey,
    },
    /// The memory cap changed (bytes). Window sizes follow (budget rule R2).
    CapChanged {
        bytes: u64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Send a request. `critical` requests may use the emergency memory headroom.
    Request {
        peer: PeerSlot,
        key: BlockKey,
        generation: Gen,
        critical: bool,
    },
    /// Remove a request from the peer's unsent outbox (free: nothing went on the wire).
    Retract {
        peer: PeerSlot,
        key: BlockKey,
    },
    /// Send a BitTorrent Cancel for a request already on the wire.
    Cancel {
        peer: PeerSlot,
        key: BlockKey,
    },
    Interest {
        peer: PeerSlot,
        on: bool,
    },
    /// Hash bytes `from..to` of the piece (incrementally). `inline_finish`: the actor
    /// should finish this small tail itself instead of using the pool.
    Hash {
        piece: PieceIdx,
        generation: Gen,
        from: u32,
        to: u32,
        inline_finish: bool,
    },
    /// The piece verified: make it readable, wake waiters, announce HAVE.
    Publish {
        piece: PieceIdx,
        generation: Gen,
    },
    /// Drop the piece's memory and start over with `new_generation` (hash failure or abandon).
    /// `strike` lists peers that contributed blocks to a failed piece.
    Reset {
        piece: PieceIdx,
        new_generation: Gen,
        strike: SmallVec<[PeerSlot; 4]>,
    },
    /// Tell the store whether this verified piece may be evicted under pressure.
    MarkEvictable {
        piece: PieceIdx,
        on: bool,
    },
    /// Free this verified piece now.
    Evict(PieceIdx),
    /// Stall watchdog moved a reader up the ladder (for logs/metrics).
    Escalate {
        reader: ReaderId,
        level: u8,
    },
    /// Give up on a reader: the HTTP body ends with an error.
    Fail {
        reader: ReaderId,
        err: StreamError,
    },
    Disconnect {
        peer: PeerSlot,
        why: DropReason,
    },
    /// Ask discovery for more peers now.
    Discover(Poke),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    /// Unchoked for too long without sending data.
    Idle,
    /// Contributed to too many failed pieces.
    BadData,
    /// Made room: swapped for a fresh connection, or trimmed when the peer
    /// target shrank (a paused player keeps only its best peers warm, a starving
    /// reader's extra peers go when the burst ends).
    Replaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamError {
    /// Waited longer than `stall_timeout` with no progress.
    StallTimeout { holders: u32, peers: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poke {
    /// A reader has been waiting > 3 s.
    Stall,
    /// Too few peers for the current demand.
    LowPeers,
}

/// An invariant the scheduler broke (only produced by `check_invariants`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation(pub String);

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Tunables. Defaults follow docs/DESIGN.md §8; the simulator and benchmarks tune them.
#[derive(Clone, Debug)]
pub struct SchedConfig {
    /// Bytes after the read position that are critical (rounded out to whole pieces).
    pub critical_bytes: u64,
    /// Deadline horizon for the Urgent class.
    pub urgent_horizon: Tick,
    /// Minimum playback rate assumed when computing deadlines (bytes/s).
    pub min_rate: u64,
    /// Playback rate before any sample (bytes/s): 8 Mbit/s.
    pub default_rate: u64,
    /// Readahead time target T by download/playback ratio ρ: (ρ threshold, seconds).
    pub window_t: [(f64, u64); 3],
    /// Smallest window in bytes (also at least 2 pieces).
    pub min_window: u64,
    /// Bytes kept behind each reader.
    pub keep_behind: u64,
    /// Max share of the cap for all pinned head/index ranges.
    pub pinned_share: f64,
    /// Requests kept on the wire per peer: bounds of the BDP formula, in blocks.
    pub depth_min_blocks: u32,
    pub depth_max_blocks: u32,
    /// Initial depth for a new peer (slow start doubles it per RTT).
    pub depth_start_blocks: u32,
    /// Critical push may exceed a peer's depth by this many blocks.
    pub critical_overshoot_blocks: u32,
    /// Unsampled peers get at most this many critical blocks.
    pub unknown_peer_critical: u32,
    /// Duplicate a critical/urgent block if late by max(this fraction of eta, floor).
    pub dup_late_fraction: f64,
    pub dup_late_floor: Tick,
    /// Extra copies per block (more for the first blocks after a seek).
    pub dup_max_copies: u8,
    pub dup_max_copies_after_seek: u8,
    /// Endgame: duplicate all missing blocks of a critical piece at once below this.
    pub endgame_missing_blocks: u16,
    /// Duplicate traffic budget: fraction of the trailing rate, plus a burst.
    pub dup_budget_fraction: f64,
    pub dup_burst_bytes: u64,
    /// Request timeout = clamp(k * RTT, min, max).
    pub req_timeout_rtt_mult: f64,
    pub req_timeout_min: Tick,
    pub req_timeout_max: Tick,
    /// Snubbed after this many timeouts with no data, or this long without a block.
    pub snub_timeouts: u32,
    pub snub_after: Tick,
    /// Disconnect a peer unchoked this long with no data.
    pub idle_disconnect: Tick,
    /// A peer connected this long that has choked us throughout, is snubbed or
    /// holds nothing we lack may be swapped for a fresh one (`DropReason::Replaced`).
    pub replace_after: Tick,
    /// Stall watchdog ladder (seconds waiting): widen dup, poke discovery, warn, fail.
    pub stall_ladder: [Tick; 4],
    /// Readers linger this long after close so a quick re-open (seek) inherits the plan.
    pub reader_linger: Tick,
    /// Partials no reader has wanted for this long may be abandoned to free memory.
    pub abandon_after: Tick,
    /// Hash tails at most this long inline; larger prefixes go to the pool.
    pub inline_hash_max: u32,
    /// Hash in chunks of at least this many contiguous bytes.
    pub hash_chunk_min: u32,
    /// Payload memory cap in bytes (the engine raises it to 4 pieces when smaller, R3).
    pub cap_bytes: u64,
    /// Share of the cap available to readahead windows (R2).
    pub readahead_share: f64,
    /// Pinned head of a file: min(this, 2 pieces). Pinned tail: max(this, 1 piece).
    pub head_pin_bytes: u64,
    pub tail_pin_bytes: u64,
    /// Time constants of the peer rate EWMA, the playback rate EWMA and the torrent
    /// download rate (the "trailing 10 s rate" of the duplicate bucket and of rho).
    pub peer_rate_tau: Tick,
    pub play_rate_tau: Tick,
    pub torrent_rate_tau: Tick,
    /// BDP formula: depth = rate * (base_lat + pad) * mult.
    pub depth_lat_pad: Tick,
    pub depth_bdp_mult: f64,
    /// Slow start: keep doubling while the rate grew at least this much over one RTT.
    pub slow_start_growth: f64,
    /// RTT assumed for a peer before its first sample (timeouts, slow-start epochs).
    pub initial_rtt: Tick,
    /// Latency assumed for unsampled peers when no peer has a sample yet.
    pub default_lat: Tick,
    /// How often peer eta snapshots (used by the slow-peer rule) are refreshed.
    pub eta_refresh: Tick,
}

impl Default for SchedConfig {
    fn default() -> Self {
        const MIB: u64 = 1024 * 1024;
        Self {
            critical_bytes: MIB,
            urgent_horizon: ticks::secs(3),
            min_rate: MIB,
            default_rate: 1_000_000,
            window_t: [(3.0, 20), (1.5, 40), (0.0, 90)],
            min_window: 4 * MIB,
            keep_behind: 2 * MIB,
            pinned_share: 0.15,
            depth_min_blocks: 4,
            depth_max_blocks: 250,
            depth_start_blocks: 8,
            critical_overshoot_blocks: 8,
            unknown_peer_critical: 4,
            dup_late_fraction: 0.5,
            dup_late_floor: ticks::ms(150),
            dup_max_copies: 2,
            dup_max_copies_after_seek: 3,
            endgame_missing_blocks: 8,
            dup_budget_fraction: 0.05,
            dup_burst_bytes: MIB,
            req_timeout_rtt_mult: 4.0,
            req_timeout_min: ticks::secs(2),
            req_timeout_max: ticks::secs(15),
            snub_timeouts: 3,
            snub_after: ticks::secs(15),
            idle_disconnect: ticks::secs(60),
            replace_after: ticks::secs(60),
            stall_ladder: [
                ticks::secs(1),
                ticks::secs(3),
                ticks::secs(10),
                ticks::secs(30),
            ],
            reader_linger: ticks::secs(3),
            abandon_after: ticks::secs(5),
            inline_hash_max: 256 * 1024,
            hash_chunk_min: 256 * 1024,
            cap_bytes: 64 * MIB,
            readahead_share: 0.8,
            head_pin_bytes: 4 * MIB,
            tail_pin_bytes: MIB,
            peer_rate_tau: ticks::secs(2),
            play_rate_tau: ticks::secs(10),
            torrent_rate_tau: ticks::secs(10),
            depth_lat_pad: ticks::ms(50),
            depth_bdp_mult: 1.5,
            slow_start_growth: 1.25,
            initial_rtt: ticks::secs(1),
            default_lat: ticks::ms(100),
            eta_refresh: ticks::ms(100),
        }
    }
}

/// Counters for metrics and tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SchedStats {
    pub requests: u64,
    pub duplicates: u64,
    pub dup_bytes: u64,
    pub cancels: u64,
    pub retracts: u64,
    pub timeouts: u64,
    pub blocks_received: u64,
    pub dup_blocks_received: u64,
    pub pieces_verified: u64,
    pub pieces_failed: u64,
    pub evictions: u64,
    pub bytes_received: u64,
    /// Requests that arrived after we cancelled them.
    pub cancelled_arrived: u64,
    /// Request timeouts that led to reassignment (the old request stays open).
    pub reassigned: u64,
    pub resets: u64,
    pub bans: u64,
    /// Parole generations dropped because their owner stopped (DESIGN §7).
    pub parole_given_up: u64,
}

/// Snapshot of one peer's scheduling state (for tests, the simulator and metrics).
#[derive(Clone, Debug, PartialEq)]
pub struct PeerInfo {
    /// Current pipeline depth in blocks.
    pub depth: u32,
    /// Live requests on the wire (not timed out, not cancelled).
    pub on_wire: u32,
    pub on_wire_bytes: u64,
    /// Rate EWMA in bytes per second.
    pub rate: f64,
    /// Minimum-filtered latency (send to arrival minus queueing).
    pub base_lat: Option<Tick>,
    /// Send-to-arrival latency EWMA.
    pub rtt: Option<Tick>,
    /// Whether the rate estimate has enough blocks behind it.
    pub sampled: bool,
    pub slow_start: bool,
    pub snubbed: bool,
    pub choked: bool,
    pub critical_on_wire: u32,
    pub timeouts_no_data: u32,
}

/// Snapshot of one reader's plan.
#[derive(Clone, Debug, PartialEq)]
pub struct ReaderInfo {
    pub pos: u64,
    /// Playback rate EWMA in bytes per second.
    pub rate_play: f64,
    /// Whether `rate_play` comes from a playback sample (not the prober's or the
    /// default seed).
    pub rate_sampled: bool,
    /// Play-rate readahead window in bytes (bounds the urgent span).
    pub window: u64,
    /// How far ahead pieces are fetched and protected, and how far a move stays a
    /// continuation (at least `window`).
    pub readahead_bytes: u64,
    /// Readahead time target T in seconds (from the rho table).
    pub window_secs: u64,
    /// Piece ranges of the Critical, Urgent and Readahead classes.
    pub critical: std::ops::Range<u32>,
    pub urgent: std::ops::Range<u32>,
    pub readahead: std::ops::Range<u32>,
    pub paused: bool,
    pub lingering: bool,
    /// Watchdog ladder level (0 = not stalled).
    pub ladder: u8,
}
