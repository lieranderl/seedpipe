//! Unit tests (docs/DESIGN.md §13.1), the scheduler/store property test (§13.2) and
//! the fill micro-benchmark.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod bench;
mod parole;
mod parole_adv;
mod prop;
mod unit;

use std::collections::VecDeque;
use std::sync::Arc;

use seedpipe_types::{
    Admit, BitSet, BlockKey, FileIdx, Full, Gen, Geometry, PeerSlot, PieceIdx, ReaderId, SLAB_LEN,
    SlabBudget, Tick, ticks,
};

use crate::{Command, Event, MediaHints, SchedConfig, Scheduler};

pub(crate) const KIB: u64 = 1024;
pub(crate) const MIB: u64 = 1024 * 1024;
/// Tests start late so forced rate histories look long and steady.
pub(crate) const T0: Tick = ticks::secs(10_000);

/// Counting budget: Normal fits under `cap`, Critical may go one piece over.
#[derive(Debug, Clone)]
pub(crate) struct Budget {
    pub cap: u32,
    pub extra: u32,
    pub used: u32,
    pub max_used: u32,
    /// Every successful reservation: (admit, used after).
    pub log: Vec<(Admit, u32)>,
}

impl Budget {
    pub fn new(cap_bytes: u64, piece_len: u64) -> Self {
        Self {
            cap: (cap_bytes / SLAB_LEN as u64) as u32,
            extra: piece_len.div_ceil(SLAB_LEN as u64) as u32,
            used: 0,
            max_used: 0,
            log: Vec::new(),
        }
    }
}

impl SlabBudget for Budget {
    fn try_reserve(&mut self, slabs: u32, admit: Admit) -> Result<(), Full> {
        let limit = match admit {
            Admit::Normal => self.cap,
            Admit::Critical => self.cap + self.extra,
        };
        if self.used + slabs > limit {
            return Err(Full);
        }
        self.used += slabs;
        self.max_used = self.max_used.max(self.used);
        self.log.push((admit, self.used));
        Ok(())
    }
    fn release(&mut self, slabs: u32) {
        assert!(slabs <= self.used, "release {slabs} > used {}", self.used);
        self.used -= slabs;
    }
    fn headroom(&self) -> u32 {
        self.cap.saturating_sub(self.used)
    }
}

/// Test harness around one scheduler.
pub(crate) struct H {
    pub s: Scheduler,
    pub b: Budget,
    pub now: Tick,
    /// Every command so far, with the time it was emitted.
    pub log: Vec<(Tick, Command)>,
    /// The generation each peer was last asked each block for.
    pub asked: std::collections::HashMap<(u32, BlockKey), Gen>,
}

impl H {
    pub fn new(piece_len: u32, total: u64, cap: u64, cfg: SchedConfig) -> Self {
        Self::files(piece_len, &[total], cap, cfg)
    }

    pub fn files(piece_len: u32, lens: &[u64], cap: u64, cfg: SchedConfig) -> Self {
        let g = Arc::new(Geometry::new(piece_len, lens).unwrap());
        let cfg = SchedConfig {
            cap_bytes: cap,
            ..cfg
        };
        let s = Scheduler::new(g, cfg);
        let b = Budget::new(s.cap_bytes(), piece_len as u64);
        Self {
            s,
            b,
            now: T0,
            log: Vec::new(),
            asked: Default::default(),
        }
    }

    pub fn simple(piece_len: u32, total: u64, cap: u64) -> Self {
        Self::new(piece_len, total, cap, SchedConfig::default())
    }

    pub fn ev(&mut self, e: Event) -> Vec<Command> {
        let mut out = Vec::new();
        self.s.on(e, self.now, &mut self.b, &mut out);
        for c in &out {
            if let Command::Request {
                peer,
                key,
                generation,
                ..
            } = c
            {
                self.asked.insert((peer.0, *key), *generation);
            }
        }
        self.log.extend(out.iter().cloned().map(|c| (self.now, c)));
        self.s
            .check_invariants(&self.b)
            .unwrap_or_else(|v| panic!("invariant after event: {v}"));
        assert_eq!(
            self.s.reserved_slabs(),
            self.b.used as u64,
            "scheduler and budget disagree"
        );
        out
    }

    pub fn at(&mut self, t: Tick) -> &mut Self {
        self.now = self.now.max(t);
        self
    }

    pub fn tick(&mut self) -> Vec<Command> {
        self.ev(Event::Tick)
    }

    /// Join a peer (choked); `has` = None means it has everything.
    pub fn join(&mut self, slot: u32, has: Option<&[u32]>, fast: bool) -> Vec<Command> {
        let n = self.s.geometry().num_pieces() as usize;
        let bits = match has {
            None => BitSet::full(n),
            Some(ps) => {
                let mut b = BitSet::new(n);
                for &p in ps {
                    b.set(p as usize, true);
                }
                b
            }
        };
        self.ev(Event::PeerJoined {
            peer: PeerSlot(slot),
            has: bits,
            fast,
            reqq: 250,
        })
    }

    pub fn unchoke(&mut self, slot: u32) -> Vec<Command> {
        self.ev(Event::Unchoked(PeerSlot(slot)))
    }

    /// Give a peer a long steady history: rate (bytes/s) and base latency.
    pub fn sample(&mut self, slot: u32, rate: f64, lat: Tick) {
        let now = self.now;
        let p = self.s.peers[slot as usize].as_mut().unwrap();
        p.rate.force(rate, now);
        p.base_lat = Some(lat);
        p.rtt = Some(lat);
        p.blocks_recv = 1000;
        p.slow_start = false;
        self.s.eta_refresh_at = 0;
    }

    pub fn open(&mut self, id: u64, pos: u64, rate: Option<u64>) -> Vec<Command> {
        self.open_file(id, 0, pos, rate)
    }

    pub fn open_file(&mut self, id: u64, file: u32, pos: u64, rate: Option<u64>) -> Vec<Command> {
        let hints = MediaHints {
            bytes_per_sec: rate,
            index: Default::default(),
        };
        self.ev(Event::ReaderOpen {
            id: ReaderId(id),
            file: FileIdx(file),
            pos,
            hints,
        })
    }

    pub fn moved(&mut self, id: u64, pos: u64) -> Vec<Command> {
        self.ev(Event::ReaderMoved {
            id: ReaderId(id),
            pos,
        })
    }

    pub fn generation(&self, piece: u32) -> Gen {
        self.s.piece_generation(PieceIdx(piece)).unwrap()
    }

    /// The generation peer `slot` was last asked block `key` for (the
    /// piece's current one if never).
    pub fn req_gen(&self, slot: u32, key: BlockKey) -> Gen {
        self.asked
            .get(&(slot, key))
            .copied()
            .unwrap_or_else(|| self.generation(key.piece.0))
    }

    pub fn deliver(&mut self, slot: u32, key: BlockKey) -> Vec<Command> {
        let generation = self.generation(key.piece.0);
        self.ev(Event::BlockDone {
            peer: PeerSlot(slot),
            key,
            generation,
            dup: false,
        })
    }

    /// The peer refuses a request (BEP 6 Reject).
    pub fn reject(&mut self, slot: u32, key: BlockKey) -> Vec<Command> {
        self.ev(Event::Rejected {
            peer: PeerSlot(slot),
            key,
            refused: true,
        })
    }

    /// Answer every Hash command in `cmds` (and those that follow) with `ok`.
    pub fn hash_all(&mut self, cmds: &[Command], ok: bool) -> Vec<Command> {
        let mut all = Vec::new();
        let mut todo: VecDeque<Command> = cmds.iter().cloned().collect();
        while let Some(c) = todo.pop_front() {
            if let Command::Hash {
                piece,
                generation,
                to,
                ..
            } = c
            {
                let size = self.s.geometry().piece_size(piece);
                let verdict = (to == size).then_some(ok);
                let out = self.ev(Event::HashProgress {
                    piece,
                    generation,
                    upto: to,
                    verdict,
                });
                todo.extend(out.iter().cloned());
                all.extend(out);
            }
        }
        all
    }
}

pub(crate) fn requests(cmds: &[Command]) -> Vec<(u32, BlockKey, bool)> {
    cmds.iter()
        .filter_map(|c| match c {
            Command::Request {
                peer,
                key,
                critical,
                ..
            } => Some((peer.0, *key, *critical)),
            _ => None,
        })
        .collect()
}

pub(crate) fn requests_to(cmds: &[Command], slot: u32) -> Vec<BlockKey> {
    requests(cmds)
        .into_iter()
        .filter(|r| r.0 == slot)
        .map(|r| r.1)
        .collect()
}

/// A simulated peer link: FIFO service at `rate` bytes/s after `lat`.
#[derive(Clone, Debug)]
pub(crate) struct Link {
    pub lat: Tick,
    pub rate: f64,
    /// Never answers (for timeouts and duplicates).
    pub dead: bool,
    pub busy_until: Tick,
    pub queue: VecDeque<(Tick, BlockKey, Gen)>,
}

impl Link {
    pub fn new(lat: Tick, rate: f64) -> Self {
        Self {
            lat,
            rate,
            dead: false,
            busy_until: 0,
            queue: VecDeque::new(),
        }
    }
}

/// Small discrete-event loop: links deliver requested blocks, hash jobs succeed at
/// once, readers stay where the test puts them.
pub(crate) struct Sim {
    pub h: H,
    pub links: Vec<Option<Link>>,
    pub pending: VecDeque<Event>,
    pub check_every: u64,
    pub steps: u64,
}

impl Sim {
    pub fn new(h: H) -> Self {
        Self {
            h,
            links: Vec::new(),
            pending: VecDeque::new(),
            check_every: 1,
            steps: 0,
        }
    }

    pub fn add_peer(&mut self, slot: u32, link: Link) {
        if self.links.len() <= slot as usize {
            self.links.resize(slot as usize + 1, None);
        }
        self.links[slot as usize] = Some(link);
        let c = self.h.join(slot, None, true);
        self.absorb(&c);
        let c = self.h.unchoke(slot);
        self.absorb(&c);
    }

    pub fn absorb(&mut self, cmds: &[Command]) {
        let now = self.h.now;
        for c in cmds {
            match c {
                Command::Request {
                    peer,
                    key,
                    generation,
                    ..
                } => {
                    if let Some(Some(l)) = self.links.get_mut(peer.0 as usize) {
                        if l.dead {
                            continue;
                        }
                        let len = self.h.s.geometry().block_size(*key) as f64;
                        let start = l.busy_until.max(now + l.lat);
                        let done = start + ticks::from_secs_f64(len / l.rate);
                        l.busy_until = done;
                        l.queue.push_back((done, *key, *generation));
                    }
                }
                Command::Cancel { peer, key } | Command::Retract { peer, key } => {
                    if let Some(Some(l)) = self.links.get_mut(peer.0 as usize) {
                        l.queue.retain(|q| q.1 != *key);
                    }
                }
                Command::Hash {
                    piece,
                    generation,
                    to,
                    ..
                } => {
                    let size = self.h.s.geometry().piece_size(*piece);
                    let verdict = (*to == size).then_some(true);
                    self.pending.push_back(Event::HashProgress {
                        piece: *piece,
                        generation: *generation,
                        upto: *to,
                        verdict,
                    });
                }
                Command::Disconnect { peer, .. } => {
                    if let Some(l) = self.links.get_mut(peer.0 as usize) {
                        *l = None;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn feed(&mut self, e: Event) -> Vec<Command> {
        let mut out = Vec::new();
        self.h.s.on(e, self.h.now, &mut self.h.b, &mut out);
        self.steps += 1;
        if self.check_every > 0 && self.steps.is_multiple_of(self.check_every) {
            self.h
                .s
                .check_invariants(&self.h.b)
                .unwrap_or_else(|v| panic!("invariant: {v}"));
        }
        self.absorb(&out);
        out
    }

    /// Advance to the next hash result, arrival or timer before `until`.
    pub fn step(&mut self, until: Tick) -> Option<Vec<Command>> {
        if let Some(e) = self.pending.pop_front() {
            return Some(self.feed(e));
        }
        let mut next: Option<(Tick, usize)> = None;
        for (i, l) in self.links.iter().enumerate() {
            if let Some(l) = l
                && let Some(&(t, _, _)) = l.queue.front()
                && next.is_none_or(|(b, _)| t < b)
            {
                next = Some((t, i));
            }
        }
        let wake = self.h.s.next_wakeup();
        match (next, wake) {
            (Some((t, i)), w) if w.is_none_or(|w| t <= w) => {
                if t > until {
                    return None;
                }
                self.h.now = self.h.now.max(t);
                let (_, key, generation) =
                    self.links[i].as_mut().and_then(|l| l.queue.pop_front())?;
                Some(self.feed(Event::BlockDone {
                    peer: PeerSlot(i as u32),
                    key,
                    generation,
                    dup: false,
                }))
            }
            (_, Some(w)) => {
                if w > until {
                    return None;
                }
                self.h.now = self.h.now.max(w);
                Some(self.feed(Event::Tick))
            }
            _ => None,
        }
    }

    pub fn run_until(&mut self, until: Tick) -> Vec<Command> {
        let mut all = Vec::new();
        while let Some(c) = self.step(until) {
            all.extend(c);
        }
        self.h.now = self.h.now.max(until);
        all
    }
}
