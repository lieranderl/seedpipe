//! Eviction choice (§6), run synchronously when a reservation does not fit.
//!
//! Victim order:
//! 1. verified pieces never read and outside every protected range, oldest first;
//! 2. LRU among verified pieces outside protection;
//! 3. abandoned partials (no reader wanted them for `abandon_after`): cancel their
//!    requests and reset them (gen + 1).
//!
//! Hashing pieces and protected pieces are never victims (I3).

use seedpipe_types::{PieceIdx, SlabBudget, Tick};
use smallvec::SmallVec;

use crate::api::Command;
use crate::peer::ReqState;
use crate::piece::{NO_AUX, PState};
use crate::{NEVER, Scheduler, violation};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Victim {
    Verified(u32),
    Abandon(u32),
}

impl Scheduler {
    /// Pick a victim without changing anything (also used by the I4 check).
    pub(crate) fn choose_victim(&self, exclude: usize, now: Tick) -> Option<Victim> {
        let mut never_read: Option<(Tick, u32)> = None;
        let mut lru: Option<(Tick, u32)> = None;
        for &p in &self.resident {
            if p as usize == exclude || self.protected(p) {
                continue;
            }
            let pc = &self.pieces[p as usize];
            if pc.st != PState::Verified {
                continue;
            }
            if !pc.ever_read {
                if never_read.is_none_or(|(t, _)| pc.verified_at < t) {
                    never_read = Some((pc.verified_at, p));
                }
            } else if lru.is_none_or(|(t, _)| pc.last_access < t) {
                lru = Some((pc.last_access, p));
            }
        }
        if let Some((_, p)) = never_read.or(lru) {
            return Some(Victim::Verified(p));
        }
        let mut abandoned: Option<(Tick, u32)> = None;
        for &p in &self.partials {
            if p as usize != exclude
                && let Some(at) = self.abandon_at(p)
                && at <= now
                && abandoned.is_none_or(|(t, _)| at < t)
            {
                abandoned = Some((at, p));
            }
        }
        abandoned.map(|(_, p)| Victim::Abandon(p))
    }

    fn abandon_at(&self, p: u32) -> Option<Tick> {
        let pc = &self.pieces[p as usize];
        (pc.st == PState::Partial && pc.slabs != 0 && !self.wanted(p) && !self.protected(p))
            .then(|| pc.last_wanted.saturating_add(self.cfg.abandon_after))
    }

    /// Free one victim's memory. Returns false when there is nothing to evict.
    pub(crate) fn evict_one(
        &mut self,
        exclude: usize,
        now: Tick,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) -> bool {
        match self.choose_victim(exclude, now) {
            Some(Victim::Verified(p)) => {
                self.evict_verified(p as usize, now, budget, out);
                true
            }
            Some(Victim::Abandon(p)) => {
                let p = p as usize;
                self.drop_piece(p, now, budget, out);
                self.stats.resets += 1;
                out.push(Command::Reset {
                    piece: PieceIdx(p as u32),
                    new_generation: self.pieces[p].generation,
                    strike: SmallVec::new(),
                });
                true
            }
            None => {
                let retry = self
                    .partials
                    .iter()
                    .copied()
                    .filter(|&p| p as usize != exclude)
                    .filter_map(|p| self.abandon_at(p))
                    .filter(|&at| at > now)
                    .min()
                    .unwrap_or(NEVER);
                self.eviction_retry_at = self.eviction_retry_at.min(retry);
                false
            }
        }
    }

    fn evict_verified(
        &mut self,
        p: usize,
        now: Tick,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        if self.pieces[p].st == PState::Hashing || self.protected(p as u32) {
            violation!(self, "I3: evicting protected or hashing piece {p}");
        }
        self.drop_piece(p, now, budget, out);
        self.stats.evictions += 1;
        out.push(Command::Evict(PieceIdx(p as u32)));
    }

    /// The store evicted a piece on its own (cross-torrent pressure).
    pub(crate) fn on_evicted(&mut self, piece: PieceIdx, budget: &mut dyn SlabBudget) {
        let p = piece.usize();
        if p >= self.lay.num_pieces || self.pieces[p].st != PState::Verified {
            return;
        }
        self.stats.evictions += 1;
        let mut sink = Vec::new();
        let now = self.now;
        self.drop_piece(p, now, budget, &mut sink);
        // Verified pieces have no live requests, so nothing to tell the engine.
        debug_assert!(sink.is_empty());
    }

    /// Return a piece to Absent{gen + 1}: cancel its requests, release its slabs.
    pub(crate) fn drop_piece(
        &mut self,
        p: usize,
        now: Tick,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        let generation = self.pieces[p].generation;
        if self.pieces[p].aux != NO_AUX {
            for s in 0..self.peers.len() {
                let mut i = match &self.peers[s] {
                    Some(pr) => pr.reqs.len(),
                    None => continue,
                };
                while i > 0 {
                    i -= 1;
                    let hit = self.peers[s]
                        .as_ref()
                        .and_then(|pr| pr.reqs.get(i))
                        .is_some_and(|e| {
                            e.key.piece.usize() == p
                                && e.generation == generation
                                && e.state != ReqState::Cancelled
                        });
                    if hit {
                        self.drop_request(s, i, now, out);
                    }
                }
            }
        }
        let pc = &mut self.pieces[p];
        let slabs = pc.slabs as u32;
        if slabs > 0 {
            budget.release(slabs);
            self.reserved = self.reserved.saturating_sub(slabs as u64);
        }
        let nslabs = self.geom.slabs_in(PieceIdx(p as u32));
        for sl in self.lay.slabs_of(p, nslabs) {
            self.slab_res.set(sl, false);
        }
        for g in self.lay.blocks_of(p, pc.nblocks) {
            self.have.set(g, false);
            self.req.set(g, false);
        }
        let a = std::mem::replace(&mut pc.aux, crate::piece::NO_AUX);
        pc.nrecv = 0;
        pc.nreq = 0;
        pc.prefix = 0;
        pc.hash_upto = 0;
        pc.hash_inflight = false;
        pc.slabs = 0;
        pc.evictable = false;
        pc.ever_read = false;
        pc.st = PState::Absent;
        self.aux.release(a);
        self.bump_gen(p);
        self.pver.set(p, false);
        self.popen.set(p, true);
        if let Some(i) = self.partials.iter().position(|&x| x as usize == p) {
            self.partials.swap_remove(i);
        }
        if let Some(i) = self.resident.iter().position(|&x| x as usize == p) {
            self.resident.swap_remove(i);
        }
        self.rewind(p as u32);
        self.dirty_all = true;
        if self.critical_reservation.is_some()
            && (self.critical_reservation == Some(p) || budget.headroom() > 0)
        {
            self.critical_reservation = None;
        }
        self.normal_full = false;
        self.lingering_may_free = false;
        self.crit_full = false;
        self.drops += 1;
        #[cfg(any(test, feature = "sim"))]
        {
            self.cap_grace = self.cap_grace.min(self.reserved);
        }
    }

    /// MarkEvictable for every resident piece whose protection changed.
    pub(crate) fn sync_evictable(&mut self, out: &mut Vec<Command>) {
        for i in 0..self.resident.len() {
            let p = self.resident[i] as usize;
            self.sync_evictable_piece(p, out);
        }
    }

    pub(crate) fn sync_evictable_piece(&mut self, p: usize, out: &mut Vec<Command>) {
        if self.pieces[p].st != PState::Verified {
            return;
        }
        let on = !self.protected(p as u32);
        if self.pieces[p].evictable != on {
            self.pieces[p].evictable = on;
            out.push(Command::MarkEvictable {
                piece: PieceIdx(p as u32),
                on,
            });
            // A new victim can unblock peers whose last fill ran out of memory.
            self.dirty_all |= on;
        }
    }
}
