//! Parole (DESIGN §7): a piece whose generations kept failing with blocks from
//! several peers is fetched from one peer at a time, so the peers whose data
//! spoils it are found and the piece verifies.
//!
//! Attribution must not depend on anything a peer controls (which block it
//! sends last, when a late block lands, whether it refuses before or after
//! another peer's block). So the scheduler names each owner of the
//! generation, only owners are asked for it, and:
//! - an owner that stops (a request timed out, a refusal, a choke, a snub, a
//!   departure) hands the rest of the generation to the next owner by turn,
//!   with the blocks already in; it is at fault and goes to the back of the
//!   turn order (`Piece::passed`);
//! - a holder much faster than the owner takes the generation over and keeps
//!   the blocks in; a peer that connected later does too, until generations
//!   such peers took over have failed [`NEWCOMER_FAILS`] times. A tainted peer
//!   taking over from a tainted owner is the exception: the generation
//!   restarts for it alone (it is sealed), so whatever it fetches is its own.
//!   Taking over from an untainted owner, it keeps the blocks; if that
//!   generation fails the owner is tainted too, so each honest holder is
//!   drawn in at most once;
//! - when a generation fails, every owner is tainted for the piece
//!   (`Piece::marks`) and goes to the back of the turn order: the takers
//!   first, then the first owner, then those that stopped; a sole sender is
//!   also struck. A taker that stops before sending [`TAKER_MIN_BLOCKS`] is
//!   tainted too.
//! - the owner of a sealed generation that stops loses it (it restarts);
//!   after [`RESTART_LOSSES`] such losses a peer takes over no more for the
//!   piece. Being taken over never counts against a peer.
//!
//! So nobody can wipe an untainted owner's progress, routine stops cost only the
//! hand-over, and a peer that spoils generations ends up fetching one alone
//! (struck) or not at all. Marks are keyed by slot and connect time, so a
//! peer in a reused slot inherits nothing.

use seedpipe_types::{BLOCK_LEN, Gen, PeerSlot, PieceIdx, SlabBudget, Tick, ticks};
use smallvec::SmallVec;

use crate::Scheduler;
use crate::api::Command;
use crate::peer::{Peer, ReqState};
use crate::piece::PState;

/// Blocks a taker must send before it stops, or it is tainted and loses the
/// takeover (fewer if fewer were missing when it took over).
pub(crate) const TAKER_MIN_BLOCKS: u16 = 4;
/// Takeovers a peer may lose (see `Owner::short`) before it takes the piece
/// over no more.
pub(crate) const RESTART_LOSSES: u8 = 2;
/// Failed generations, or lost takeovers, of peers which connected after the
/// first turn, after which such peers take the piece over no more.
pub(crate) const NEWCOMER_FAILS: u8 = 2;

/// An owner that stopped or is taken over: hand its generation on, or restart
/// it for the taker, at the end of the turn.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GiveUp {
    pub piece: u32,
    pub generation: Gen,
    pub owner: PeerSlot,
    /// The peer that takes the generation over, for speed; `None` when the
    /// owner stopped on its own (it is then at fault).
    pub heir: Option<PeerSlot>,
    /// The taker is tainted: the generation restarts for it alone.
    pub restart: bool,
}

/// One owner of a parole generation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Owner {
    pub peer: PeerSlot,
    /// It took the generation over from a slower owner.
    pub took_over: bool,
    /// It stopped before the end on its own.
    pub at_fault: bool,
    /// It connected after the piece's first turn ended.
    pub newcomer: bool,
    /// Blocks it sent of this generation.
    pub got: u16,
    /// Blocks missing when it was named.
    pub missing: u16,
    /// When it was named, and the rate (bytes/s) its takeover was judged by.
    pub since: Tick,
    pub rate: f64,
}

impl Owner {
    /// A taker that stops (`stopped`) or is taken over has lost its takeover
    /// if it sent under half the blocks its rate promised since it took over
    /// (after a second's grace);
    /// one that stops, also if it sent under [`TAKER_MIN_BLOCKS`].
    fn short(&self, now: Tick, stopped: bool) -> bool {
        if !self.took_over {
            return false;
        }
        // A second's grace for the first block to arrive.
        let secs = (ticks::as_secs_f64(now.saturating_sub(self.since)) - 1.0).max(0.0);
        let half = (secs * self.rate / BLOCK_LEN as f64 / 2.0) as u64;
        let floor = if stopped { TAKER_MIN_BLOCKS as u64 } else { 0 };
        (self.got as u64) < half.max(floor).min(self.missing as u64)
    }
}

/// A peer taking a generation over, and whether it restarts for it.
pub(crate) type Taker = (PeerSlot, bool);

/// What piece `p` holds against a peer, valid for the connection in `peer`'s
/// slot that was there at `since`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub peer: PeerSlot,
    pub since: Tick,
    /// It owned a failed generation, or took one over and stopped early.
    pub tainted: bool,
    /// Takeovers it lost (`Owner::short`) or sealed generations it stopped.
    pub losses: u8,
}

/// The peer next in line for a parole generation it took over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Heir {
    pub peer: PeerSlot,
    pub since: Tick,
    /// The generation was restarted for it (sealed).
    pub restart: bool,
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
    /// taking it over (`Piece::heir`) is next while it can fetch. Otherwise
    /// the generation waits for the holder with the earliest turn
    /// (`parole_turn`) that can fetch, and among those for the one that would
    /// deliver the whole piece soonest: `s` gives way to one whose whole-piece
    /// eta (snapshot, as in the slow rule) is under 2/3 of its own, or to any
    /// sampled one if `s` is unsampled. A peer that is choked or snubbed, or
    /// that cannot be asked any block still missing (`parole_stuck`), gives
    /// way to any holder that is none of these.
    pub(crate) fn solo_blocked(&self, s: usize, p: usize) -> bool {
        let pc = &self.pieces[p];
        if !pc.solo() {
            return false;
        }
        let able =
            |q: &Peer| !q.choked && !q.snubbed && q.holds(p) && !self.parole_stuck(q, p);
        if let Some(o) = self.aux.get(pc.aux).and_then(|a| a.owner) {
            return o.0 as usize != s;
        }
        if let Some(h) = pc.heir
            && self
                .peers
                .get(h.peer.0 as usize)
                .and_then(Option::as_ref)
                .is_some_and(|q| q.joined_at <= h.since && able(q))
        {
            return h.peer.0 as usize != s;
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

    /// Peer `q` has an open entry (a request that timed out or was cancelled
    /// and has yet to end) for every block of parole piece `p` still missing,
    /// so it cannot be asked for any of them (I7) and must not hold the
    /// generation back.
    fn parole_stuck(&self, q: &Peer, p: usize) -> bool {
        let pc = &self.pieces[p];
        let missing = pc.nblocks.saturating_sub(pc.nrecv) as usize;
        let open = q
            .reqs
            .iter()
            .filter(|e| {
                e.key.piece.usize() == p
                    && e.generation == pc.generation
                    && e.state != ReqState::Live
                    && !self.have.get(self.lay.gblock(e.key))
            })
            .count();
        missing > 0 && open >= missing
    }

    /// Peer `q` connected after piece `p`'s first parole turn ended.
    fn parole_newcomer(&self, q: &Peer, p: usize) -> bool {
        let since = self.pieces[p].turns_since;
        since != 0 && q.joined_at > since
    }

    /// Piece `p`'s mark on peer `q`, if one was made while `q` was connected.
    fn parole_mark(&self, q: &Peer, p: usize) -> Option<&Mark> {
        self.pieces[p]
            .marks
            .iter()
            .find(|m| m.peer == q.slot && q.joined_at <= m.since)
    }

    /// Piece `p`'s mark on the peer in slot `peer` (made now if it has none);
    /// `None` if that peer is gone.
    fn parole_mark_mut(&mut self, p: usize, peer: PeerSlot) -> Option<&mut Mark> {
        let joined = self.peers.get(peer.0 as usize)?.as_ref()?.joined_at;
        let now = self.now.max(1);
        let marks = &mut self.pieces[p].marks;
        let i = match marks.iter().position(|m| m.peer == peer) {
            Some(i) if joined <= marks[i].since => i,
            Some(i) => {
                marks[i] = Mark {
                    peer,
                    since: now,
                    tainted: false,
                    losses: 0,
                };
                i
            }
            None => {
                marks.push(Mark {
                    peer,
                    since: now,
                    tainted: false,
                    losses: 0,
                });
                marks.len() - 1
            }
        };
        marks.get_mut(i)
    }

    fn parole_taint(&mut self, p: usize, peer: PeerSlot) {
        if let Some(m) = self.parole_mark_mut(p, peer) {
            m.tainted = true;
        }
    }

    /// A request of a parole generation that has no owner names its owner.
    pub(crate) fn parole_claim(&mut self, s: usize, p: usize) {
        let pc = &self.pieces[p];
        if !pc.solo() {
            return;
        }
        let Some(q) = self.peers.get(s).and_then(Option::as_ref) else {
            return;
        };
        let newcomer = self.parole_newcomer(q, p);
        let rate = q.snap_rate;
        let now = self.now;
        let peer = PeerSlot(s as u32);
        let heir = pc
            .heir
            .filter(|h| h.peer == peer && q.joined_at <= h.since);
        let missing = pc.nblocks.saturating_sub(pc.nrecv);
        let pc = &mut self.pieces[p];
        if let Some(a) = self.aux.get_mut(pc.aux)
            && a.owner.is_none()
        {
            pc.heir = None;
            a.owner = Some(peer);
            if let Some(h) = heir {
                a.sealed = h.restart;
            }
            match a.owners.iter_mut().find(|o| o.peer == peer) {
                Some(o) => {
                    o.took_over = heir.is_some();
                    o.missing = missing;
                    o.got = 0;
                    o.since = now;
                    o.rate = rate;
                }
                None => a.owners.push(Owner {
                    peer,
                    took_over: heir.is_some(),
                    at_fault: false,
                    newcomer,
                    got: 0,
                    missing,
                    since: now,
                    rate,
                }),
            }
        }
    }

    /// Owner `peer` of parole piece `p` sent a block of the generation.
    pub(crate) fn parole_got(&mut self, p: usize, peer: PeerSlot) {
        if let Some(o) = self
            .aux
            .get_mut(self.pieces[p].aux)
            .and_then(|a| a.owners.iter_mut().find(|o| o.peer == peer))
        {
            o.got = o.got.saturating_add(1);
        }
    }

    /// Parole piece `p`'s generation failed its hash; `sole` is its only
    /// sender. Every owner is tainted and goes to the back of the turn order:
    /// those that took it over first, then the first owner, then those that
    /// stopped (see the module doc).
    pub(crate) fn parole_failed(&mut self, p: usize, sole: Option<PeerSlot>) {
        if !self.pieces[p].solo() {
            return;
        }
        self.pieces[p].heir = None;
        let mut back: SmallVec<[PeerSlot; 4]> = SmallVec::new();
        if let Some(s) = sole {
            back.push(s);
        } else if let Some(a) = self.aux.get(self.pieces[p].aux) {
            let owners = &a.owners;
            if owners.iter().any(|o| o.took_over && o.newcomer) {
                let pc = &mut self.pieces[p];
                pc.newcomer_fails = pc.newcomer_fails.saturating_add(1);
            }
            let first = owners.first().filter(|o| !o.at_fault);
            back.extend(
                owners
                    .iter()
                    .skip(1)
                    .filter(|o| !o.at_fault)
                    .chain(first)
                    .chain(owners.iter().filter(|o| o.at_fault))
                    .map(|o| o.peer),
            );
        }
        for b in back {
            self.parole_taint(p, b);
            self.pass_turn(p, b);
        }
    }

    /// Owner `peer` of parole piece `p` stopped (`heir` None) or is taken over
    /// by `heir`: queue the hand-over for the end of the turn (`run_give_ups`).
    pub(crate) fn give_up(&mut self, p: usize, peer: PeerSlot, heir: Option<Taker>) {
        if self.parole_owner(p) != Some(peer) {
            return;
        }
        let generation = self.pieces[p].generation;
        self.give_ups.push(GiveUp {
            piece: p as u32,
            generation,
            owner: peer,
            heir: heir.map(|h| h.0),
            restart: heir.is_some_and(|h| h.1),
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

    /// Hand on the generations whose owners stopped this turn, or that cannot
    /// fetch any block left (`parole_stuck`). The old owner's live requests of
    /// the generation are cancelled so the next owner can take those blocks; a
    /// block it still sends is kept (it was asked). When the eta snapshots
    /// were refreshed, a much faster holder takes a generation over
    /// (`parole_taker`). A sealed generation restarts instead of passing on.
    pub(crate) fn run_give_ups(
        &mut self,
        now: Tick,
        slow_check: bool,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        let mut found: SmallVec<[(usize, PeerSlot, Option<Taker>); 2]> = SmallVec::new();
        for &p in &self.partials {
            let p = p as usize;
            let Some(o) = self.parole_owner(p) else {
                continue;
            };
            let generation = self.pieces[p].generation;
            if let Some(q) = self.peers.get(o.0 as usize).and_then(Option::as_ref)
                && !q.reqs.iter().any(|e| {
                    e.key.piece.usize() == p
                        && e.generation == generation
                        && e.state == ReqState::Live
                })
                && self.parole_stuck(q, p)
            {
                found.push((p, o, None));
            } else if slow_check && let Some(t) = self.parole_taker(o, p) {
                found.push((p, o, Some(t)));
            }
        }
        for (p, o, t) in found {
            self.give_up(p, o, t);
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
            self.stats.parole_given_up += 1;
            let (rec, sealed) = self
                .aux
                .get(pc.aux)
                .map(|a| (a.owners.iter().find(|x| x.peer == g.owner).copied(), a.sealed))
                .unwrap_or((None, false));
            let stopped = g.heir.is_none();
            if stopped {
                self.pass_turn(p, g.owner);
            }
            // A taker that delivered short of its promise lost the takeover;
            // one that stopped so is tainted. A sealed generation's owner that
            // stops loses it outright.
            let short = rec.is_some_and(|o| o.short(now, stopped));
            if std::env::var("PDBG").is_ok() { eprintln!("DBG giveup t={:.2} owner {:?} heir {:?} restart {} rec {:?} short {short} sealed {sealed} nrecv {}", now as f64/1e6, g.owner, g.heir, g.restart, rec, self.pieces[p].nrecv); }
            if short || (stopped && sealed) {
                if short && rec.is_some_and(|o| o.newcomer) {
                    let pc = &mut self.pieces[p];
                    pc.newcomer_fails = pc.newcomer_fails.saturating_add(1);
                }
                if let Some(m) = self.parole_mark_mut(p, g.owner) {
                    m.losses = m.losses.saturating_add(1);
                    m.tainted |= stopped && short;
                }
            }
            if g.restart || (stopped && sealed) {
                self.parole_restart(p, g.heir, now, budget, out);
                continue;
            }
            if let Some(a) = self.aux.get_mut(self.pieces[p].aux) {
                a.owner = None;
                if g.heir.is_none()
                    && let Some(o) = a.owners.iter_mut().find(|o| o.peer == g.owner)
                {
                    o.at_fault = true;
                }
            }
            self.pieces[p].heir = g.heir.map(|peer| Heir {
                peer,
                since: now.max(1),
                restart: false,
            });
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

    /// Restart parole piece `p`'s generation: its blocks are dropped, as on an
    /// abandon, with no strike. `heir`, a tainted peer taking the piece over,
    /// owns the new generation alone (sealed); with no heir, the owner of a
    /// sealed generation stopped and the next owner goes by turn.
    fn parole_restart(
        &mut self,
        p: usize,
        heir: Option<PeerSlot>,
        now: Tick,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        self.drop_piece(p, now, budget, out);
        self.stats.resets += 1;
        out.push(Command::Reset {
            piece: PieceIdx(p as u32),
            new_generation: self.pieces[p].generation,
            strike: SmallVec::new(),
        });
        self.pieces[p].heir = heir.map(|peer| Heir {
            peer,
            since: now.max(1),
            restart: true,
        });
        self.dirty_all = true;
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
    /// `o`, and whether the generation restarts for it: the fastest able
    /// holder that would deliver what it is to fetch at least 4x sooner and a
    /// second earlier than the owner the rest (the slow rule's bar), whatever
    /// its turn. It keeps the blocks in (it fetches the rest), except a tainted
    /// peer taking over from a tainted owner: the generation restarts for it
    /// (it fetches the whole piece), and not after [`RESTART_LOSSES`]. A peer
    /// that connected later takes over while [`NEWCOMER_FAILS`] allows. The owner is judged by the
    /// blocks it has yet to be asked for, as its queue is already in its eta
    /// snapshot, at the rate it delivers now.
    fn parole_taker(&self, o: PeerSlot, p: usize) -> Option<Taker> {
        let owner = self.peers.get(o.0 as usize).and_then(Option::as_ref)?;
        let pc = &self.pieces[p];
        let left = pc.nblocks.saturating_sub(pc.nrecv) as u64;
        let whole = pc.nblocks as u64;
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
        // The owner by the rate it delivers now: the bandwidth it showed
        // before (`Peer::bw_max`) must not keep a slowing owner looking fast.
        let now_rate = owner.rate.get(self.now).max(1.0).min(owner.snap_rate);
        let mine = ticks::as_secs_f64(owner.eta_snap?)
            + left.saturating_sub(queued).saturating_sub(1) as f64 * BLOCK_LEN as f64 / now_rate;
        let owner_tainted = self.parole_mark(owner, p).is_some_and(|m| m.tainted);
        self.peers
            .iter()
            .flatten()
            .filter(|q| {
                q.slot != o && !q.choked && !q.snubbed && q.holds(p) && !self.parole_stuck(q, p)
            })
            .filter_map(|q| {
                let mark = self.parole_mark(q, p);
                if mark.is_some_and(|m| m.losses >= RESTART_LOSSES) {
                    return None;
                }
                let restart = if mark.is_some_and(|m| m.tainted) && owner_tainted {
                    true
                } else if self.parole_newcomer(q, p) && pc.newcomer_fails >= NEWCOMER_FAILS {
                    return None;
                } else {
                    false
                };
                eta(q, if restart { whole } else { left }).map(|e| (e, q.slot, restart))
            })
            .filter(|&(e, _, _)| e * 4.0 <= mine && mine - e >= 1.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, slot, restart)| (slot, restart))
    }
}
