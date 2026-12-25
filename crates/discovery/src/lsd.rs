//! Local service discovery (BEP 14): torrents announce their info hash and
//! peer port by multicast on the LAN, and peers of the same torrent there
//! answer the same way. One socket serves every torrent; when the network
//! interfaces change, another one, on those there are then, replaces it.

use std::{
    collections::{BTreeSet, HashMap},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6},
    str::FromStr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::{
    StreamExt,
    stream::{self, BoxStream},
};
use librqbit_dualstack_sockets::{MulticastOpts, MulticastUdpSocket};
use network_interface::{NetworkInterface, NetworkInterfaceConfig};
use seedpipe_wire::Id20;
use tokio::{
    sync::{Notify, broadcast, watch},
    task::JoinHandle,
};

use crate::{PeerSource, SourceCtx};

const PORT: u16 = 6771;
const GROUP_V4: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 192, 152, 143), PORT);
const GROUP_V6: SocketAddrV6 = SocketAddrV6::new(
    Ipv6Addr::new(0xff15, 0, 0, 0, 0, 0, 0xefc0, 0x988f),
    PORT,
    0,
    0,
);
/// How often a torrent that is looking for peers announces itself. BEP 14
/// allows one a minute; libtorrent uses five.
const INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Announces received but not yet read by every torrent's stream; a slow one
/// skips the oldest (more arrive at the next interval).
const BACKLOG: usize = 64;
/// Torrents whose last announce time is remembered (to keep restarted streams
/// from announcing again within [`INTERVAL`]); older entries are pruned.
const REMEMBERED: usize = 256;

/// The interfaces' addresses, each with its interface's index.
type Addresses = BTreeSet<(u32, IpAddr)>;

fn addresses(interfaces: &[NetworkInterface]) -> Addresses {
    interfaces
        .iter()
        .flat_map(|nic| nic.addr.iter().map(|addr| (nic.index, addr.ip())))
        .collect()
}

/// A socket in the LSD groups of the interfaces there were when it was made
/// (it hears and announces on no other), and what was announced on it: a new
/// socket announces every torrent afresh.
struct Joined {
    socket: MulticastUdpSocket,
    interfaces: Addresses,
    announced: Mutex<HashMap<Id20, Instant>>,
}

impl Joined {
    /// Join the LSD groups on every LAN interface (IPv6 where it works, else
    /// IPv4 only).
    async fn join() -> librqbit_dualstack_sockets::Result<Self> {
        let socket = match MulticastUdpSocket::new(
            (Ipv6Addr::UNSPECIFIED, PORT).into(),
            GROUP_V4,
            GROUP_V6,
            None,
            None,
        )
        .await
        {
            Ok(socket) => socket,
            Err(error) => {
                tracing::debug!(%error, "no IPv6 LSD socket; using IPv4");
                MulticastUdpSocket::new(
                    (Ipv4Addr::UNSPECIFIED, PORT).into(),
                    GROUP_V4,
                    GROUP_V6,
                    None,
                    None,
                )
                .await?
            }
        };
        Ok(Self {
            interfaces: addresses(socket.nics()),
            socket,
            announced: Mutex::default(),
        })
    }

    /// The groups joined on the interfaces there are now, or `None` to keep
    /// this socket: they are the same, or joining failed (the next change
    /// tries again).
    async fn rejoin(&self) -> Option<Self> {
        // Listing interfaces is a blocking system call.
        let now = tokio::task::spawn_blocking(NetworkInterface::show)
            .await
            .ok()?
            .inspect_err(|error| tracing::debug!(%error, "cannot list interfaces for LSD"))
            .ok()?;
        if addresses(&now) == self.interfaces {
            return None;
        }
        Self::join()
            .await
            .inspect_err(|error| tracing::debug!(%error, "LSD not moved to the new interfaces"))
            .ok()
    }

    /// Announce `info_hash` unless that was done less than [`INTERVAL`] ago.
    async fn announce(&self, port: u16, info_hash: Id20, cookie: &str) {
        if !due(&self.announced, info_hash, Instant::now()) {
            return;
        }
        self.socket
            .try_send_mcast_everywhere(&|opts: &MulticastOpts| {
                Some(message(opts.mcast_addr(), port, info_hash, cookie))
            })
            .await;
    }
}

/// Peers on the LAN, from BEP 14 announces. Never used for private torrents.
pub struct LsdSource {
    joined: watch::Receiver<Arc<Joined>>,
    /// Tells the reader that the interfaces may have changed.
    changed: Arc<Notify>,
    found: broadcast::Sender<(Id20, SocketAddr)>,
    /// Ours, to skip our own announces when multicast loops back.
    cookie: String,
    reader: JoinHandle<()>,
}

impl Drop for LsdSource {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl LsdSource {
    /// Join the LSD groups on every LAN interface (IPv6 where it works, else
    /// IPv4 only). `cookie` should be unique to this process.
    pub async fn bind(cookie: String) -> librqbit_dualstack_sockets::Result<Self> {
        Ok(Self::on(Joined::join().await?, cookie))
    }

    fn on(joined: Joined, cookie: String) -> Self {
        let (sender, joined) = watch::channel(Arc::new(joined));
        let changed = Arc::new(Notify::new());
        let (found, _) = broadcast::channel(BACKLOG);
        let reader = tokio::spawn(read(sender, changed.clone(), found.clone(), cookie.clone()));
        Self {
            joined,
            changed,
            found,
            cookie,
            reader,
        }
    }
}

/// Whether `info_hash` is due an announce at `now`; marks it announced if so.
fn due(announced: &Mutex<HashMap<Id20, Instant>>, info_hash: Id20, now: Instant) -> bool {
    let mut announced = announced
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if announced
        .get(&info_hash)
        .is_some_and(|at| now.duration_since(*at) < INTERVAL)
    {
        return false;
    }
    if announced.len() >= REMEMBERED {
        announced.retain(|_, at| now.duration_since(*at) < INTERVAL);
    }
    if announced.len() < REMEMBERED {
        announced.insert(info_hash, now);
    }
    true
}

/// Hear announces, and move to another socket when the interfaces `changed`.
async fn read(
    joined: watch::Sender<Arc<Joined>>,
    changed: Arc<Notify>,
    found: broadcast::Sender<(Id20, SocketAddr)>,
    cookie: String,
) {
    let mut buf = [0; 1500];
    let mut current = joined.borrow().clone();
    loop {
        let received = tokio::select! {
            received = current.socket.recv_from(&mut buf) => received,
            () = changed.notified() => {
                if let Some(next) = current.rejoin().await {
                    tracing::debug!("interfaces changed: LSD joined again");
                    current = Arc::new(next);
                    joined.send_replace(current.clone());
                }
                continue;
            }
        };
        match received {
            Ok((n, from)) => {
                for peer in parse(&buf[..n], from, &cookie) {
                    let _ = found.send(peer);
                }
            }
            // ICMP errors and the like: the socket still works.
            Err(error) => {
                tracing::debug!(%error, "LSD receive failed");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

/// The torrents and peer address a `BT-SEARCH` datagram from `from`
/// announces, unless it is ours (`cookie`) or malformed.
fn parse(datagram: &[u8], from: SocketAddr, cookie: &str) -> Vec<(Id20, SocketAddr)> {
    let Ok(text) = std::str::from_utf8(datagram) else {
        return Vec::new();
    };
    let mut lines = text.split("\r\n");
    if lines.next() != Some("BT-SEARCH * HTTP/1.1") {
        return Vec::new();
    }
    let mut port = None;
    let mut hashes = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("port") {
            port = value.parse::<u16>().ok().filter(|&p| p != 0);
        } else if name.eq_ignore_ascii_case("infohash") {
            if let Some(hash) = (value.len() == 40)
                .then(|| Id20::from_str(value).ok())
                .flatten()
            {
                hashes.push(hash);
            }
        } else if name.eq_ignore_ascii_case("cookie") && value == cookie {
            return Vec::new();
        }
    }
    let Some(port) = port else {
        return Vec::new();
    };
    // `from` with the announced port keeps a link-local sender's scope id,
    // without which an fe80:: peer cannot be dialed.
    let mut peer = from;
    peer.set_port(port);
    hashes.into_iter().map(|hash| (hash, peer)).collect()
}

fn message(group: SocketAddr, port: u16, info_hash: Id20, cookie: &str) -> String {
    format!(
        "BT-SEARCH * HTTP/1.1\r\nHost: {group}\r\nPort: {port}\r\nInfohash: {}\r\ncookie: {cookie}\r\n\r\n\r\n",
        info_hash.as_string()
    )
}

impl PeerSource for LsdSource {
    fn origin(&self) -> crate::Origin {
        crate::Origin::Lsd
    }

    /// LAN peers that announce `info_hash`; while the stream lives it announces
    /// ours every [`INTERVAL`] and when the interfaces change (not at all
    /// without a listening port).
    fn start(&self, info_hash: Id20, context: SourceCtx) -> BoxStream<'static, SocketAddr> {
        let found = self.found.subscribe();
        let announcing = (context.port != 0).then(|| {
            let mut joined = self.joined.clone();
            let cookie = self.cookie.clone();
            async move {
                loop {
                    let current = joined.borrow_and_update().clone();
                    current.announce(context.port, info_hash, &cookie).await;
                    drop(current);
                    tokio::select! {
                        () = tokio::time::sleep(INTERVAL) => {}
                        moved = joined.changed() => if moved.is_err() { return },
                    }
                }
            }
        });
        let announcing = stream::iter(announcing)
            .then(|task| task)
            .filter_map(|()| async { None::<SocketAddr> });
        let peers = stream::unfold(found, move |mut found| async move {
            loop {
                match found.recv().await {
                    Ok((hash, peer)) if hash == info_hash => return Some((peer, found)),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        });
        stream::select(peers, announcing).boxed()
    }

    /// Join the groups on the interfaces there are now, if those are others,
    /// and announce every torrent there. One that came up after the socket was
    /// made would otherwise never be heard.
    fn network_changed(&self) {
        self.changed.notify_one();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn hash(n: u8) -> Id20 {
        Id20::new([n; 20])
    }

    #[test]
    fn announces_parse_into_peers_and_skip_our_own() {
        let from: SocketAddr = "192.168.1.7:6771".parse().unwrap();
        let text = message(GROUP_V4.into(), 51413, hash(0xab), "theirs");
        assert!(text.starts_with("BT-SEARCH * HTTP/1.1\r\nHost: 239.192.152.143:6771\r\n"));
        assert_eq!(
            parse(text.as_bytes(), from, "ours"),
            [(hash(0xab), "192.168.1.7:51413".parse().unwrap())]
        );
        assert!(parse(text.as_bytes(), from, "theirs").is_empty(), "our own");
        let two = "BT-SEARCH * HTTP/1.1\r\nhost: x\r\nport: 7000\r\ninfohash: \
            0101010101010101010101010101010101010101\r\nInfohash: 0202020202020202020202020202020202020202\r\n\r\n\r\n";
        assert_eq!(parse(two.as_bytes(), from, "ours").len(), 2);
        let no_port =
            "BT-SEARCH * HTTP/1.1\r\nInfohash: 0101010101010101010101010101010101010101\r\n\r\n";
        assert!(parse(no_port.as_bytes(), from, "ours").is_empty());
        let base32 =
            "BT-SEARCH * HTTP/1.1\r\nPort: 1\r\nInfohash: AEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIB\r\n\r\n";
        assert!(parse(base32.as_bytes(), from, "ours").is_empty());
        assert!(parse(b"M-SEARCH * HTTP/1.1\r\n\r\n", from, "ours").is_empty());
    }

    #[test]
    fn a_link_local_sender_keeps_its_scope() {
        let from = SocketAddr::V6(std::net::SocketAddrV6::new(
            "fe80::1".parse().unwrap(),
            6771,
            0,
            3,
        ));
        let text = message(GROUP_V4.into(), 51413, hash(0xab), "theirs");
        let peers = parse(text.as_bytes(), from, "ours");
        match peers[0].1 {
            SocketAddr::V6(peer) => assert_eq!((peer.port(), peer.scope_id()), (51413, 3)),
            SocketAddr::V4(_) => panic!("an IPv6 peer"),
        }
    }

    #[test]
    fn a_torrent_announces_at_most_once_an_interval() {
        let announced = Mutex::default();
        let now = Instant::now();
        assert!(due(&announced, hash(1), now));
        assert!(!due(&announced, hash(1), now + Duration::from_secs(60)));
        assert!(due(&announced, hash(2), now), "per torrent");
        assert!(due(&announced, hash(1), now + INTERVAL));
        for n in 0..=255 {
            due(&announced, hash(n), now + INTERVAL * 3);
        }
        assert!(announced.lock().unwrap().len() <= REMEMBERED);
    }

    /// Wait until `hash` was announced on `joined`.
    async fn announced(joined: &Joined, hash: Id20) {
        let done = async {
            while !joined.announced.lock().unwrap().contains_key(&hash) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), done)
            .await
            .unwrap();
    }

    /// Interfaces that came up after the socket was made are joined, and a
    /// torrent already looking for peers is announced there at once, not at its
    /// next interval. The same interfaces keep the socket.
    #[tokio::test]
    async fn changed_interfaces_are_joined_and_announced_on() {
        let mut joined = Joined::join().await.unwrap();
        // As if it was made before any interface was up.
        joined.interfaces.clear();
        let source = LsdSource::on(joined, "ours".to_owned());
        let mut sockets = source.joined.clone();
        let context = SourceCtx {
            peer_id: hash(1),
            port: 6881,
            stats: None,
        };
        let stream = tokio::spawn(source.start(hash(7), context).for_each(|_| async {}));
        let first = sockets.borrow_and_update().clone();
        announced(&first, hash(7)).await;

        source.network_changed();
        tokio::time::timeout(Duration::from_secs(5), sockets.changed())
            .await
            .unwrap()
            .unwrap();
        let moved = sockets.borrow_and_update().clone();
        assert!(!Arc::ptr_eq(&first, &moved));
        assert!(!moved.interfaces.is_empty());
        announced(&moved, hash(7)).await;

        source.network_changed();
        let again = tokio::time::timeout(Duration::from_millis(500), sockets.changed()).await;
        assert!(again.is_err(), "nothing changed, so nothing to join");
        stream.abort();
    }
}
