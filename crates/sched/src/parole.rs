//! Parole (DESIGN §7): a piece whose generations kept failing with blocks from
//! several peers is fetched from one peer at a time, so the peer whose data
//! spoils it is found and the piece verifies.
//!
//! Every parole generation has exactly one sender, its owner, named by the
//! scheduler at its first request; nobody else is asked for it. A failure is
//! therefore always pinned on one peer (struck, banned at its second), and no
//! rule needs to judge which of several peers spoiled a generation, which
//! every earlier design got wrong in some way a peer could steer.
//!
//! - **An owner that stops keeps the generation.** A choke, a snub or a
//!   request that timed out does not end its ownership: its timed-out
//!   requests end at once, so it is asked those blocks again, and a choked
//!   owner is asked again when it unchokes.
//! - **An owner that is gone loses it.** It disconnected, or refused a block
//!   (BEP 6: the piece is gone from it). The generation restarts with no
//!   strike.
//! - **A much faster holder takes the piece over.** The generation restarts
//!   for a holder that would fetch the whole piece at least 4x sooner and a
//!   second earlier than the owner the rest; each wasted takeover of the
//!   piece doubles the 4x. The owner is judged at the rate it delivers now.
//!   That is the rate it was named at while it is new, stopped or just
//!   unchoked. A choked or snubbed owner counts as resuming at
//!   [`PAUSE_MAX`], and nobody takes over in its first [`PAUSE_GRACE`].
//! - **An owner at fault pays, however its tenure ends.** It is at fault if
//!   it is gone, stopped, delivers at under a quarter of the rate it was
//!   named at, is overdue (unstopped [`OVERDUE`] times as long as it
//!   promised), or its generation fails. It then goes to the back of the
//!   turn order. If it had taken the piece over, the takeover was wasted:
//!   its tenure, and the owner time its takeover threw away, are added to
//!   the piece's waste. An owner taken over while not at fault pays
//!   nothing; its taker answers for the owner time it threw away.
//! - **A pause is no hand-off.** An owner paused (choked or silent for
//!   [`PAUSE_MAX`]) or overdue loses the generation to a taker, or else to
//!   the next holder in turn, never to the fastest holder for free.
//! - **A waste budget per piece.** A takeover is allowed only while the
//!   piece's waste plus the owner time it would throw away fits in the
//!   owner's promise for the whole piece. However many connections an
//!   attacker opens, wasted takeovers cost at most that, plus the last one's
//!   stall (a pause or overdue window). An honest stop or reconnect spends
//!   only what it wasted, so a fast peer can still rescue a slow owner.
//!
//! The heir is keyed by slot and connect time, so a peer in a reused slot
//! inherits nothing.

use seedpipe_types::{BLOCK_LEN, Gen, PeerSlot, PieceIdx, SlabBudget, Tick, ticks};
use smallvec::SmallVec;

use crate::Scheduler;
use crate::api::Command;
use crate::peer::{Peer, ReqState};
use crate::piece::PState;

/// An owner choked (or silent while snubbed) under this long is not taken
/// over at all.
pub(crate) const PAUSE_GRACE: Tick = ticks::ms(500);
/// An owner choked (or silent while snubbed) this long, longer than a rechoke
/// round, is paused: the generation restarts for a taker or the next holder
/// in turn, and the owner pays for it. Until then it is judged as if it resumed at `PAUSE_MAX`.
pub(crate) const PAUSE_MAX: Tick = ticks::secs(15);
/// An owner is judged by the rate it delivers at only once it has owned the
/// piece (or been unchoked) this long, the rate estimate's time constant. Until
/// then it is judged by the rate it was named at.
pub(crate) const OWNER_GRACE: Tick = ticks::secs(2);
/// An owner is overdue once it has been unstopped (neither choked nor
/// snubbed) for `OVERDUE` times as long as it promised to need for the whole
/// piece (at the rate it was named at), plus [`OWNER_GRACE`].
pub(crate) const OVERDUE: f64 = 4.0;

/// Why an owner's tenure ends or changes; handled at the end of the turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// A request of the generation timed out: end its timed-out entries so
    /// the owner can be asked those blocks again.
    TimedOut,
    /// It disconnected or refused a block: the generation restarts.
    Gone,
    /// The generation restarts for `taker` (or, if `None`, for the next
    /// holder in turn). `charged` if the owner was at fault: stopped, behind
    /// its promise or overdue.
    Taken {
        taker: Option<PeerSlot>,
        charged: bool,
    },
}

/// An owner's tenure that is to be ended or changed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GiveUp {
    pub piece: u32,
    pub generation: Gen,
    pub owner: PeerSlot,
    pub why: Why,
}

/// The current owner's tenure of a parole generation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Tenure {
    /// When it was named, and its snapshot rate (bytes/s) then.
    pub since: Tick,
    pub rate: f64,
    /// It took the piece over (the generation restarted for it).
    pub took_over: bool,
    /// Owner time the takeover threw away: the tenure it ended, and those
    /// that tenure had thrown away in turn.
    pub wiped: Tick,
    /// Time it was neither choked nor snubbed, as of `seen`.
    pub active: Tick,
    pub seen: Tick,
}

/// The peer the next generation was restarted for by a takeover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Heir {
    pub peer: PeerSlot,
    pub since: Tick,
    /// [`Tenure::wiped`] for its tenure.
    pub wiped: Tick,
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
    /// Once the generation has an owner, everyone else is blocked; a peer it
    /// was restarted for (`Piece::heir`) is next while it can fetch.
    /// Otherwise the generation waits for the holder with the earliest turn
    /// (`parole_turn`) that can fetch, and among those for the one that would
    /// deliver the whole piece soonest: `s` gives way to one whose whole-piece
    /// eta (snapshot, as in the slow rule) is under 2/3 of its own, or to any
    /// sampled one if `s` is unsampled. A peer that is choked or snubbed
    /// gives way to any holder that is neither.
    pub(crate) fn solo_blocked(&self, s: usize, p: usize) -> bool {
        let pc = &self.pieces[p];
        if !pc.solo() {
            return false;
        }
        let able = |q: &Peer| !q.choked && !q.snubbed && q.holds(p);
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
        let newcomer = pc.turns_since != 0 && q.joined_at > pc.turns_since;
        (newcomer, place)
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
        let peer = PeerSlot(s as u32);
        let heir = pc.heir.filter(|h| h.peer == peer && q.joined_at <= h.since);
        let tenure = Tenure {
            since: self.now,
            rate: q.snap_rate,
            took_over: heir.is_some(),
            wiped: heir.map_or(0, |h| h.wiped),
            active: 0,
            seen: self.now,
        };
        let pc = &mut self.pieces[p];
        if let Some(a) = self.aux.get_mut(pc.aux)
            && a.owner.is_none()
        {
            pc.heir = None;
            a.owner = Some(peer);
            a.tenure = tenure;
        }
    }

    /// End the current owner's tenure of parole piece `p`. If it was at
    /// `fault`, it goes to the back of the turn order, and if it had taken the
    /// piece over, that takeover was wasted: its tenure and the owner time it
    /// threw away count against the piece's waste budget. Returns the owner
    /// and its tenure.
    fn parole_end_tenure(&mut self, p: usize, fault: bool) -> Option<(PeerSlot, Tenure)> {
        let now = self.now;
        let a = self.aux.get_mut(self.pieces[p].aux)?;
        let owner = a.owner.take()?;
        let t = std::mem::take(&mut a.tenure);
        if fault {
            if t.took_over {
                let pc = &mut self.pieces[p];
                pc.waste = pc
                    .waste
                    .saturating_add(now.saturating_sub(t.since))
                    .saturating_add(t.wiped);
                pc.wasted = pc.wasted.saturating_add(1);
            }
            self.pass_turn(p, owner);
        }
        Some((owner, t))
    }

    /// Parole piece `p`'s generation failed its hash; `sole` is its only
    /// sender (on parole, its owner). It goes to the back of the turn order.
    pub(crate) fn parole_failed(&mut self, p: usize, sole: Option<PeerSlot>) {
        if !self.pieces[p].solo() {
            return;
        }
        let owner = self.parole_end_tenure(p, true).map(|(o, _)| o);
        if let Some(b) = sole.filter(|&b| Some(b) != owner) {
            self.pass_turn(p, b);
        }
    }

    /// Queue `why` for owner `peer` of parole piece `p` (`run_give_ups`).
    pub(crate) fn give_up(&mut self, p: usize, peer: PeerSlot, why: Why) {
        if self.parole_owner(p) != Some(peer) {
            return;
        }
        let generation = self.pieces[p].generation;
        self.give_ups.push(GiveUp {
            piece: p as u32,
            generation,
            owner: peer,
            why,
        });
    }

    /// Peer `s` is gone: every parole generation it owns restarts.
    pub(crate) fn give_up_all(&mut self, s: usize) {
        let peer = PeerSlot(s as u32);
        for i in 0..self.partials.len() {
            let p = self.partials[i] as usize;
            self.give_up(p, peer, Why::Gone);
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

    /// Handle this turn's owner events (see the module doc). When the eta
    /// snapshots were refreshed, a much faster holder takes a generation over
    /// (`parole_taker`).
    pub(crate) fn run_give_ups(
        &mut self,
        now: Tick,
        slow_check: bool,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        if slow_check {
            // Owners' unstopped time, for `overdue`.
            for i in 0..self.partials.len() {
                let p = self.partials[i] as usize;
                let Some(o) = self.parole_owner(p) else {
                    continue;
                };
                let stopped = self
                    .peers
                    .get(o.0 as usize)
                    .and_then(Option::as_ref)
                    .is_none_or(|q| q.choked || q.snubbed);
                if let Some(a) = self.aux.get_mut(self.pieces[p].aux) {
                    let t = &mut a.tenure;
                    if !stopped {
                        t.active = t.active.saturating_add(now.saturating_sub(t.seen));
                    }
                    t.seen = now;
                }
            }
            let mut found: SmallVec<[(usize, PeerSlot, Why); 2]> = SmallVec::new();
            for &p in &self.partials {
                let p = p as usize;
                if let Some(o) = self.parole_owner(p)
                    && let Some(why) = self.parole_taker(o, p)
                {
                    found.push((p, o, why));
                }
            }
            for (p, o, why) in found {
                self.give_up(p, o, why);
            }
        }
        if self.give_ups.is_empty() {
            return;
        }
        let mut queue = std::mem::take(&mut self.give_ups);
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
            match g.why {
                Why::TimedOut => {
                    self.forget_timed_out(g.owner.0 as usize, p, g.generation, out);
                    self.dirty_all = true;
                }
                Why::Gone => {
                    self.stats.parole_given_up += 1;
                    self.parole_end_tenure(p, true);
                    self.parole_restart(p, None, now, budget, out);
                }
                Why::Taken { taker, charged } => {
                    self.stats.parole_given_up += 1;
                    let Some((_, t)) = self.parole_end_tenure(p, charged) else {
                        continue;
                    };
                    // A takeover of an owner not at fault throws its time away:
                    // the taker answers for it if it wastes the piece in turn.
                    let heir = taker.map(|peer| Heir {
                        peer,
                        since: now.max(1),
                        wiped: if charged {
                            0
                        } else {
                            t.wiped.saturating_add(now.saturating_sub(t.since))
                        },
                    });
                    self.parole_restart(p, heir, now, budget, out);
                }
            }
        }
        queue.clear();
        if self.give_ups.is_empty() {
            self.give_ups = queue;
        }
    }

    /// Restart parole piece `p`'s generation: its blocks are dropped, as on an
    /// abandon, with no strike. `heir` owns the new generation first.
    fn parole_restart(
        &mut self,
        p: usize,
        heir: Option<Heir>,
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
        self.pieces[p].heir = heir;
        self.dirty_all = true;
    }

    /// The owner `s` of parole piece `p` let a request time out: end its
    /// timed-out requests of the generation now rather than at their expiry,
    /// as the timers would (Cancel, `forgotten`), so it can be asked those
    /// blocks again (I7 keeps a block with an open entry off its peer). Its
    /// late answer is still taken: it is the generation's only sender.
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

    /// Whether parole piece `p`'s generation restarts away from owner `o`,
    /// and for whom (see the module doc).
    ///
    /// The owner is judged by the blocks it has yet to be asked for, at the
    /// lower of its rate now and its snapshot rate, or at the rate it was
    /// named at while new, stopped or just unchoked; stopped, as if it resumed
    /// at [`PAUSE_MAX`], and stopped under [`PAUSE_GRACE`], not at all. It is
    /// at fault if it is stopped, delivers at under a quarter of the rate it
    /// was named at, or is overdue. A taker is the fastest holder, neither choked nor
    /// snubbed, that would fetch the whole piece at least 4x sooner and a
    /// second earlier than the owner the rest (overdue: within 4x of it).
    ///
    /// A taker may take the piece over only while the owner time at stake
    /// fits in the piece's waste budget: what wasted takeovers have not used
    /// of the owner's promise for the whole piece. At stake is the owner time
    /// the takeover throws away: wasted now if the owner is at fault and had
    /// itself taken over, else if the taker wastes the piece in turn. Past
    /// the budget, an owner still loses the generation to the next holder in
    /// turn if it is paused or overdue, or stopped while a taker would have
    /// taken it. Otherwise it keeps it.
    pub(crate) fn parole_taker(&self, o: PeerSlot, p: usize) -> Option<Why> {
        let owner = self.peers.get(o.0 as usize).and_then(Option::as_ref)?;
        let tenure = self.aux.get(self.pieces[p].aux)?.tenure;
        let pc = &self.pieces[p];
        let now = self.now;
        // A choked owner since its choke, a snubbed one since its last block.
        let stopped = owner.choked || owner.snubbed;
        let stopped_for = if owner.choked {
            now.saturating_sub(owner.choked_since)
        } else if owner.snubbed {
            now.saturating_sub(owner.last_block_at.max(tenure.since))
        } else {
            0
        };
        if stopped && stopped_for < PAUSE_GRACE {
            return None;
        }
        let paused = stopped && stopped_for >= PAUSE_MAX;
        let left = pc.nblocks.saturating_sub(pc.nrecv) as u64;
        let whole = pc.nblocks as u64;
        let generation = pc.generation;
        // An owner that was just named or just unchoked us still shows in its
        // rate the time nobody asked it anything, and a stopped one's rate
        // decays: they are judged at the rate they were named at.
        let resumed = if owner.unchoked_since > tenure.since {
            owner.unchoked_since
        } else {
            tenure.since
        };
        let named_rate = tenure.rate.max(1.0);
        let now_rate = if stopped || now.saturating_sub(resumed) < OWNER_GRACE {
            named_rate
        } else {
            owner.rate.get(now).max(1.0).min(owner.snap_rate)
        };
        // Under a quarter: a rate estimate still recovering from a short
        // choke is no fault.
        let behind = now_rate * 4.0 < named_rate;
        let promised = whole as f64 * BLOCK_LEN as f64 / named_rate;
        let active = tenure.active
            + if stopped {
                0
            } else {
                now.saturating_sub(tenure.seen)
            };
        let overdue =
            ticks::as_secs_f64(active) >= OVERDUE * promised + ticks::as_secs_f64(OWNER_GRACE);
        let fault = stopped || behind || overdue;
        let mine = if paused {
            f64::INFINITY
        } else {
            let queued = owner
                .reqs
                .iter()
                .filter(|e| {
                    e.key.piece.usize() == p
                        && e.generation == generation
                        && e.state == ReqState::Live
                })
                .count() as u64;
            // A stopped owner: as if it resumed at `PAUSE_MAX`.
            let wait = if stopped {
                PAUSE_MAX.saturating_sub(stopped_for)
            } else {
                0
            };
            ticks::as_secs_f64(wait)
                + owner.eta_snap.map_or(0.0, ticks::as_secs_f64)
                + left.saturating_sub(queued).saturating_sub(1) as f64 * BLOCK_LEN as f64 / now_rate
        };
        // Each wasted takeover doubles the speedup the next taker needs.
        let speedup = 4.0 * f64::from(1u32 << pc.wasted.min(16));
        let able = |q: &&Peer| q.slot != o && !q.choked && !q.snubbed && q.holds(p);
        if !self.peers.iter().flatten().any(|q| able(&q)) {
            return None;
        }
        let taker = self
            .peers
            .iter()
            .flatten()
            .filter(able)
            .filter_map(|q| {
                let snap = q.eta_snap?;
                let e = ticks::as_secs_f64(snap)
                    + whole.saturating_sub(1) as f64 * BLOCK_LEN as f64 / q.snap_rate;
                Some((e, q.slot))
            })
            .filter(|&(e, _)| {
                if overdue {
                    e <= 4.0 * mine
                } else {
                    e * speedup <= mine && mine - e >= 1.0
                }
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, taker)| taker);
        // The owner time a takeover throws away: wasted now if the owner is at
        // fault and had taken over, else if the taker wastes it in turn.
        let wipe = tenure
            .wiped
            .saturating_add(now.saturating_sub(tenure.since));
        let at_stake = if !fault || tenure.took_over { wipe } else { 0 };
        let budget = ticks::from_secs_f64(promised);
        let room = pc.waste.saturating_add(at_stake) <= budget;
        match (taker, room) {
            (Some(t), true) => Some(Why::Taken {
                taker: Some(t),
                charged: fault,
            }),
            _ if paused || overdue => Some(Why::Taken {
                taker: None,
                charged: true,
            }),
            (Some(_), false) if stopped => Some(Why::Taken {
                taker: None,
                charged: true,
            }),
            _ => None,
        }
    }
}
