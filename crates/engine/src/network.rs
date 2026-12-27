//! Route and peer-loss signals for reconnecting discovery and port mapping.

use std::{
    collections::{BTreeSet, HashMap},
    net::{IpAddr, SocketAddr},
    sync::{Weak, atomic::Ordering},
    time::Duration,
};

use seedpipe_wire::Id20;
use tokio::{net::UdpSocket, time};
use tokio_util::sync::CancellationToken;

use crate::{Engine, EngineInner, TorrentCounters};

const ROUTE_CHECK: Duration = Duration::from_secs(5);
/// How often the interface addresses are read (one `getifaddrs` or
/// `GetAdaptersAddresses`).
const ADDRESS_CHECK: Duration = Duration::from_secs(30);
const DHT_SETTLE: Duration = Duration::from_millis(500);
const DHT_MAX_SETTLE: Duration = Duration::from_secs(2);
const DHT_RECHECK: Duration = Duration::from_millis(125);

/// At most one warning in this long: a network that comes and goes must not
/// push everything else out of the few lines that are kept.
const WARN_EVERY: Duration = Duration::from_secs(60);

type Routes = (Option<IpAddr>, Option<IpAddr>);

struct DhtDeadline {
    stable_at: time::Instant,
    limit: time::Instant,
}

#[derive(Default)]
struct DhtSettle {
    routes: Option<Routes>,
    pending: Option<DhtDeadline>,
}

impl DhtSettle {
    fn next_probe(&self, now: time::Instant) -> Option<time::Instant> {
        self.pending.as_ref().map(|pending| {
            (now + DHT_RECHECK)
                .min(pending.stable_at)
                .min(pending.limit)
        })
    }

    fn observe(&mut self, routes: Routes, bulk_loss: bool, now: time::Instant) -> bool {
        let changed = self
            .routes
            .replace(routes)
            .is_some_and(|old| moved(old, routes, here));
        if routes == (None, None) {
            self.pending = None;
            return false;
        }
        if changed || bulk_loss {
            self.pending = Some(DhtDeadline {
                stable_at: now + DHT_SETTLE,
                limit: self
                    .pending
                    .as_ref()
                    .map_or(now + DHT_MAX_SETTLE, |pending| pending.limit),
            });
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| now >= pending.stable_at || now >= pending.limit)
        {
            self.pending = None;
            return true;
        }
        false
    }
}

/// The addresses of this host's interfaces that peers could reach.
type Addresses = BTreeSet<IpAddr>;

/// The interface addresses other hosts could reach us at: not loopback,
/// link-local, multicast or unspecified. `None` when they cannot be read.
fn local_addresses() -> Option<Addresses> {
    use network_interface::{NetworkInterface, NetworkInterfaceConfig};
    let interfaces = NetworkInterface::show()
        .inspect_err(|error| tracing::debug!(%error, "cannot list interface addresses"))
        .ok()?;
    Some(reachable(
        interfaces
            .iter()
            .flat_map(|i| i.addr.iter().map(|a| a.ip())),
    ))
}

fn reachable(ips: impl IntoIterator<Item = IpAddr>) -> Addresses {
    ips.into_iter()
        .filter(|ip| {
            !(ip.is_unspecified() || ip.is_multicast() || seedpipe_discovery::is_local(*ip))
        })
        .collect()
}

/// The address set last seen. A change is reported from the second reading on;
/// an unreadable set is no change.
#[derive(Default)]
struct AddressWatch(Option<Addresses>);

impl AddressWatch {
    fn observe(&mut self, now: Option<Addresses>) -> bool {
        let Some(now) = now else { return false };
        self.0.replace(now.clone()).is_some_and(|old| old != now)
    }
}

/// When the log last had a warning that the network changed.
#[derive(Default)]
struct ChangeLog(Option<time::Instant>);

impl ChangeLog {
    /// Whether a change at `now` is worth a warning: a film `plays`, and loses
    /// its peers. Else it is for the debug log.
    fn warns(&mut self, plays: bool, now: time::Instant) -> bool {
        let warns = plays && self.0.is_none_or(|last| now >= last + WARN_EVERY);
        if warns {
            self.0 = Some(now);
        }
        warns
    }
}

pub(crate) async fn monitor(engine: Weak<EngineInner>, cancel: CancellationToken) {
    let mut interval = time::interval(ROUTE_CHECK);
    interval.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut address_check = time::interval(ADDRESS_CHECK);
    address_check.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut addresses = AddressWatch::default();
    let mut previous = None;
    let mut log = ChangeLog::default();
    let mut losses = LossWatch::default();
    let mut dht = DhtSettle::default();
    loop {
        let next_probe = dht.next_probe(time::Instant::now());
        let regular_poll = tokio::select! {
            () = cancel.cancelled() => return,
            _ = address_check.tick() => {
                // An address came or went without moving the default route (a
                // second interface, a VPN, a renumbered prefix): peers stay, but the
                // swarm should hear the new address.
                // Listing interfaces is a blocking system call (GetAdaptersAddresses
                // can take a while on Windows): keep it off the runtime's workers.
                let now = tokio::task::spawn_blocking(local_addresses).await.ok().flatten();
                if addresses.observe(now) {
                    let Some(inner) = engine.upgrade() else { return };
                    tracing::debug!("local addresses changed");
                    Engine { inner }.reannounce();
                }
                continue;
            }
            _ = interval.tick() => true,
            () = async {
                match next_probe {
                    Some(at) => time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => false,
        };
        let routes = public_routes(tokio::join!(
            route(SocketAddr::from(([1, 1, 1, 1], 53))),
            route(SocketAddr::from((
                [0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111],
                53
            ))),
        ));
        let Some(inner) = engine.upgrade() else {
            return;
        };
        let engine = Engine { inner };
        // The extra samples only settle DHT. Keep peer redial and UPnP on
        // the regular monitor cadence and notify them as soon as it sees a change.
        let bulk_loss = if regular_poll {
            let route_changed = previous
                .replace(routes)
                .is_some_and(|old| moved(old, routes, here));
            let bulk_loss = losses.observe(
                playing_peers(&engine),
                engine.metrics().downloaded_bytes.load(Ordering::Relaxed),
            );
            if route_changed || bulk_loss {
                let trigger = if route_changed { "route" } else { "peer_loss" };
                let (plays, peers) = playing_and_peers(&engine);
                if log.warns(plays, time::Instant::now()) {
                    tracing::warn!(%trigger, dropped_peers = peers, "network changed");
                } else {
                    tracing::debug!(%trigger, dropped_peers = peers, "network changed");
                }
                // Going offline has nobody to tell; coming back does.
                if route_changed && routes != (None, None) {
                    engine.reannounce();
                }
                engine.notify_peers_network_changed();
                losses.peers.clear();
            }
            bulk_loss
        } else {
            false
        };
        if engine.config().dht && dht.observe(routes, bulk_loss, time::Instant::now()) {
            engine.rebootstrap_dht();
        }
    }
}

/// Whether a stream of the torrent plays, rather than being paused.
fn plays(counters: &TorrentCounters) -> bool {
    counters.readers.load(Ordering::Relaxed) > counters.readers_paused.load(Ordering::Relaxed)
}

/// Whether anything plays, and how many peers are connected in all: a network
/// change drops every one of them.
fn playing_and_peers(engine: &Engine) -> (bool, usize) {
    let torrents = engine.list();
    let counters = || torrents.iter().map(|t| t.counters());
    (
        counters().any(plays),
        counters()
            .map(|c| c.peers_open.load(Ordering::Relaxed))
            .sum(),
    )
}

/// The connected peers of each torrent that plays.
fn playing_peers(engine: &Engine) -> HashMap<Id20, usize> {
    let torrents = engine.list();
    let playing = torrents.iter().filter(|t| plays(t.counters()));
    playing
        .map(|t| (t.info_hash(), t.counters().peers.load(Ordering::Relaxed)))
        .collect()
}

/// What the last looks saw, to tell a dead network from a swarm that shrank.
#[derive(Default)]
struct LossWatch {
    /// Peers of each playing torrent at the last look and the one before.
    peers: HashMap<Id20, (usize, usize)>,
    /// Payload bytes that all torrents had received.
    received: u64,
}

impl LossWatch {
    /// Whether a torrent lost most of its `peers` within two looks and nothing has
    /// arrived for any torrent since the last one. Payload from anywhere means
    /// that the network works: a reset would only cost the peers that are left.
    fn observe(&mut self, peers: HashMap<Id20, usize>, received: u64) -> bool {
        let silent = std::mem::replace(&mut self.received, received) == received;
        let mut lost = false;
        let mut current = HashMap::new();
        for (hash, now) in peers {
            let (last, older) = self.peers.get(&hash).copied().unwrap_or((now, now));
            let before = last.max(older);
            // Single-peer flaps use the connector's ordinary redial backoff.
            lost |= before >= 5 && now <= before / 5;
            current.insert(hash, (now, last));
        }
        self.peers = current;
        lost && silent
    }
}

/// The sampled routes to public hosts, with a link-local IPv6 source taken as no
/// route: it reaches no public host, and macOS picks one now and then while a
/// network without IPv6 comes up, which must not cost us the IPv4 peers.
fn public_routes((v4, v6): Routes) -> Routes {
    (
        v4,
        v6.filter(|ip| !matches!(ip, IpAddr::V6(ip) if ip.is_unicast_link_local())),
    )
}

/// Whether the routes really moved. Another IPv6 source in the same /64 is no move
/// while the `old` one is still `here`: a host has several addresses in one network,
/// temporary ones among them, and macOS may switch between two every few seconds.
/// Peers connected from either stay connected.
fn moved(old: Routes, now: Routes, here: impl Fn(IpAddr) -> bool) -> bool {
    old.0 != now.0
        || (old.1 != now.1
            && !matches!((old.1, now.1), (Some(IpAddr::V6(a)), Some(IpAddr::V6(b)))
                if a.segments()[..4] == b.segments()[..4] && here(a.into())))
}

/// Whether this host still has the address.
fn here(ip: IpAddr) -> bool {
    std::net::UdpSocket::bind((ip, 0)).is_ok()
}

pub(crate) async fn route(target: SocketAddr) -> Option<IpAddr> {
    let bind = if target.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(bind).await.ok()?;
    // A UDP connect selects a route and local address without sending a datagram.
    socket.connect(target).await.ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_unspecified()).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dht_waits_for_a_route_to_stabilize_and_restarts_once() {
        let now = time::Instant::now();
        let ms = |n| now + Duration::from_millis(n);
        let ipv4 = (Some([192, 0, 2, 1].into()), None);
        let dual = (ipv4.0, Some(std::net::Ipv6Addr::LOCALHOST.into()));
        let offline = (None, None);
        let mut dht = DhtSettle::default();

        assert!(!dht.observe(dual, false, ms(0)));
        assert!(!dht.observe(offline, true, ms(5000)));
        assert_eq!(dht.next_probe(ms(5000)), None);
        assert!(!dht.observe(ipv4, false, ms(10000)));
        assert_eq!(dht.next_probe(ms(10000)), Some(ms(10125)));
        assert!(!dht.observe(dual, false, ms(10250)));
        assert!(!dht.observe(dual, false, ms(10749)));
        assert!(dht.observe(dual, false, ms(10750)));
        assert_eq!(dht.next_probe(ms(10750)), None);
        assert!(!dht.observe(dual, false, ms(15000)));
    }

    #[test]
    fn a_change_is_a_warning_during_playback_once_a_minute() {
        let start = time::Instant::now();
        let secs = |n| start + Duration::from_secs(n);
        let mut log = ChangeLog::default();
        assert!(!log.warns(false, secs(0)), "nothing plays");
        assert!(log.warns(true, secs(5)));
        assert!(!log.warns(true, secs(10)));
        assert!(!log.warns(true, secs(64)));
        assert!(!log.warns(false, secs(65)));
        assert!(log.warns(true, secs(65)));
    }

    #[test]
    fn a_bulk_loss_counts_only_while_nothing_arrives() {
        let [a, b] = [1, 2].map(|n| Id20::new([n; 20]));
        // Looks 5 s apart: the peers of A and B, the bytes received in all, and
        // whether it is a loss.
        type Looks<'a> = &'a [(usize, usize, u64, bool)];
        let cases: &[(&str, Looks<'_>)] = &[
            (
                "B still receives, and A's loss is old when that ends",
                &[
                    (5, 5, 10, false),
                    (1, 5, 20, false),
                    (1, 5, 30, false),
                    (1, 5, 30, false),
                ],
            ),
            (
                "A's last peer still sends",
                &[(5, 0, 10, false), (1, 0, 20, false), (1, 0, 30, false)],
            ),
            ("nothing arrives", &[(5, 5, 10, false), (1, 5, 10, true)]),
            (
                "the last bytes came just before the loss",
                &[(5, 5, 10, false), (1, 1, 20, false), (1, 1, 20, true)],
            ),
            (
                "few peers, or not most of them",
                &[(4, 10, 10, false), (0, 3, 10, false)],
            ),
        ];
        for (what, looks) in cases {
            let mut watch = LossWatch::default();
            for (i, &(of_a, of_b, received, loss)) in looks.iter().enumerate() {
                let peers = HashMap::from([(a, of_a), (b, of_b)]);
                assert_eq!(watch.observe(peers, received), loss, "{what}, look {i}");
            }
        }
    }

    #[test]
    fn an_address_set_change_is_seen_from_the_second_reading() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap_or_else(|_| panic!("{s}"));
        let lan = reachable(
            [
                "127.0.0.1",
                "::1",
                "169.254.3.4",
                "fe80::1",
                "0.0.0.0",
                "192.168.1.20",
                "2001:db8::20",
            ]
            .map(ip),
        );
        assert_eq!(
            lan,
            Addresses::from([ip("192.168.1.20"), ip("2001:db8::20")])
        );
        let mut watch = AddressWatch::default();
        assert!(
            !watch.observe(Some(lan.clone())),
            "the first reading is no change"
        );
        assert!(!watch.observe(Some(lan.clone())));
        assert!(!watch.observe(None), "unreadable is no change");
        let mut vpn = lan.clone();
        vpn.insert(ip("10.8.0.2"));
        assert!(watch.observe(Some(vpn)));
        assert!(watch.observe(Some(lan)), "and back");
    }

    #[test]
    fn a_link_local_ipv6_source_is_no_route() {
        let ip = |s: &str| Some(s.parse::<IpAddr>().unwrap_or_else(|_| panic!("{s}")));
        let (lan, global) = (ip("192.168.1.20"), ip("2001:db8::20"));
        assert_eq!(
            public_routes((lan, ip("fe80::1"))),
            public_routes((lan, None)),
            "its coming and going is no change"
        );
        assert_eq!(public_routes((None, ip("fe80::1"))), (None, None));
        // Real changes still show.
        assert_eq!(public_routes((lan, global)), (lan, global));
        assert_eq!(public_routes((None, global)), (None, global));
    }

    #[test]
    fn another_address_of_the_same_network_is_no_move() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap_or_else(|_| panic!("{s}"));
        let (wifi, cable) = (Some(ip("192.168.1.20")), Some(ip("192.168.1.21")));
        let [a, b, c] = ["2001:db8:0:1::a", "2001:db8:0:1::b", "2001:db8:0:1::c"].map(ip);
        let elsewhere = ip("2001:db8:0:2::a");
        // What each check finds: the routes, and the addresses the host has. Then
        // how many of them are moves.
        type Checks<'a> = &'a [(Routes, &'a [IpAddr])];
        let cases: &[(&str, Checks<'_>, usize)] = &[
            (
                "macOS switches there and back",
                &[
                    ((wifi, Some(a)), &[a, b]),
                    ((wifi, Some(b)), &[a, b]),
                    ((wifi, Some(a)), &[a, b]),
                ],
                0,
            ),
            (
                "an address unused since the last check expires",
                &[
                    ((wifi, Some(a)), &[a, b]),
                    ((wifi, Some(b)), &[a, b]),
                    ((wifi, Some(b)), &[b]),
                ],
                0,
            ),
            (
                "the address in use is gone, an earlier one is not",
                &[
                    ((wifi, Some(a)), &[a, b]),
                    ((wifi, Some(b)), &[a, b]),
                    ((wifi, Some(c)), &[a, c]),
                ],
                1,
            ),
            (
                "the cable of a network without IPv4 is pulled",
                &[
                    ((None, Some(a)), &[a]),
                    ((None, Some(b)), &[a, b]),
                    ((None, Some(a)), &[a]),
                ],
                1,
            ),
            (
                "Wi-Fi to cable, then Wi-Fi off",
                &[
                    ((wifi, Some(a)), &[a]),
                    ((cable, Some(b)), &[a, b]),
                    ((cable, Some(b)), &[b]),
                ],
                1,
            ),
            (
                "another network, then no IPv6, then IPv6 again, then offline",
                &[
                    ((wifi, Some(a)), &[a]),
                    ((wifi, Some(elsewhere)), &[a, elsewhere]),
                    ((wifi, None), &[a, elsewhere]),
                    ((wifi, Some(a)), &[a, elsewhere]),
                    ((None, None), &[a, elsewhere]),
                ],
                4,
            ),
        ];
        for (what, checks, moves) in cases {
            let seen = checks
                .windows(2)
                .filter(|w| moved(w[0].0, w[1].0, |ip| w[1].1.contains(&ip)))
                .count();
            assert_eq!(seen, *moves, "{what}");
        }
        assert!(here(std::net::Ipv4Addr::LOCALHOST.into()));
        assert!(!here(ip("192.0.2.1")), "no host has this address");
    }

    #[test]
    fn continuous_flaps_do_not_delay_dht_forever_while_a_route_exists() {
        let now = time::Instant::now();
        let ms = |n| now + Duration::from_millis(n);
        let ipv4 = (Some([192, 0, 2, 1].into()), None);
        let dual = (ipv4.0, Some(std::net::Ipv6Addr::LOCALHOST.into()));
        let mut dht = DhtSettle::default();

        assert!(!dht.observe(ipv4, true, now));
        for step in 1..8 {
            let routes = if step % 2 == 0 { ipv4 } else { dual };
            assert!(!dht.observe(routes, false, ms(step * 250)));
        }
        assert!(dht.observe(ipv4, false, ms(2000)));
        assert_eq!(dht.next_probe(ms(2000)), None);
    }
}
