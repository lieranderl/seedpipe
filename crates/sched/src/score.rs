//! Peer scores for making room: when the engine drops peers (its target shrank,
//! or a fresh connection waits for a slot), the ones worth least go first.
//! Useless peers ([`crate::peer::Peer::useless`]) rank below every useful one;
//! within each group, a peer that holds the next piece a Paused reader lacks
//! ranks above one that does not (so a paused player keeps the peers that can
//! serve its resume), then the peer that has shown the lowest rate goes first.

use seedpipe_types::Tick;
use smallvec::SmallVec;

use crate::Scheduler;
use crate::api::{Command, DropReason};
use crate::reader::RState;

impl Scheduler {
    /// Connected peers a fresh connection would likely beat: connected for
    /// `replace_after` and choking us all that time, snubbed, or holding nothing
    /// we lack. None while we lack nothing (no peer could do better).
    pub fn replaceable(&self, now: Tick) -> usize {
        if !self.lacking() {
            return 0;
        }
        let now = now.max(self.now);
        self.peers
            .iter()
            .flatten()
            .filter(|p| p.useless(&self.cfg, now, self.peer_has_wanted_piece(p)))
            .count()
    }

    /// Disconnect up to `n` of the lowest-scoring peers with
    /// [`DropReason::Replaced`] (only useless ones if `only_useless`). Their
    /// requests are reopened for the others. Returns how many were dropped.
    pub fn drop_worst_peers(
        &mut self,
        n: usize,
        only_useless: bool,
        now: Tick,
        out: &mut Vec<Command>,
    ) -> usize {
        if n == 0 || (only_useless && !self.lacking()) {
            return 0;
        }
        let now = now.max(self.now);
        let next = self.paused_next();
        // (useful, holds a paused reader's next piece, rate shown, blocks
        // delivered, slot): ascending = worst first.
        let mut ranked: Vec<(bool, bool, f64, u64, usize)> = self
            .peers
            .iter()
            .enumerate()
            .filter_map(|(s, p)| {
                let p = p.as_ref()?;
                let useful = !p.useless(&self.cfg, now, self.peer_has_wanted_piece(p));
                let serves = next.iter().any(|&piece| p.holds(piece));
                (!only_useless || !useful)
                    .then(|| (useful, serves, p.cap_rate(now), p.blocks_recv, s))
            })
            .collect();
        ranked.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.total_cmp(&b.2))
                .then(a.3.cmp(&b.3))
                .then(a.4.cmp(&b.4))
        });
        let mut dropped = 0;
        for &(.., s) in ranked.iter().take(n) {
            let Some(slot) = self.peers[s].as_ref().map(|p| p.slot) else {
                continue;
            };
            out.push(Command::Disconnect {
                peer: slot,
                why: DropReason::Replaced,
            });
            self.remove_peer(s);
            dropped += 1;
        }
        dropped
    }

    /// The first piece each Paused reader lacks from its position to the end of
    /// its file: what it asks for first when it resumes.
    fn paused_next(&self) -> SmallVec<[usize; 2]> {
        self.readers
            .iter()
            .filter(|r| r.st == RState::Paused)
            .filter_map(|r| {
                let span = self.lay.pieces_in(r.pos, r.span.end);
                (span.start as usize..span.end as usize).find(|&p| !self.pver.get(p))
            })
            .collect()
    }

    /// Some piece is not verified in memory.
    fn lacking(&self) -> bool {
        self.pver.count_ones() < self.lay.num_pieces
    }
}
