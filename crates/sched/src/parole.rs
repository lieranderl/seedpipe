//! Parole (DESIGN §7): a piece whose generations kept failing with blocks from
//! several peers is fetched from one peer per generation, so a failure names
//! the peer that sent the bad data.
//!
//! Attribution must not depend on anything a peer controls (which block it
//! sends last, when a late block lands, whether it refuses before or after
//! another peer's block), nor on who happened to start a generation. So the
//! scheduler names each owner of the generation, only owners are asked for
//! it, and blame follows fault:
//! - an owner that stops (a request timed out, a refusal, a choke, a snub, a
//!   departure) hands the rest of the generation to the next owner; it is at
//!   fault and goes to the back of the turn order (`Piece::passed`);
//! - a holder much faster than the owner may take the generation over; the
//!   owner it replaces is not at fault, the taker answers for the generation;
//! - when a generation with one sender fails, that sender is struck; when one
//!   with several owners fails, the owners at fault and the takers are blamed,
//!   never an owner that was taken over.
//!
//! A blamed peer goes to the back of the turn order and becomes a suspect for
//! the piece: it may own a later generation in its turn, but not take one
//! over. So the generation after a failure goes to a peer that was not blamed,
//! and nobody can take it from that peer by looking fast twice.

use seedpipe_types::{BLOCK_LEN, Gen, PeerSlot, Tick, ticks};
use smallvec::SmallVec;

use crate::Scheduler;
use crate::api::Command;
use crate::peer::{Peer, ReqState};
use crate::piece::PState;

/// An owner that stopped or is taken over: hand its generation on at the end
/// of the turn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GiveUp {
    pub piece: u32,
    pub generation: Gen,
    pub owner: PeerSlot,
    /// The peer that takes the generation over, for speed; `None` when the
    /// owner stopped on its own (it is then at fault).
    pub heir: Option<PeerSlot>,
}

/// One owner of a parole generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    pub peer: PeerSlot,
    /// It took the generation over from a slower owner.
    pub took_over: bool,
    /// It stopped before the end on its own.
    pub at_fault: bool,
}

impl Scheduler {
    /// The owner of parole piece `p`'s current generation, if it has one.
    pub(crate) fn parole_owner(&self, p: usize) -> Option<PeerSlot> {
        let pc = &self.pieces[p];
        if !pc.solo() {
            return None;
        }
        self.aux.get(pc.aux).and_then(|a| a.owner)
    }

    /// Parole: whether peer `s` must leave piece `p` to another peer.
    ///
    /// Once the generation has an owner, everyone else is blocked; a peer
    /// taking it over (`PieceAux::heir`) is next while it can fetch. Otherwise
    /// the generation waits for the holder with the earliest turn
    /// (`parole_turn`) that is neither choked nor snubbed, and among those for
    /// the one that would deliver the whole piece soonest: `s` gives way to one
    /// whose whole-piece eta (snapshot, as in the slow rule) is under 2/3 of
    /// its own, or to any sampled one if `s` is unsampled. A peer that is
    /// choked or snubbed gives way to any holder that is neither.
    pub(crate) fn solo_blocked(&self, s: usize, p: usize) -> bool {
        let pc = &self.pieces[p];
        if !pc.solo() {
            return false;
        }
        let able = |q: &Peer| !q.choked && !q.snubbed && q.holds(p);
        if let Some(a) = self.aux.get(pc.aux) {
            if let Some(o) = a.owner {
                return o.0 as usize != s;
            }
            if let Some(h) = a.heir
                && self
                    .peers
                    .get(h.0 as usize)
                    .and_then(Option::as_ref)
                    .is_some_and(|q| q.slot == h && able(q))
            {
                return h.0 as usize != s;
            }
        }
        let Some(me) = self.peers.get(s).and_then(Option::as_ref) else {
            return true;
        };
        let mut others = self
            .peers
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != s)
            .filter_map(|(_, q)| q.as_ref())
            .filter(|q| able(q));
        if !able(me) {
            return others.next().is_some();
        }
        let turn = self.parole_turn(me, p);
        let my_eta = self.slow_eta(me, p, true);
        others.any(|q| {
            let t = self.parole_turn(q, p);
            t < turn
                || (t == turn
                    && self
                        .slow_eta(q, p, true)
                        .is_some_and(|e| my_eta.is_none_or(|m| e * 1.5 < m)))
        })
    }

    /// Peer `q`'s place in piece `p`'s turn order, lowest first: a peer that
    /// has not had a turn, then the order of `Piece::passed`. A peer that
    /// connected after the first turn ended (`Piece::turns_since`) comes after
    /// every peer that was there, so reconnecting buys no fresh turn.
    fn parole_turn(&self, q: &Peer, p: usize) -> (bool, usize) {
        let pc = &self.pieces[p];
        let place = pc
            .passed
            .iter()
            .position(|x| *x == q.slot)
            .map_or(0, |i| i + 1);
        (self.parole_newcomer(q, p), place)
    }

    /// Peer `q` connected after piece `p`'s first parole turn ended.
    fn parole_newcomer(&self, q: &Peer, p: usize) -> bool {
        let since = self.pieces[p].turns_since;
        since != 0 && q.joined_at > since
    }

    /// A request of a parole generation that has no owner names its owner.
    pub(crate) fn parole_claim(&mut self, s: usize, p: usize) {
        let pc = &self.pieces[p];
        if !pc.solo() {
            return;
        }
        let peer = PeerSlot(s as u32);
        if let Some(a) = self.aux.get_mut(pc.aux)
            && a.owner.is_none()
        {
            let took_over = a.heir == Some(peer);
            a.heir = None;
            a.owner = Some(peer);
            match a.owners.iter_mut().find(|o| o.peer == peer) {
                Some(o) => o.took_over |= took_over,
                None => a.owners.push(Owner {
                    peer,
                    took_over,
                    at_fault: false,
                }),
            }
        }
    }

    /// Parole piece `p`'s generation failed its hash; `sole` is its only sender.
    /// A sole sender is blamed; with several owners, those that stopped on
    /// their own and those that took the generation over are (see the module
    /// doc). Each blamed peer goes to the back of the turn order, in owner
    /// order, and becomes a suspect.
    pub(crate) fn parole_failed(&mut self, p: usize, sole: Option<PeerSlot>) {
        if !self.pieces[p].solo() {
            return;
        }
        let mut blamed: SmallVec<[PeerSlot; 2]> = SmallVec::new();
        if let Some(s) = sole {
            blamed.push(s);
        } else if let Some(a) = self.aux.get(self.pieces[p].aux) {
            blamed.extend(
                a.owners
                    .iter()
                    .filter(|o| o.at_fault || o.took_over)
                    .map(|o| o.peer),
            );
            // Several senders but no hand-over: only a departed sender can do
            // that, and its slot names nobody now. Fall back to the first owner.
            if blamed.is_empty()
                && let Some(o) = a.owners.first()
            {
                blamed.push(o.peer);
            }
        }
        for b in blamed {
            self.pass_turn(p, b);
            let pc = &mut self.pieces[p];
            if !pc.suspects.contains(&b) {
                pc.suspects.push(b);
            }
        }
    }

    /// Owner `peer` of parole piece `p` stopped (`heir` None) or is taken over
    /// by `heir`: queue the hand-over for the end of the turn (`run_give_ups`).
    pub(crate) fn give_up(&mut self, p: usize, peer: PeerSlot, heir: Option<PeerSlot>) {
        if self.parole_owner(p) != Some(peer) {
            return;
        }
        let generation = self.pieces[p].generation;
        self.give_ups.push(GiveUp {
            piece: p as u32,
            generation,
            owner: peer,
            heir,
        });
    }

    /// Peer `s` stopped serving us (choke, snub, departure): every parole
    /// generation it owns is given up.
    pub(crate) fn give_up_all(&mut self, s: usize) {
        let peer = PeerSlot(s as u32);
        for i in 0..self.partials.len() {
            let p = self.partials[i] as usize;
            self.give_up(p, peer, None);
        }
    }

    /// Move `peer` to the back of piece `p`'s turn order.
    pub(crate) fn pass_turn(&mut self, p: usize, peer: PeerSlot) {
        let now = self.now;
        let pc = &mut self.pieces[p];
        if pc.passed.is_empty() && pc.turns_since == 0 {
            pc.turns_since = now.max(1);
        }
        pc.passed.retain(|x| *x != peer);
        pc.passed.push(peer);
    }

    /// Hand on the generations whose owners stopped this turn, and, when the
    /// eta snapshots were refreshed, those a much faster holder takes over
    /// (`parole_taker`). The old owner's live requests of the generation are
    /// cancelled so the next owner can take those blocks; a block it still
    /// sends is kept (it was asked).
    pub(crate) fn run_give_ups(&mut self, now: Tick, slow_check: bool, out: &mut Vec<Command>) {
        if slow_check {
            let mut slow: SmallVec<[(usize, PeerSlot, PeerSlot); 2]> = SmallVec::new();
            for &p in &self.partials {
                let p = p as usize;
                if let Some(o) = self.parole_owner(p)
                    && let Some(t) = self.parole_taker(o, p)
                {
                    slow.push((p, o, t));
                }
            }
            for (p, o, t) in slow {
                self.give_up(p, o, Some(t));
            }
        }
        if self.give_ups.is_empty() {
            return;
        }
        let queue = std::mem::take(&mut self.give_ups);
        for g in &queue {
            let p = g.piece as usize;
            let pc = &self.pieces[p];
            // Already reset, hashing (every block is in: the hash decides), or
            // owned by someone else by now.
            if pc.generation != g.generation
                || pc.st != PState::Partial
                || self.parole_owner(p) != Some(g.owner)
            {
                continue;
            }
            if g.heir.is_none() {
                self.pass_turn(p, g.owner);
            }
            if let Some(a) = self.aux.get_mut(self.pieces[p].aux) {
                a.owner = None;
                a.heir = g.heir;
                if g.heir.is_none()
                    && let Some(o) = a.owners.iter_mut().find(|o| o.peer == g.owner)
                {
                    o.at_fault = true;
                }
            }
            self.stats.parole_given_up += 1;
            let s = g.owner.0 as usize;
            let mut i = self
                .peers
                .get(s)
                .and_then(Option::as_ref)
                .map_or(0, |pr| pr.reqs.len());
            while i > 0 {
                i -= 1;
                let hit = self.peers[s]
                    .as_ref()
                    .and_then(|pr| pr.reqs.get(i))
                    .is_some_and(|e| {
                        e.key.piece.usize() == p
                            && e.generation == g.generation
                            && e.state == ReqState::Live
                    });
                if hit {
                    self.drop_request(s, i, now, out);
                }
            }
            if let Some(h) = g.heir {
                self.forget_timed_out(h.0 as usize, p, g.generation, out);
            }
            self.dirty_all = true;
        }
        let mut queue = queue;
        queue.clear();
        if self.give_ups.is_empty() {
            self.give_ups = queue;
        }
    }

    /// Peer `s` takes parole piece `p`'s generation over: end its timed-out
    /// requests of the generation now rather than at their expiry, as the
    /// timers would (Cancel, `forgotten`), so it can be asked those blocks
    /// again (I7 keeps a block with an open entry off its peer). Its late
    /// answer is still taken.
    fn forget_timed_out(&mut self, s: usize, p: usize, generation: Gen, out: &mut Vec<Command>) {
        let Some(mut pr) = self.peers.get_mut(s).and_then(Option::take) else {
            return;
        };
        let mut i = pr.reqs.len();
        while i > 0 {
            i -= 1;
            let e = pr.reqs[i];
            if e.key.piece.usize() != p
                || e.generation != generation
                || e.state != ReqState::TimedOut
            {
                continue;
            }
            pr.remove_at(i);
            if pr.fast && e.on_wire {
                if pr.forgotten.len() == crate::peer::FORGOTTEN_MAX {
                    pr.forgotten.pop_front();
                }
                pr.forgotten.push_back(e.key);
            }
            if e.on_wire {
                self.stats.cancels += 1;
                out.push(Command::Cancel {
                    peer: pr.slot,
                    key: e.key,
                });
            } else {
                self.stats.retracts += 1;
                out.push(Command::Retract {
                    peer: pr.slot,
                    key: e.key,
                });
            }
            self.aux_dec(&e, false, true, true);
        }
        pr.recompute_due(&self.cfg);
        self.peers[s] = Some(pr);
    }

    /// The holder that takes parole piece `p`'s generation over from owner
    /// `o`: the fastest one, neither choked nor snubbed, that would deliver the
    /// rest of the piece at least 4x sooner and a second earlier (the slow
    /// rule's bar), whatever its turn. A suspect (`Piece::suspects`) or a peer
    /// that connected after the first turn does not take over. The owner is
    /// judged by the blocks it has yet to be asked for, as its queue is already
    /// in its eta snapshot.
    fn parole_taker(&self, o: PeerSlot, p: usize) -> Option<PeerSlot> {
        let owner = self.peers.get(o.0 as usize).and_then(Option::as_ref)?;
        let pc = &self.pieces[p];
        let left = pc.nblocks.saturating_sub(pc.nrecv) as u64;
        let generation = pc.generation;
        let queued = owner
            .reqs
            .iter()
            .filter(|e| {
                e.key.piece.usize() == p && e.generation == generation && e.state == ReqState::Live
            })
            .count() as u64;
        // Seconds to deliver `n` more blocks after the snapshot's own block.
        let eta = |q: &Peer, n: u64| -> Option<f64> {
            let snap = q.eta_snap?;
            Some(
                ticks::as_secs_f64(snap)
                    + n.saturating_sub(1) as f64 * BLOCK_LEN as f64 / q.snap_rate,
            )
        };
        let mine = eta(owner, left.saturating_sub(queued).max(1))?;
        self.peers
            .iter()
            .flatten()
            .filter(|q| {
                q.slot != o
                    && !q.choked
                    && !q.snubbed
                    && q.holds(p)
                    && !pc.suspects.contains(&q.slot)
                    && !self.parole_newcomer(q, p)
            })
            .filter_map(|q| eta(q, left).map(|e| (e, q.slot)))
            .filter(|&(e, _)| e * 4.0 <= mine && mine - e >= 1.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, slot)| slot)
    }
}
