//! Peers banned for bad data (DESIGN §7), per torrent and kept while asleep.
//!
//! A peer we dialled is known by its listen address, so its ban is keyed by
//! `ip:port` and honest peers on the same IP (one host running several
//! clients, a NAT, loopback seeders in tests) stay welcome. A malicious peer can
//! come back from another listen port, so once [`MAX_PORTS`] ports of one IP
//! have been banned the whole IP is. A peer that connected to us is known only
//! by an ephemeral port that says nothing about its next connection, so its
//! ban covers the IP at once.
//!
//! Memory: at most [`MAX_PORTS`] ports per IP before they fold into one IP
//! entry; every entry needs a peer caught sending bad data.

use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
};

use smallvec::SmallVec;

/// Ports of one IP banned before the whole IP is.
pub(crate) const MAX_PORTS: usize = 3;

/// Who to ban for a peer at `addr`: its listen address if we dialled it,
/// else the whole IP (port 0).
pub(crate) fn offender(addr: SocketAddr, outbound: bool) -> SocketAddr {
    if outbound {
        addr
    } else {
        SocketAddr::new(addr.ip(), 0)
    }
}

#[derive(Debug, Default)]
pub struct BanList {
    /// Banned IPs: every port, inbound and outbound.
    ips: HashSet<IpAddr>,
    /// Banned listen addresses of IPs not banned whole.
    ports: HashMap<IpAddr, SmallVec<[u16; MAX_PORTS]>>,
}

impl BanList {
    /// Ban `who` (from [`offender`]: port 0 bans the IP). Returns whether this
    /// changed anything.
    pub(crate) fn ban(&mut self, who: SocketAddr) -> bool {
        let ip = who.ip().to_canonical();
        if self.ips.contains(&ip) {
            return false;
        }
        if who.port() != 0 {
            let ports = self.ports.entry(ip).or_default();
            if ports.contains(&who.port()) {
                return false;
            }
            ports.push(who.port());
            if ports.len() < MAX_PORTS {
                return true;
            }
        }
        self.ports.remove(&ip);
        self.ips.insert(ip);
        true
    }

    /// Whether a connection with the peer at `addr` is refused: a dial to it
    /// (`outbound`), or a connection it opened to us.
    pub fn refuses(&self, addr: SocketAddr, outbound: bool) -> bool {
        let ip = addr.ip().to_canonical();
        self.ips.contains(&ip)
            || (outbound
                && self
                    .ports
                    .get(&ip)
                    .is_some_and(|ports| ports.contains(&addr.port())))
    }

    /// Banned entries: whole IPs plus single listen addresses.
    pub fn len(&self) -> usize {
        self.ips.len() + self.ports.values().map(SmallVec::len).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ip: u8, port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, ip], port))
    }

    #[test]
    fn a_dialled_peer_is_banned_alone() {
        let mut b = BanList::default();
        assert!(b.ban(offender(at(1, 6881), true)));
        assert!(!b.ban(offender(at(1, 6881), true)), "already banned");
        assert!(b.refuses(at(1, 6881), true));
        assert!(
            !b.refuses(at(1, 6882), true),
            "another client on the same IP"
        );
        assert!(
            !b.refuses(at(1, 50_000), false),
            "an inbound peer from that IP may be anyone"
        );
        assert!(!b.refuses(at(2, 6881), true));
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn an_inbound_peer_bans_its_ip() {
        let mut b = BanList::default();
        assert!(b.ban(offender(at(1, 50_000), false)));
        assert!(b.refuses(at(1, 50_001), false), "back from a new port");
        assert!(b.refuses(at(1, 6881), true));
        assert!(!b.ban(offender(at(1, 6881), true)), "covered by the IP ban");
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn enough_bad_ports_ban_the_ip() {
        let mut b = BanList::default();
        for port in 1..MAX_PORTS as u16 {
            assert!(b.ban(at(1, port)));
            assert!(!b.refuses(at(1, 9999), true), "{port} ports so far");
        }
        assert_eq!(b.len(), MAX_PORTS - 1);
        assert!(b.ban(at(1, MAX_PORTS as u16)));
        assert!(b.refuses(at(1, 9999), true) && b.refuses(at(1, 9999), false));
        assert_eq!(b.len(), 1, "the ports fold into the IP");
        assert!(!b.refuses(at(2, 1), true));
    }

    #[test]
    fn mapped_v4_is_the_same_ip() {
        let mut b = BanList::default();
        b.ban(offender(at(1, 1), false));
        let mapped = SocketAddr::new(
            IpAddr::V6(std::net::Ipv4Addr::new(127, 0, 0, 1).to_ipv6_mapped()),
            2,
        );
        assert!(b.refuses(mapped, false));
    }
}
