//! Parole (DESIGN §7): a piece whose generations kept failing with blocks from
//! several peers is fetched from one peer per generation, so a failure names
//! the peer that sent the bad data.
//!
//! Attribution must not depend on anything a peer controls (which block it
//! sends last, when a late block lands, whether it refuses before or after
//! another peer's block). So the scheduler, not arrival order, names each
//! owner of the generation, and only owners are asked for it. An owner that
//! stops (a request timed out, a refusal, a choke, a snub, a departure, or a
//! much faster holder) hands the rest of the generation to the next owner and
//! goes to the back of the turn order (`Piece::passed`). When a generation
//! with one sender fails, that sender is struck; when one with several owners
//! fails, its first owner, the one that stopped, goes to the back behind the
//! others. Either way the next generation goes to a peer that did not cause
//! the failure, so with one good holder the piece verifies.

use seedpipe_types::{Gen, PeerSlot, Tick};
use smallvec::SmallVec;

use crate::Scheduler;
use crate::api::Command;
use crate::peer::{Peer, ReqState};
use crate::piece::PState;

/// An owner that stopped: hand its generation on at the end of the turn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GiveUp {
    pub piece: u32,
    pub generation: Gen,
    pub owner: PeerSlot,
    /// Move the owner to the back of the turn order. Not for an owner that
    /// gives way to a much faster holder: it did nothing wrong.
    pub pass: bool,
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
    /// Once the generation has an owner, everyone else is blocked. Before that,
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
        if let Some(o) = self.aux.get(pc.aux).and_then(|a| a.owner) {
            return o.0 as usize != s;
        }
        let Some(me) = self.peers.get(s).and_then(Option::as_ref) else {
            return true;
        };
        let able = |q: &Peer| !q.choked && !q.snubbed && q.holds(p);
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

    /// Peer `q`'s place in piece `p`'s turn order, lowest first: 0 for a peer
    /// that has not had a turn, then the order of `Piece::passed`. A peer that
    /// joined after the last turn ended counts as having just had one, so a
    /// peer cannot buy a fresh turn by reconnecting.
    fn parole_turn(&self, q: &Peer, p: usize) -> usize {
        let pc = &self.pieces[p];
        match pc.passed.iter().position(|x| *x == q.slot) {
            Some(i) => i + 1,
            None if !pc.passed.is_empty() && q.joined_at > pc.passed_at => pc.passed.len() + 1,
            None => 0,
        }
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
            a.owner = Some(peer);
            if !a.owners.contains(&peer) {
                a.owners.push(peer);
            }
        }
    }

    /// Parole piece `p`'s generation failed its hash; `sole` is its only sender.
    /// The next generation goes first to peers that did not cause it: a sole
    /// sender goes to the back of the turn order, else the generation's first
    /// owner (which stopped before the end) goes behind its later owners.
    pub(crate) fn parole_failed(&mut self, p: usize, sole: Option<PeerSlot>) {
        if !self.pieces[p].solo() {
            return;
        }
        if let Some(s) = sole {
            self.pass_turn(p, s);
            return;
        }
        let owners = self
            .aux
            .get(self.pieces[p].aux)
            .map(|a| a.owners.clone())
            .unwrap_or_default();
        if let Some((first, later)) = owners.split_first() {
            for o in later {
                self.pass_turn(p, *o);
            }
            self.pass_turn(p, *first);
        }
    }

    /// Owner `peer` of parole piece `p` stopped: queue the hand-over for the
    /// end of the turn (`run_give_ups`).
    pub(crate) fn give_up(&mut self, p: usize, peer: PeerSlot, pass: bool) {
        if self.parole_owner(p) != Some(peer) {
            return;
        }
        let generation = self.pieces[p].generation;
        self.give_ups.push(GiveUp {
            piece: p as u32,
            generation,
            owner: peer,
            pass,
        });
    }

    /// Peer `s` stopped serving us (choke, snub, departure): every parole
    /// generation it owns is given up.
    pub(crate) fn give_up_all(&mut self, s: usize) {
        let peer = PeerSlot(s as u32);
        for i in 0..self.partials.len() {
            let p = self.partials[i] as usize;
            self.give_up(p, peer, true);
        }
    }

    /// Move `peer` to the back of piece `p`'s turn order.
    pub(crate) fn pass_turn(&mut self, p: usize, peer: PeerSlot) {
        let now = self.now;
        let pc = &mut self.pieces[p];
        pc.passed.retain(|x| *x != peer);
        pc.passed.push(peer);
        pc.passed_at = now;
    }

    /// Hand on the generations whose owners stopped this turn, and those whose
    /// owner a holder with no later turn would beat by 4x and a second (the slow
    /// rule's bar), checked when the eta snapshots are refreshed. The old
    /// owner's live requests of the generation are cancelled so the next owner
    /// can take those blocks; a block it still sends is kept (it was asked).
    pub(crate) fn run_give_ups(&mut self, now: Tick, slow_check: bool, out: &mut Vec<Command>) {
        if slow_check {
            let mut slow: SmallVec<[(usize, PeerSlot); 2]> = SmallVec::new();
            for &p in &self.partials {
                let p = p as usize;
                if let Some(o) = self.parole_owner(p)
                    && self.owner_much_slower(o, p)
                {
                    slow.push((p, o));
                }
            }
            for (p, o) in slow {
                self.give_up(p, o, false);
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
            if g.pass {
                self.pass_turn(p, g.owner);
            }
            if let Some(a) = self.aux.get_mut(self.pieces[p].aux) {
                a.owner = None;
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
            self.dirty_all = true;
        }
        let mut queue = queue;
        queue.clear();
        if self.give_ups.is_empty() {
            self.give_ups = queue;
        }
    }

    /// Whether another able holder of `p` with no later turn than owner `o`
    /// would deliver the whole piece at least 4x sooner and a second earlier.
    fn owner_much_slower(&self, o: PeerSlot, p: usize) -> bool {
        let Some(owner) = self.peers.get(o.0 as usize).and_then(Option::as_ref) else {
            return false;
        };
        let Some(mine) = self.slow_eta(owner, p, true) else {
            return false;
        };
        let turn = self.parole_turn(owner, p);
        self.peers.iter().flatten().any(|q| {
            q.slot != o
                && !q.choked
                && !q.snubbed
                && q.holds(p)
                && self.parole_turn(q, p) <= turn
                && self
                    .slow_eta(q, p, true)
                    .is_some_and(|e| e * 4.0 <= mine && mine - e >= 1.0)
        })
    }
}
