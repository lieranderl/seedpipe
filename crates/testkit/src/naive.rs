//! A deliberately simple scheduler used to test the simulator without the real one.
//!
//! In order: wanted pieces are `window_pieces` from each reader's position; blocks go
//! round-robin to unchoked holders up to `depth` per peer; a full piece is hashed in
//! one pool job and published; under memory pressure the oldest verified piece outside
//! every window is evicted. No timers, no duplication, no cancels.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use seedpipe_sched::{Command, Event, SchedStats, Violation};
use seedpipe_types::{
    Admit, BitSet, BlockKey, Gen, Geometry, PeerSlot, PieceIdx, ReaderId, SlabBudget, Tick,
};
use smallvec::SmallVec;

use crate::driver::Driver;

#[derive(Clone, Debug)]
pub struct NaiveConfig {
    pub depth: u32,
    pub window_pieces: u32,
}

impl Default for NaiveConfig {
    fn default() -> Self {
        Self {
            depth: 32,
            window_pieces: 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Hashing,
    Verified,
}

struct Piece {
    generation: Gen,
    state: State,
    filled: BitSet,
    requested: Vec<Option<PeerSlot>>,
    slabs: BitSet,
}

struct Peer {
    has: BitSet,
    unchoked: bool,
    inflight: u32,
}

pub struct NaiveScheduler {
    geom: Arc<Geometry>,
    cfg: NaiveConfig,
    peers: BTreeMap<PeerSlot, Peer>,
    readers: BTreeMap<ReaderId, u64>,
    pieces: Vec<Piece>,
    verified: VecDeque<PieceIdx>,
    rr: usize,
    stats: SchedStats,
}

impl NaiveScheduler {
    pub fn new(geom: Arc<Geometry>, cfg: NaiveConfig) -> Self {
        let pieces = (0..geom.num_pieces())
            .map(|p| {
                let p = PieceIdx(p);
                Piece {
                    generation: Gen(0),
                    state: State::Idle,
                    filled: BitSet::new(geom.blocks_in(p) as usize),
                    requested: vec![None; geom.blocks_in(p) as usize],
                    slabs: BitSet::new(geom.slabs_in(p) as usize),
                }
            })
            .collect();
        Self {
            geom,
            cfg,
            peers: BTreeMap::new(),
            readers: BTreeMap::new(),
            pieces,
            verified: VecDeque::new(),
            rr: 0,
            stats: SchedStats::default(),
        }
    }

    fn wanted(&self) -> (Vec<u32>, BTreeSet<u32>, BTreeSet<u32>) {
        let mut order = Vec::new();
        let mut set = BTreeSet::new();
        let mut first = BTreeSet::new();
        for &pos in self.readers.values() {
            let Some(p) = self.geom.piece_at(pos) else {
                continue;
            };
            first.insert(p.0);
            let end = (p.0 + self.cfg.window_pieces).min(self.geom.num_pieces());
            for i in p.0..end {
                if set.insert(i) {
                    order.push(i);
                }
            }
        }
        (order, set, first)
    }

    fn clear(&mut self, i: usize, budget: &mut dyn SlabBudget) {
        let p = &mut self.pieces[i];
        budget.release(p.slabs.count_ones() as u32);
        p.slabs.clear();
        p.filled.clear();
        p.requested.iter_mut().for_each(|r| *r = None);
        p.state = State::Idle;
        p.generation = p.generation.next();
        self.verified.retain(|&v| v.usize() != i);
    }

    fn reserve(
        &mut self,
        critical: bool,
        keep: &BTreeSet<u32>,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) -> bool {
        loop {
            if budget.try_reserve(1, Admit::Normal).is_ok() {
                return true;
            }
            let victim = self.verified.iter().copied().find(|v| !keep.contains(&v.0));
            let Some(v) = victim else { break };
            self.clear(v.usize(), budget);
            self.stats.evictions += 1;
            out.push(Command::Evict(v));
        }
        critical && budget.try_reserve(1, Admit::Critical).is_ok()
    }

    fn fill(&mut self, budget: &mut dyn SlabBudget, out: &mut Vec<Command>) {
        let (order, keep, first) = self.wanted();
        let slots: Vec<PeerSlot> = self.peers.keys().copied().collect();
        if slots.is_empty() {
            return;
        }
        for p in order {
            let pi = PieceIdx(p);
            if self.pieces[p as usize].state != State::Idle {
                continue;
            }
            for b in 0..self.geom.blocks_in(pi) {
                let piece = &self.pieces[p as usize];
                if piece.filled.get(b as usize) || piece.requested[b as usize].is_some() {
                    continue;
                }
                let mut chosen = None;
                for k in 0..slots.len() {
                    let s = slots[(self.rr + k) % slots.len()];
                    if let Some(peer) = self.peers.get(&s)
                        && peer.unchoked
                        && peer.inflight < self.cfg.depth
                        && peer.has.get(p as usize)
                    {
                        chosen = Some(s);
                        self.rr = (self.rr + k + 1) % slots.len();
                        break;
                    }
                }
                let Some(slot) = chosen else { break };
                let slab = Geometry::slab_of(b) as usize;
                let critical = first.contains(&p);
                if !self.pieces[p as usize].slabs.get(slab) {
                    if !self.reserve(critical, &keep, budget, out) {
                        return;
                    }
                    self.pieces[p as usize].slabs.set(slab, true);
                }
                let piece = &mut self.pieces[p as usize];
                piece.requested[b as usize] = Some(slot);
                if let Some(peer) = self.peers.get_mut(&slot) {
                    peer.inflight += 1;
                }
                self.stats.requests += 1;
                out.push(Command::Request {
                    peer: slot,
                    key: BlockKey {
                        piece: pi,
                        block: b,
                    },
                    generation: piece.generation,
                    critical,
                });
            }
        }
    }

    fn on_event(&mut self, ev: Event, budget: &mut dyn SlabBudget, out: &mut Vec<Command>) {
        let n = self.geom.num_pieces() as usize;
        match ev {
            Event::PeerJoined { peer, has, .. } => {
                let has = if has.len() == n { has } else { BitSet::new(n) };
                self.peers.insert(
                    peer,
                    Peer {
                        has,
                        unchoked: false,
                        inflight: 0,
                    },
                );
                out.push(Command::Interest { peer, on: true });
            }
            Event::HaveAll { peer } => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.has = BitSet::full(n);
                }
            }
            Event::Have { peer, piece } => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.has.set(piece.usize(), true);
                }
            }
            Event::Choked(peer) => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.unchoked = false;
                }
            }
            Event::Unchoked(peer) => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.unchoked = true;
                }
            }
            Event::Rejected { peer, key, .. } => {
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.inflight = p.inflight.saturating_sub(1);
                }
                if let Some(pc) = self.pieces.get_mut(key.piece.usize())
                    && pc.requested.get(key.block as usize).copied().flatten() == Some(peer)
                {
                    pc.requested[key.block as usize] = None;
                }
            }
            Event::PeerLeft(peer) => {
                self.peers.remove(&peer);
                for pc in &mut self.pieces {
                    for r in &mut pc.requested {
                        if *r == Some(peer) {
                            *r = None;
                        }
                    }
                }
            }
            Event::BlockDone {
                peer,
                key,
                generation,
                dup,
            } => {
                self.stats.blocks_received += 1;
                if let Some(p) = self.peers.get_mut(&peer) {
                    p.inflight = p.inflight.saturating_sub(1);
                }
                let size = self.geom.piece_size(key.piece);
                let Some(pc) = self.pieces.get_mut(key.piece.usize()) else {
                    return;
                };
                if pc.generation != generation {
                    return;
                }
                if pc.requested.get(key.block as usize).copied().flatten() == Some(peer) {
                    pc.requested[key.block as usize] = None;
                }
                if !dup {
                    pc.filled.set(key.block as usize, true);
                }
                if pc.state == State::Idle && pc.filled.all() {
                    pc.state = State::Hashing;
                    out.push(Command::Hash {
                        piece: key.piece,
                        generation,
                        from: 0,
                        to: size,
                        inline_finish: false,
                    });
                }
            }
            Event::HashProgress {
                piece,
                generation,
                verdict,
                ..
            } => {
                let Some(pc) = self.pieces.get_mut(piece.usize()) else {
                    return;
                };
                if pc.generation != generation || pc.state != State::Hashing {
                    return;
                }
                match verdict {
                    Some(true) => {
                        pc.state = State::Verified;
                        self.verified.push_back(piece);
                        self.stats.pieces_verified += 1;
                        out.push(Command::Publish { piece, generation });
                        out.push(Command::MarkEvictable { piece, on: true });
                    }
                    Some(false) => {
                        self.stats.pieces_failed += 1;
                        self.clear(piece.usize(), budget);
                        let new_generation = self.pieces[piece.usize()].generation;
                        out.push(Command::Reset {
                            piece,
                            new_generation,
                            strike: SmallVec::new(),
                        });
                    }
                    None => {}
                }
            }
            Event::ReaderOpen { id, pos, .. } | Event::ReaderMoved { id, pos } => {
                self.readers.insert(id, pos);
            }
            Event::ReaderClosed(id) => {
                self.readers.remove(&id);
            }
            Event::Evicted(piece)
                if piece.usize() < n && self.pieces[piece.usize()].state == State::Verified =>
            {
                self.clear(piece.usize(), budget);
            }
            _ => {}
        }
    }
}

impl Driver for NaiveScheduler {
    fn on(&mut self, ev: Event, _now: Tick, budget: &mut dyn SlabBudget, out: &mut Vec<Command>) {
        self.on_event(ev, budget, out);
        self.fill(budget, out);
    }
    fn next_wakeup(&self) -> Option<Tick> {
        None
    }
    fn check_invariants(&self, budget: &dyn SlabBudget) -> Result<(), Violation> {
        let _ = budget;
        Ok(())
    }
    fn stats(&self) -> SchedStats {
        self.stats.clone()
    }
}
