//! `serve --mdns` (the `mdns` feature, off by default; Unix only): a minimal
//! multicast DNS responder (RFC 6762) that advertises the daemon as a DNS-SD
//! `_http._tcp` service (RFC 6763), so a phone or a TV app can find it on the
//! LAN without an address.
//!
//! It answers questions for four names only: the service type list, the
//! `_http._tcp.local` instance pointer, the instance's SRV and TXT records,
//! and the host's `<hostname>.local` address (one IPv4 address, the one the
//! pairing QR code shows). It shares UDP port 5353 with the operating
//! system's responder (mDNSResponder, Avahi), announces itself twice at start
//! and says goodbye at exit. It does not probe for name conflicts: the
//! instance name carries the host name, and the host's address record is
//! sent without the cache-flush bit, and left out of the goodbye, so it
//! cannot evict the system's own.
//!
//! It answers only queries from the advertised address's own subnet
//! (RFC 6762 §11), so a host off the link cannot use it as a reflector or
//! make it multicast, and it multicasts a record at most once a second
//! (§6).

use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    time::{Duration, Instant},
};

const PORT: u16 = 5353;
const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
/// RFC 6762 §10: 120 s for records naming a host, 75 min for the others.
const HOST_TTL: u32 = 120;
const OTHER_TTL: u32 = 4_500;
/// RFC 6762 §6.7: at most 10 s in answers to one-shot (legacy) queries.
const LEGACY_TTL: u32 = 10;

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_SRV: u16 = 33;
const TYPE_ANY: u16 = 255;
const CLASS_IN: u16 = 1;
/// The cache-flush bit (RFC 6762 §10.2) on records only this host owns.
const CACHE_FLUSH: u16 = 0x8000;

const SERVICES: &str = "_services._dns-sd._udp.local";
const SERVICE: &str = "_http._tcp.local";

/// What `serve` advertises.
#[derive(Clone, Debug)]
pub(crate) struct Advert {
    /// The instance label, e.g. `seedpipe on nas`.
    instance: String,
    /// `nas.local`.
    host: String,
    ip: Ipv4Addr,
    port: u16,
    /// The TXT record's `path=` (`/ui` with the console, else `/`).
    path: &'static str,
}

impl Advert {
    /// An advert for `hostname` (the first label is kept, reduced to letters,
    /// digits and dashes) reachable at `ip:port`.
    pub(crate) fn new(hostname: &str, ip: Ipv4Addr, port: u16, console: bool) -> Self {
        let mut label: String = hostname
            .split('.')
            .next()
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        label.truncate(63);
        let label = label.trim_matches('-');
        let label = if label.is_empty() { "seedpipe" } else { label };
        let mut instance = format!("seedpipe on {label}");
        instance.truncate(63);
        Self {
            instance,
            host: format!("{label}.local"),
            ip,
            port,
            path: if console { "/ui" } else { "/" },
        }
    }

    fn instance_name(&self) -> String {
        format!("{}.{SERVICE}", self.instance)
    }

    /// The `http://name.local:port` address it advertises.
    pub(crate) fn url(&self) -> String {
        format!("http://{}:{}{}", self.host, self.port, self.path)
    }
}

/// Records, as bits of a set.
const R_SERVICES: u8 = 1;
const R_PTR: u8 = 2;
const R_SRV: u8 = 4;
const R_TXT: u8 = 8;
const R_A: u8 = 16;
const RECORDS: usize = 5;
/// RFC 6762 §6: a record is multicast at most once a second.
const MULTICAST_GAP: Duration = Duration::from_secs(1);

/// The IPv4 subnet the advertised address is on: queries from elsewhere are
/// ignored (RFC 6762 §11).
#[derive(Clone, Copy, Debug)]
struct Subnet {
    ip: Ipv4Addr,
    mask: Ipv4Addr,
}

impl Subnet {
    fn holds(self, from: IpAddr) -> bool {
        let IpAddr::V4(from) = from else {
            return false;
        };
        let mask = u32::from(self.mask);
        u32::from(from) & mask == u32::from(self.ip) & mask
    }

    /// The subnet of the interface that has `ip`, from the system's list.
    #[allow(unsafe_code)]
    fn of(ip: Ipv4Addr) -> io::Result<Self> {
        let mut list = std::ptr::null_mut();
        // SAFETY: getifaddrs fills `list`, freed below with freeifaddrs.
        if unsafe { libc::getifaddrs(&mut list) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut found = None;
        let mut entry = list;
        // SAFETY: null, or a node of the list getifaddrs returned, not yet
        // freed.
        while let Some(node) = unsafe { entry.as_ref() } {
            entry = node.ifa_next;
            // SAFETY: both pointers come from the live getifaddrs list. Only
            // decode the netmask once we know it belongs to our IPv4 address.
            let mask = unsafe {
                ipv4(node.ifa_addr, false)
                    .filter(|&addr| addr == ip)
                    .and_then(|_| ipv4(node.ifa_netmask, true))
            };
            if let Some(mask) = mask {
                found = Some(Self { ip, mask });
                break;
            }
        }
        // SAFETY: the list getifaddrs returned, freed once.
        unsafe { libc::freeifaddrs(list) };
        found.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                format!("no network interface has the address {ip}"),
            )
        })
    }
}

/// Decode an interface address or its netmask without borrowing a C struct.
///
/// # Safety
/// `addr` must be null or a live address from `getifaddrs`. `netmask` is true
/// only for the netmask of an interface address already identified as IPv4.
#[allow(unsafe_code)]
unsafe fn ipv4(addr: *const libc::sockaddr, netmask: bool) -> Option<Ipv4Addr> {
    const FAMILY_OFFSET: usize = std::mem::offset_of!(libc::sockaddr, sa_family);
    const IPV4_OFFSET: usize = std::mem::offset_of!(libc::sockaddr_in, sin_addr);
    const IPV4_END: usize = IPV4_OFFSET + 4;
    // On BSD-style layouts the one byte before sa_family is sa_len. Linux
    // and Android put sa_family first and return fixed-size IPv4 addresses.
    const HAS_SA_LEN: bool = FAMILY_OFFSET == 1;

    if addr.is_null() {
        return None;
    }
    let bytes = addr.cast::<u8>();
    let len = if HAS_SA_LEN {
        // SAFETY: a non-null address on this layout starts with its length.
        usize::from(unsafe { bytes.read() })
    } else {
        IPV4_END
    };
    if len <= IPV4_OFFSET || (!netmask && len < IPV4_END) {
        return None;
    }
    // SAFETY: the family is in the header, before the IPv4 payload. Reading
    // the field alone needs neither a full sockaddr nor aligned storage.
    let family = i32::from(unsafe {
        bytes
            .add(FAMILY_OFFSET)
            .cast::<libc::sa_family_t>()
            .read_unaligned()
    });
    if family != libc::AF_INET && !(HAS_SA_LEN && netmask && family == libc::AF_UNSPEC) {
        return None;
    }

    // Compact netmasks omit trailing zeros. Read just the reported IPv4
    // bytes and leave the omitted octets zero.
    let mut octets = [0; 4];
    let count = len.min(IPV4_END) - IPV4_OFFSET;
    // SAFETY: the source is the IPv4 payload, bounded by the reported length
    // on BSD-style layouts and by the fixed IPv4 layout elsewhere.
    unsafe { std::ptr::copy_nonoverlapping(bytes.add(IPV4_OFFSET), octets.as_mut_ptr(), count) };
    Some(Ipv4Addr::from(octets))
}

/// When each record was last multicast, to keep to [`MULTICAST_GAP`].
#[derive(Default)]
struct Paced([Option<Instant>; RECORDS]);

impl Paced {
    /// The records of `set` that may be multicast at `now`, marked as sent.
    fn take(&mut self, set: u8, now: Instant) -> u8 {
        let mut out = 0;
        for (bit, last) in self.0.iter_mut().enumerate() {
            let record = 1 << bit;
            if set & record != 0
                && last.is_none_or(|last| now.duration_since(last) >= MULTICAST_GAP)
            {
                *last = Some(now);
                out |= record;
            }
        }
        out
    }
}

/// The response to `query` (a DNS message from `legacy` = a port other than
/// 5353, so a one-shot resolver that wants its ID and question back), or
/// `None` when it asks for nothing of ours. A multicast answer leaves out
/// what `paced` says was multicast less than a second ago.
fn respond(
    advert: &Advert,
    query: &[u8],
    legacy: bool,
    paced: Option<(&mut Paced, Instant)>,
) -> Option<Vec<u8>> {
    // A query, standard opcode: QR and the opcode bits clear.
    if query.get(2)? & 0xf8 != 0 {
        return None;
    }
    let questions = u16::from_be_bytes([*query.get(4)?, *query.get(5)?]);
    let instance = advert.instance_name().to_ascii_lowercase();
    let host = advert.host.to_ascii_lowercase();
    let mut pos = 12;
    let mut answers = 0u8;
    for _ in 0..questions {
        let (name, next) = read_name(query, pos)?;
        let kind = u16::from_be_bytes([*query.get(next)?, *query.get(next + 1)?]);
        let class = u16::from_be_bytes([*query.get(next + 2)?, *query.get(next + 3)?]);
        pos = next + 4;
        // The top bit asks for a unicast answer; a multicast one serves too.
        if class & !CACHE_FLUSH != CLASS_IN && class & !CACHE_FLUSH != TYPE_ANY {
            continue;
        }
        let any = kind == TYPE_ANY;
        if name == SERVICES && (any || kind == TYPE_PTR) {
            answers |= R_SERVICES;
        } else if name == SERVICE && (any || kind == TYPE_PTR) {
            answers |= R_PTR;
        } else if name == instance {
            if any || kind == TYPE_SRV {
                answers |= R_SRV;
            }
            if any || kind == TYPE_TXT {
                answers |= R_TXT;
            }
        } else if name == host && (any || kind == TYPE_A) {
            answers |= R_A;
        }
    }
    if answers == 0 {
        return None;
    }
    if !legacy && let Some((paced, now)) = paced {
        answers = paced.take(answers, now);
        if answers == 0 {
            return None;
        }
    }
    // RFC 6763 §12: what the asker will want next rides along.
    let mut additional = 0;
    if answers & R_PTR != 0 {
        additional |= R_SRV | R_TXT | R_A;
    }
    if answers & R_SRV != 0 {
        additional |= R_A;
    }
    additional &= !answers;
    let mut out = Vec::with_capacity(512);
    let id = if legacy { [query[0], query[1]] } else { [0, 0] };
    out.extend(id);
    // QR and AA.
    out.extend([0x84, 0]);
    if legacy {
        // The question goes back as it came: its compression pointers point
        // into itself, at the same offsets.
        out.extend(questions.to_be_bytes());
    } else {
        out.extend([0, 0]);
    }
    out.extend(u16::from(answers.count_ones() as u8).to_be_bytes());
    out.extend([0, 0]);
    out.extend(u16::from(additional.count_ones() as u8).to_be_bytes());
    if legacy {
        out.extend_from_slice(query.get(12..pos)?);
    }
    let ttl = legacy.then_some(LEGACY_TTL);
    records(advert, answers, ttl, &mut out);
    records(advert, additional, ttl, &mut out);
    Some(out)
}

/// An unsolicited response with all of the service's records: an
/// announcement, or with `ttl` 0 a goodbye. The goodbye leaves out the
/// host's address record, which the system's responder also publishes.
fn announcement(advert: &Advert, ttl: Option<u32>) -> Vec<u8> {
    let set = if ttl == Some(0) {
        R_PTR | R_SRV | R_TXT
    } else {
        R_PTR | R_SRV | R_TXT | R_A
    };
    let mut out = vec![0, 0, 0x84, 0, 0, 0, 0, set.count_ones() as u8, 0, 0, 0, 0];
    records(advert, set, ttl, &mut out);
    out
}

/// Append the records in `set`, with their own TTLs unless `ttl` is given.
fn records(advert: &Advert, set: u8, ttl: Option<u32>, out: &mut Vec<u8>) {
    let instance = advert.instance_name();
    if set & R_SERVICES != 0 {
        let rdata = name(SERVICE);
        record(
            out,
            SERVICES,
            TYPE_PTR,
            false,
            ttl.unwrap_or(OTHER_TTL),
            &rdata,
        );
    }
    if set & R_PTR != 0 {
        let rdata = name(&instance);
        record(
            out,
            SERVICE,
            TYPE_PTR,
            false,
            ttl.unwrap_or(OTHER_TTL),
            &rdata,
        );
    }
    if set & R_SRV != 0 {
        let mut rdata = vec![0, 0, 0, 0];
        rdata.extend(advert.port.to_be_bytes());
        rdata.extend(name(&advert.host));
        record(
            out,
            &instance,
            TYPE_SRV,
            true,
            ttl.unwrap_or(HOST_TTL),
            &rdata,
        );
    }
    if set & R_TXT != 0 {
        let text = format!("path={}", advert.path);
        let mut rdata = vec![text.len() as u8];
        rdata.extend(text.as_bytes());
        record(
            out,
            &instance,
            TYPE_TXT,
            true,
            ttl.unwrap_or(OTHER_TTL),
            &rdata,
        );
    }
    if set & R_A != 0 {
        let rdata = advert.ip.octets();
        record(
            out,
            &advert.host,
            TYPE_A,
            false,
            ttl.unwrap_or(HOST_TTL),
            &rdata,
        );
    }
}

fn record(out: &mut Vec<u8>, owner: &str, kind: u16, flush: bool, ttl: u32, rdata: &[u8]) {
    out.extend(name(owner));
    out.extend(kind.to_be_bytes());
    out.extend((CLASS_IN | if flush { CACHE_FLUSH } else { 0 }).to_be_bytes());
    out.extend(ttl.to_be_bytes());
    out.extend((rdata.len() as u16).to_be_bytes());
    out.extend_from_slice(rdata);
}

/// A name in wire form, uncompressed. The instance label is the only one
/// with spaces; none holds a dot.
fn name(dotted: &str) -> Vec<u8> {
    let (instance, rest) = match dotted.strip_suffix(SERVICE) {
        Some(instance) if !instance.is_empty() => (Some(instance.trim_end_matches('.')), SERVICE),
        _ => (None, dotted),
    };
    let mut out = Vec::with_capacity(dotted.len() + 2);
    for label in instance.into_iter().chain(rest.split('.')) {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
    }
    out.push(0);
    out
}

/// The name at `pos`, lowercased and dotted, and the offset after it;
/// follows compression pointers, at most 16 of them.
fn read_name(message: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut end = None;
    let mut jumps = 0;
    loop {
        let len = usize::from(*message.get(pos)?);
        match len & 0xc0 {
            0 if len == 0 => break,
            0 => {
                let label = message.get(pos + 1..pos + 1 + len)?;
                if !name.is_empty() {
                    name.push('.');
                }
                name.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
                if name.len() > 255 {
                    return None;
                }
                pos += 1 + len;
            }
            0xc0 => {
                let target = (len & 0x3f) << 8 | usize::from(*message.get(pos + 1)?);
                end.get_or_insert(pos + 2);
                jumps += 1;
                if jumps > 16 {
                    return None;
                }
                pos = target;
            }
            _ => return None,
        }
    }
    Some((name, end.unwrap_or(pos + 1)))
}

/// The running responder; dropping it sends the goodbye and stops it.
pub(crate) struct Responder {
    task: tokio::task::JoinHandle<()>,
    goodbye: std::net::UdpSocket,
    advert: Advert,
}

impl Responder {
    /// The advertised `HOST.local` name (for the console's QR link).
    #[cfg(feature = "web-ui")]
    pub(crate) fn host(&self) -> &str {
        &self.advert.host
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.task.abort();
        let _ = self.goodbye.send_to(
            &announcement(&self.advert, Some(0)),
            SocketAddrV4::new(GROUP, PORT),
        );
    }
}

/// Start answering for `advert` on the interface with its address.
pub(crate) fn start(advert: Advert) -> io::Result<Responder> {
    use rustix::net::{AddressFamily, SocketType, bind, ipproto, socket, sockopt};
    let subnet = Subnet::of(advert.ip)?;
    let fd = socket(AddressFamily::INET, SocketType::DGRAM, Some(ipproto::UDP))?;
    // Share the port with the system's responder.
    sockopt::set_socket_reuseaddr(&fd, true)?;
    sockopt::set_socket_reuseport(&fd, true)?;
    bind(&fd, &SocketAddr::from((Ipv4Addr::UNSPECIFIED, PORT)))?;
    sockopt::set_ip_multicast_if(&fd, &advert.ip)?;
    let socket = std::net::UdpSocket::from(fd);
    socket.join_multicast_v4(&GROUP, &advert.ip)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.set_nonblocking(true)?;
    let goodbye = socket.try_clone()?;
    let socket = tokio::net::UdpSocket::from_std(socket)?;
    let task = tokio::spawn(answer(socket, advert.clone(), subnet));
    Ok(Responder {
        task,
        goodbye,
        advert,
    })
}

async fn answer(socket: tokio::net::UdpSocket, advert: Advert, subnet: Subnet) {
    let group = SocketAddr::from((GROUP, PORT));
    let hello = announcement(&advert, None);
    let _ = socket.send_to(&hello, group).await;
    // RFC 6762 §8.3: a second announcement one second later.
    let again = tokio::time::sleep(Duration::from_secs(1));
    let mut again = std::pin::pin!(again);
    let mut announced = false;
    let mut paced = Paced::default();
    let mut buf = vec![0u8; 9_000];
    loop {
        tokio::select! {
            () = &mut again, if !announced => {
                announced = true;
                let _ = socket.send_to(&hello, group).await;
            }
            received = socket.recv_from(&mut buf) => {
                let Ok((len, from)) = received else { continue };
                if !subnet.holds(from.ip()) {
                    continue;
                }
                let legacy = from.port() != PORT;
                let paced = Some((&mut paced, Instant::now()));
                if let Some(reply) = respond(&advert, &buf[..len], legacy, paced) {
                    let to = if legacy { from } else { group };
                    let _ = socket.send_to(&reply, to).await;
                }
            }
        }
    }
}

/// This machine's host name, as `uname` reports it.
pub(crate) fn hostname() -> String {
    rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advert() -> Advert {
        Advert::new("NAS.example.com", Ipv4Addr::new(192, 168, 1, 5), 7373, true)
    }

    /// A query as `dns-sd` and Avahi send it: `name` asked for `kind`, the
    /// later ones compressed against the first where they share a suffix.
    fn query(id: u16, questions: &[(&str, u16)]) -> Vec<u8> {
        let mut out = id.to_be_bytes().to_vec();
        out.extend([0, 0]);
        out.extend((questions.len() as u16).to_be_bytes());
        out.extend([0, 0, 0, 0, 0, 0]);
        for (owner, kind) in questions {
            out.extend(name(owner));
            out.extend(kind.to_be_bytes());
            out.extend(CLASS_IN.to_be_bytes());
        }
        out
    }

    /// The records of a response: (owner, type, class, ttl, rdata).
    fn parse(response: &[u8]) -> Vec<(String, u16, u16, u32, Vec<u8>)> {
        let count = |at: usize| u16::from_be_bytes([response[at], response[at + 1]]);
        let mut pos = 12;
        for _ in 0..count(4) {
            pos = read_name(response, pos).map_or(response.len(), |(_, next)| next + 4);
        }
        let mut out = Vec::new();
        for _ in 0..count(6) + count(8) + count(10) {
            let Some((owner, next)) = read_name(response, pos) else {
                break;
            };
            let word = |at: usize| u16::from_be_bytes([response[at], response[at + 1]]);
            let ttl = u32::from_be_bytes([
                response[next + 4],
                response[next + 5],
                response[next + 6],
                response[next + 7],
            ]);
            let len = usize::from(word(next + 8));
            let rdata = response[next + 10..next + 10 + len].to_vec();
            out.push((owner, word(next), word(next + 2), ttl, rdata));
            pos = next + 10 + len;
        }
        out
    }

    #[test]
    fn names_come_from_the_first_label_of_the_host_name() {
        let advert = advert();
        assert_eq!(advert.host, "NAS.local");
        assert_eq!(advert.instance, "seedpipe on NAS");
        assert_eq!(advert.url(), "http://NAS.local:7373/ui");
        let odd = Advert::new("my_box!", Ipv4Addr::LOCALHOST, 1, false);
        assert_eq!(odd.host, "my-box.local");
        assert_eq!(odd.path, "/");
        assert_eq!(
            Advert::new("", Ipv4Addr::LOCALHOST, 1, false).host,
            "seedpipe.local"
        );
    }

    #[test]
    fn a_browse_gets_the_pointer_and_everything_needed_to_connect() {
        let advert = advert();
        let Some(response) = respond(&advert, &query(7, &[(SERVICE, TYPE_PTR)]), false, None)
        else {
            panic!("no answer to a browse");
        };
        // Multicast answers carry ID 0 and no question.
        assert_eq!(response[..6], [0, 0, 0x84, 0, 0, 0]);
        assert_eq!(response[6..12], [0, 1, 0, 0, 0, 3]);
        let records = parse(&response);
        let instance = "seedpipe on nas._http._tcp.local";
        assert_eq!(records[0].0, SERVICE);
        assert_eq!(
            (records[0].1, records[0].2, records[0].3),
            (TYPE_PTR, CLASS_IN, OTHER_TTL)
        );
        assert_eq!(
            read_name(&records[0].4, 0).map(|n| n.0).as_deref(),
            Some(instance)
        );
        let srv = &records[1];
        assert_eq!(
            (srv.0.as_str(), srv.1, srv.2),
            (instance, TYPE_SRV, CLASS_IN | CACHE_FLUSH)
        );
        assert_eq!(srv.4[4..6], 7373u16.to_be_bytes());
        assert_eq!(
            read_name(&srv.4, 6).map(|n| n.0).as_deref(),
            Some("nas.local")
        );
        assert_eq!(
            (records[2].1, records[2].4.as_slice()),
            (TYPE_TXT, &b"\x08path=/ui"[..])
        );
        let a = &records[3];
        assert_eq!((a.0.as_str(), a.1, a.2), ("nas.local", TYPE_A, CLASS_IN));
        assert_eq!(a.4, [192, 168, 1, 5]);
    }

    #[test]
    fn names_match_without_case_and_others_get_no_answer() {
        let advert = advert();
        let host = respond(&advert, &query(0, &[("nas.LOCAL", TYPE_A)]), false, None);
        assert!(host.is_some_and(|r| parse(&r).len() == 1));
        let services = respond(&advert, &query(0, &[(SERVICES, TYPE_PTR)]), false, None);
        let services = services.map(|r| parse(&r)).unwrap_or_default();
        assert_eq!(services.len(), 1);
        assert_eq!(
            read_name(&services[0].4, 0).map(|n| n.0).as_deref(),
            Some(SERVICE)
        );
        let srv = respond(
            &advert,
            &query(0, &[("Seedpipe on NAS._http._tcp.local", TYPE_SRV)]),
            false,
            None,
        );
        // The SRV, and the address it names.
        assert!(srv.is_some_and(|r| parse(&r).iter().map(|r| r.1).eq([TYPE_SRV, TYPE_A])));
        for (owner, kind) in [
            ("other.local", TYPE_A),
            (SERVICE, TYPE_A),
            ("_ipp._tcp.local", TYPE_PTR),
        ] {
            assert!(
                respond(&advert, &query(0, &[(owner, kind)]), false, None).is_none(),
                "{owner}"
            );
        }
        // Responses are not queries.
        let mut response = query(0, &[("nas.local", TYPE_A)]);
        response[2] = 0x84;
        assert!(respond(&advert, &response, false, None).is_none());
    }

    #[test]
    fn one_shot_queries_get_their_id_question_and_short_ttls_back() {
        let advert = advert();
        // A second question compressed against the first ("local").
        let mut message = query(0xbeef, &[("nas.local", TYPE_A)]);
        message[5] = 2;
        message.extend([3, b'f', b'o', b'o', 0xc0, 16]);
        message.extend(TYPE_A.to_be_bytes());
        message.extend(CLASS_IN.to_be_bytes());
        let Some(response) = respond(&advert, &message, true, None) else {
            panic!("no answer");
        };
        assert_eq!(response[..2], [0xbe, 0xef]);
        assert_eq!(response[4..8], [0, 2, 0, 1]);
        assert_eq!(
            read_name(&response, 12 + 11 + 4).map(|n| n.0).as_deref(),
            Some("foo.local")
        );
        let records = parse(&response);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].3, LEGACY_TTL);
    }

    #[test]
    fn malformed_queries_are_ignored() {
        let advert = advert();
        assert!(respond(&advert, &[], false, None).is_none());
        assert!(respond(&advert, &[0; 11], false, None).is_none());
        // A question that runs past the end, and a pointer loop.
        let mut cut = query(0, &[(SERVICE, TYPE_PTR)]);
        cut.truncate(cut.len() - 3);
        assert!(respond(&advert, &cut, false, None).is_none());
        let mut looped = query(0, &[]);
        looped[5] = 1;
        looped.extend([0xc0, 12, 0, 1, 0, 1]);
        assert!(respond(&advert, &looped, false, None).is_none());
    }

    #[test]
    fn the_goodbye_repeats_the_service_records_with_ttl_zero() {
        let advert = advert();
        let hello = parse(&announcement(&advert, None));
        assert_eq!(
            hello.iter().map(|r| r.1).collect::<Vec<_>>(),
            [TYPE_PTR, TYPE_SRV, TYPE_TXT, TYPE_A]
        );
        let goodbye = parse(&announcement(&advert, Some(0)));
        // Not the host's address: the system's responder publishes it too.
        assert_eq!(
            goodbye.iter().map(|r| r.1).collect::<Vec<_>>(),
            [TYPE_PTR, TYPE_SRV, TYPE_TXT]
        );
        assert!(goodbye.iter().all(|r| r.3 == 0));
    }

    #[test]
    fn only_queries_from_the_subnet_are_answered() {
        let subnet = Subnet {
            ip: Ipv4Addr::new(192, 168, 1, 5),
            mask: Ipv4Addr::new(255, 255, 255, 0),
        };
        assert!(subnet.holds(Ipv4Addr::new(192, 168, 1, 77).into()));
        assert!(!subnet.holds(Ipv4Addr::new(192, 168, 2, 77).into()));
        assert!(!subnet.holds(Ipv4Addr::new(203, 0, 113, 9).into()));
        assert!(!subnet.holds(std::net::Ipv6Addr::LOCALHOST.into()));
    }

    #[test]
    fn the_loopback_interface_has_its_subnet() {
        let Ok(subnet) = Subnet::of(Ipv4Addr::LOCALHOST) else {
            panic!("no loopback interface");
        };
        assert_eq!(subnet.mask, Ipv4Addr::new(255, 0, 0, 0));
        assert!(Subnet::of(Ipv4Addr::new(192, 0, 2, 200)).is_err());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    #[allow(unsafe_code)]
    fn decodes_a_compact_ipv4_netmask_without_a_family() {
        let mask = libc::sockaddr_in {
            sin_len: 5,
            sin_family: libc::AF_UNSPEC as _,
            sin_port: 0,
            sin_addr: libc::in_addr {
                s_addr: u32::from_ne_bytes([255, 255, 255, 255]),
            },
            sin_zero: [0; 8],
        };
        // SAFETY: the live fixture uses the getifaddrs IPv4 netmask layout.
        let decoded = unsafe { ipv4((&raw const mask).cast(), true) };
        assert_eq!(decoded, Some(Ipv4Addr::new(255, 0, 0, 0)));
    }

    #[test]
    fn a_record_is_multicast_at_most_once_a_second() {
        let advert = advert();
        let browse = query(0, &[(SERVICE, TYPE_PTR)]);
        let mut paced = Paced::default();
        let start = Instant::now();
        assert!(respond(&advert, &browse, false, Some((&mut paced, start))).is_some());
        let soon = start + Duration::from_millis(500);
        assert!(respond(&advert, &browse, false, Some((&mut paced, soon))).is_none());
        // One-shot queries are answered by unicast, so they are not paced.
        assert!(respond(&advert, &browse, true, Some((&mut paced, soon))).is_some());
        let later = start + MULTICAST_GAP;
        assert!(respond(&advert, &browse, false, Some((&mut paced, later))).is_some());
    }
}
