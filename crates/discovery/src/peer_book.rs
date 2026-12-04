use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::SocketAddr,
    time::{Duration, Instant},
};

use crate::valid_peer;

#[derive(Default)]
struct Peer {
    failures: u32,
    retry_at: Option<Instant>,
    last_good: Option<Instant>,
}

/// Bounded set of candidate peers with backoff. When full, a new address replaces the
/// least useful entry that has failed; healthy and never-tried entries are kept.
pub struct PeerBook {
    capacity: usize,
    peers: HashMap<SocketAddr, Peer>,
    banned: HashSet<SocketAddr>,
    ban_order: VecDeque<SocketAddr>,
}

impl PeerBook {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            peers: HashMap::new(),
            banned: HashSet::new(),
            ban_order: VecDeque::new(),
        }
    }

    pub fn add(&mut self, addr: SocketAddr) -> bool {
        let addr = normalize(addr);
        if self.capacity == 0
            || !valid_peer(addr)
            || self.banned.contains(&addr)
            || self.peers.contains_key(&addr)
        {
            return false;
        }
        if self.peers.len() >= self.capacity {
            // Prefer evicting never-good peers with the most failures, then the stalest.
            let victim = self
                .peers
                .iter()
                .filter(|(_, peer)| peer.failures > 0)
                .min_by_key(|(addr, peer)| {
                    (
                        peer.last_good.is_some(),
                        std::cmp::Reverse(peer.failures),
                        peer.last_good,
                        **addr,
                    )
                })
                .map(|(addr, _)| *addr);
            let Some(victim) = victim else {
                return false;
            };
            self.peers.remove(&victim);
        }
        self.peers.insert(addr, Peer::default());
        true
    }

    pub fn record_failure(&mut self, addr: SocketAddr, now: Instant) {
        let addr = normalize(addr);
        if let Some(peer) = self.peers.get_mut(&addr) {
            let seconds = (1 << peer.failures.min(6)).min(60);
            peer.retry_at = Some(now + Duration::from_secs(seconds));
            peer.failures = peer.failures.saturating_add(1);
        }
    }

    pub fn record_success(&mut self, addr: SocketAddr, now: Instant) {
        let addr = normalize(addr);
        if let Some(peer) = self.peers.get_mut(&addr) {
            peer.failures = 0;
            peer.retry_at = None;
            peer.last_good = Some(now);
        }
    }

    /// Drop the peer's good standing (it ranks with untried peers again) but keep
    /// its backoff.
    pub fn forget_good(&mut self, addr: SocketAddr) {
        if let Some(peer) = self.peers.get_mut(&normalize(addr)) {
            peer.last_good = None;
        }
    }

    /// Remove the peer and refuse it later. Bans are bounded by the same capacity, and
    /// only the oldest ban is forgotten when that bound is reached.
    pub fn ban(&mut self, addr: SocketAddr) {
        let addr = normalize(addr);
        self.peers.remove(&addr);
        if !self.banned.insert(addr) {
            return;
        }
        self.ban_order.push_back(addr);
        while self.ban_order.len() > self.capacity.max(1) {
            if let Some(oldest) = self.ban_order.pop_front() {
                self.banned.remove(&oldest);
            }
        }
    }

    /// Make every known peer dialable now (a stream is starving: try them all).
    pub fn reset_backoff(&mut self) {
        for peer in self.peers.values_mut() {
            peer.retry_at = None;
        }
    }

    /// Whether `addr` is in the book and has neither answered nor failed yet.
    pub fn untried(&self, addr: SocketAddr) -> bool {
        self.peers
            .get(&normalize(addr))
            .is_some_and(|peer| peer.failures == 0 && peer.last_good.is_none())
    }

    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    pub fn candidates(&self, now: Instant) -> Vec<SocketAddr> {
        let mut peers: Vec<_> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.retry_at.is_none_or(|retry| retry <= now))
            .collect();
        // Live before untried before failed: a peer that missed a short first try
        // waits behind fresh addresses instead of taking their slots on address order.
        peers.sort_unstable_by_key(|(addr, peer)| {
            (std::cmp::Reverse(peer.last_good), peer.failures, **addr)
        });
        peers.into_iter().map(|(addr, _)| *addr).collect()
    }
}

fn normalize(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V6(v6) => v6
            .ip()
            .to_ipv4_mapped()
            .map_or(addr, |ip| (ip, v6.port()).into()),
        SocketAddr::V4(_) => addr,
    }
}
