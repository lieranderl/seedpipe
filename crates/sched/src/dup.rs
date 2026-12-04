//! Block-level duplication (§8): late critical/urgent blocks get a copy from the
//! next-best holder, critical pieces with few missing blocks go to endgame, and a
//! reader stalled over 1 s widens duplication to all holders. Every duplicate is paid
//! for by a token bucket refilled at 5% of the trailing download rate (I8). The first
//! copy wins via the store's claim CAS; the others are cancelled on arrival.

use seedpipe_types::{BLOCK_LEN, BlockKey, Gen, SlabBudget, Tick, ticks};

use crate::api::Command;
use crate::peer::ReqState;
use crate::piece::{MAX_OPEN, PState};
use crate::reader::CRIT;
use crate::{NEVER, Scheduler};

/// Duplicate traffic budget.
#[derive(Clone, Debug)]
pub(crate) struct TokenBucket {
    pub tokens: f64,
    last: Tick,
    /// Burst plus everything ever refilled: total duplicate bytes may not exceed it (I8).
    pub allowance: f64,
}

impl TokenBucket {
    pub fn new(burst: f64) -> Self {
        Self {
            tokens: burst,
            last: 0,
            allowance: burst,
        }
    }

    pub fn refill(&mut self, now: Tick, rate: f64, frac: f64, burst: f64) {
        if now > self.last {
            let dt = ticks::as_secs_f64(now - self.last);
            let add = (rate * frac * dt).min((burst - self.tokens).max(0.0));
            self.tokens += add;
            self.allowance += add;
            self.last = now;
        }
    }

    pub fn take(&mut self, n: u64) -> bool {
        if self.tokens >= n as f64 {
            self.tokens -= n as f64;
            true
        } else {
            false
        }
    }

    /// Time until `n` tokens are available (at least 10 ms, at most 1 s so a stalled
    /// torrent re-checks).
    pub fn wait(&self, n: u64, rate: f64, frac: f64) -> Tick {
        let need = (n as f64 - self.tokens).max(0.0);
        let per_sec = rate * frac;
        let t = if per_sec > 0.0 {
            ticks::from_secs_f64(need / per_sec)
        } else {
            ticks::secs(1)
        };
        t.clamp(ticks::ms(10), ticks::secs(1))
    }
}

impl Scheduler {
    /// The rate the duplicate budget is a fraction of: the download rate, but at
    /// least the deadline floor while a reader is stalled. During a stall the
    /// download rate collapses, exactly when duplicates are needed most.
    fn dup_rate(&self, now: Tick) -> f64 {
        let rate = self.rate_dl.get(now);
        if self.readers.iter().any(|r| r.active() && r.ladder >= 1) {
            rate.max(self.cfg.min_rate as f64)
        } else {
            rate
        }
    }

    pub(crate) fn refill_bucket(&mut self, now: Tick) {
        let rate = self.dup_rate(now);
        self.bucket.refill(
            now,
            rate,
            self.cfg.dup_budget_fraction,
            self.cfg.dup_burst_bytes as f64,
        );
    }

    /// Extra copies allowed for a late block (more for the first 4 blocks after a seek).
    fn dup_limit(&self, key: BlockKey) -> u8 {
        let off = self.lay.offset(self.lay.gblock(key));
        let after_seek = self
            .readers
            .iter()
            .filter(|r| r.active())
            .any(|r| off >= r.seek_pos && off < r.seek_pos + 4 * BLOCK_LEN as u64);
        1 + if after_seek {
            self.cfg.dup_max_copies_after_seek
        } else {
            self.cfg.dup_max_copies
        }
    }

    /// Best eligible holder for one more copy of `key`: unchoked, not snubbed, holds the
    /// piece, has no entry for the block, has room within depth + overshoot (and the
    /// peer's advertised request queue). Lowest eta.
    pub(crate) fn pick_holder(
        &self,
        key: BlockKey,
        generation: Gen,
        critical: bool,
        now: Tick,
    ) -> Option<usize> {
        let p = key.piece.usize();
        let unknown = 2 * self.median_lat;
        let mut best: Option<(Tick, usize)> = None;
        for (s, pr) in self.peers.iter().enumerate() {
            let Some(pr) = pr else { continue };
            if pr.choked || pr.snubbed || !pr.holds(p) {
                continue;
            }
            let cap =
                (pr.depth(&self.cfg, now) + self.cfg.critical_overshoot_blocks).min(pr.reqq as u32);
            if pr.live >= cap {
                continue;
            }
            if critical && !pr.sampled() && pr.crit_live >= self.cfg.unknown_peer_critical {
                continue;
            }
            if pr.has_entry(key, generation) || self.solo_blocked(s, p) {
                continue;
            }
            let eta = pr.eta(now, 0).unwrap_or(unknown + pr.crit_live as Tick);
            if best.is_none_or(|(b, _)| eta < b) {
                best = Some((eta, s));
            }
        }
        best.map(|(_, s)| s)
    }

    /// Whether any holder of piece `p` has room for a critical copy (ignoring
    /// per-block entries): the capacity half of `pick_holder`.
    fn any_room(&self, p: usize, now: Tick) -> bool {
        self.peers.iter().flatten().any(|pr| {
            !pr.choked
                && !pr.snubbed
                && pr.holds(p)
                && pr.live
                    < (pr.depth(&self.cfg, now) + self.cfg.critical_overshoot_blocks)
                        .min(pr.reqq as u32)
                && (pr.sampled() || pr.crit_live < self.cfg.unknown_peer_critical)
        })
    }

    /// Add one duplicate of `key` if tokens and a holder allow. Returns:
    /// Some(true) sent, Some(false) no holder, None no tokens.
    fn add_copy(
        &mut self,
        key: BlockKey,
        critical: bool,
        now: Tick,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) -> Option<bool> {
        let generation = self.pieces[key.piece.usize()].generation;
        let len = self.block_len(key) as u64;
        if self.bucket.tokens < len as f64 {
            return None;
        }
        let Some(s) = self.pick_holder(key, generation, critical, now) else {
            return Some(false);
        };
        if !self.bucket.take(len) {
            return None;
        }
        let g = self.lay.gblock(key);
        Some(self.emit_request(s, g, critical, true, now, budget, out))
    }

    fn block_open_copies(&self, key: BlockKey) -> Option<u8> {
        let pc = self.pieces.get(key.piece.usize())?;
        self.aux
            .get(pc.aux)?
            .blocks
            .get(key.block as usize)
            .map(|b| b.open)
    }

    /// Late-request duplicates collected by the timers.
    pub(crate) fn run_late_dups(
        &mut self,
        now: Tick,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        if self.scratch_late.is_empty() {
            return;
        }
        self.refill_bucket(now);
        let late = std::mem::take(&mut self.scratch_late);
        for &(s, key, generation) in &late {
            let p = key.piece.usize();
            let g = self.lay.gblock(key);
            let pc = &self.pieces[p];
            if pc.generation != generation || pc.st != PState::Partial || self.have.get(g) {
                continue;
            }
            if !self
                .readers
                .iter()
                .any(|r| r.active() && r.wants_urgent(p as u32))
            {
                continue;
            }
            let critical = self
                .readers
                .iter()
                .any(|r| r.active() && r.ranges[CRIT].contains(&(p as u32)));
            let open = self.block_open_copies(key).unwrap_or(0);
            if open >= self.dup_limit(key).min(MAX_OPEN) {
                continue;
            }
            let sent = self.add_copy(key, critical, now, budget, out);
            if sent != Some(true) {
                // Out of tokens: look again when the bucket has refilled. No holder
                // with room: look again in about a round trip (the timer that fired
                // has already disarmed this entry, so without this it never would).
                let wait = match sent {
                    None => self.bucket.wait(
                        self.block_len(key) as u64,
                        self.dup_rate(now),
                        self.cfg.dup_budget_fraction,
                    ),
                    _ => self.median_lat.max(ticks::ms(100)),
                };
                if let Some(Some(pr)) = self.peers.get_mut(s as usize)
                    && let Some(e) = pr
                        .reqs
                        .iter_mut()
                        .find(|e| e.key == key && e.generation == generation)
                    && e.state == ReqState::Live
                {
                    e.dup_at = now + wait;
                    pr.next_due = pr.next_due.min(e.dup_at);
                }
            }
        }
        self.scratch_late = late;
        self.scratch_late.clear();
    }

    /// Endgame and stall-widened duplicates for critical pieces. With `wide_only`,
    /// only the pieces stalled readers wait on (run before the critical push, so the
    /// piece the player is blocked on gets first claim on free depth).
    pub(crate) fn dup_pass(
        &mut self,
        now: Tick,
        wide_only: bool,
        budget: &mut dyn SlabBudget,
        out: &mut Vec<Command>,
    ) {
        self.refill_bucket(now);
        if self.bucket.tokens < BLOCK_LEN as f64 {
            return;
        }
        for ri in 0..self.readers.len() {
            let r = &self.readers[ri];
            if !r.active() {
                continue;
            }
            let crit = r.ranges[CRIT].clone();
            let widened = if r.ladder >= 1 {
                r.waiting.map(|(p, _)| p.0)
            } else {
                None
            };
            for p in crit {
                let pc = &self.pieces[p as usize];
                if pc.st != PState::Partial {
                    continue;
                }
                let missing = pc.nblocks - pc.nrecv;
                let wide = widened == Some(p);
                if !wide && (wide_only || missing > self.cfg.endgame_missing_blocks) {
                    continue;
                }
                let blocks = self.lay.blocks_of(p as usize, pc.nblocks);
                // The pre-pass only adds copies once every block of the waited
                // piece has a first request: unrequested blocks get first claim
                // on free depth (push_critical); the later pass adds the copies.
                if wide_only
                    && blocks
                        .clone()
                        .any(|g| !self.have.get(g) && !self.req.get(g))
                {
                    continue;
                }
                // Start with one backup. Late requests may get more copies via
                // their timers, and a stalled reader can use every holder.
                let target = if wide { MAX_OPEN } else { 2 };
                let mut b = blocks.start;
                'blocks: while let Some(g) = self.have.first_zero_in(b..blocks.end) {
                    b = g + 1;
                    let key = self.lay.key(g);
                    loop {
                        let open = self.block_open_copies(key).unwrap_or(0);
                        // Unrequested blocks belong to the critical push, not here.
                        if open == 0 || open >= target {
                            break;
                        }
                        match self.add_copy(key, true, now, budget, out) {
                            Some(true) => {}
                            // No holder for this block. If some holder still has
                            // room, the next missing block may use it (entries are
                            // per block); if none has, stop this piece.
                            Some(false) => {
                                if !self.any_room(p as usize, now) {
                                    break 'blocks;
                                }
                                break;
                            }
                            None => return,
                        }
                    }
                }
            }
        }
    }

    /// Earliest pending duplicate check of a peer's live requests.
    #[allow(dead_code)]
    pub(crate) fn earliest_dup(&self) -> Tick {
        self.peers
            .iter()
            .flatten()
            .flat_map(|p| p.reqs.iter())
            .filter(|e| e.state == ReqState::Live)
            .map(|e| e.dup_at)
            .min()
            .unwrap_or(NEVER)
    }
}
