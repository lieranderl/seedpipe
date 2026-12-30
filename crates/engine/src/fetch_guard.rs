//! Where a request made for a client may go (NEW-API-2): only to public
//! unicast addresses, unless [`EngineConfig::fetch_private`] allows the rest or
//! [`EngineConfig::fetch_allow`] lists the host or its address. A client that
//! hands the server a URL must not reach the server's own loopback services,
//! its LAN, or a cloud metadata endpoint through it.
//!
//! The check runs on the addresses a name resolves to, inside the client's
//! resolver, so the client connects only to the addresses checked: a name
//! cannot pass the check and then resolve elsewhere (DNS rebinding). Addresses
//! written in a URL never reach a resolver; `reach` checks those on every hop.
//!
//! A listed address or subnet is open to every name that leads there, as a
//! client could write the address itself. A resolver never learns the port, so
//! each URL gets a client whose resolver knows only what is listed for the
//! URL's port ([`Engine::link_client`]). A listed name is matched as the URL
//! writes it, before any resolver runs, and is trusted wherever it leads.
//!
//! [`Engine::link_client`]: crate::Engine::link_client
//! [`EngineConfig::fetch_allow`]: crate::EngineConfig::fetch_allow
//! [`EngineConfig::fetch_private`]: crate::EngineConfig::fetch_private

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

/// The error a refused destination fails with, found in a request error's
/// source chain.
#[derive(Debug)]
pub struct PrivateAddress;

impl std::fmt::Display for PrivateAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the host is a loopback, LAN or other non-public address")
    }
}

impl std::error::Error for PrivateAddress {}

/// Whether `ip` is a public unicast address: not loopback, private (RFC 1918,
/// ULA), shared (CGNAT), link-local (cloud metadata included), unspecified,
/// multicast or reserved, nor one of those inside an IPv6 address that embeds
/// an IPv4 one (mapped, compatible, NAT64, 6to4).
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => embedded_v4(v6).map_or_else(|| public_v6(v6), public_v4),
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0 // this network
        || a == 10
        || a == 127
        || a >= 224 // multicast, reserved, broadcast
        || (a == 100 && b & 0xc0 == 64) // shared 100.64/10
        || (a == 169 && b == 254) // link-local, metadata
        || (a == 172 && b & 0xf0 == 16)
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0) // protocol assignments
        || (a == 198 && b & 0xfe == 18)) // benchmarking
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let top = ip.segments()[0];
    !(ip.is_unspecified()
        || ip.is_loopback()
        || top & 0xfe00 == 0xfc00 // unique local
        || top & 0xff80 == 0xfe80 // link-local, and deprecated site-local
        || top & 0xff00 == 0xff00) // multicast
}

/// The IPv4 address an IPv6 one carries: IPv4-mapped (`::ffff:a.b.c.d`),
/// IPv4-compatible (`::a.b.c.d`, so `::` and `::1` too), NAT64
/// (`64:ff9b::a.b.c.d`) or 6to4 (`2002:aabb:ccdd::`).
fn embedded_v4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let o = ip.octets();
    let tail = Ipv4Addr::new(o[12], o[13], o[14], o[15]);
    match ip.segments() {
        [0, 0, 0, 0, 0, 0 | 0xffff, ..] | [0x64, 0xff9b, 0, 0, 0, 0, ..] => Some(tail),
        [0x2002, ..] => Some(Ipv4Addr::new(o[2], o[3], o[4], o[5])),
        _ => None,
    }
}

/// Whether a URL's host may be fetched: an address written in it must be
/// public or in one of the `open` subnets, and `localhost` names need theirs
/// there too (behind a SOCKS5 proxy the proxy resolves names, so this is all
/// that can be checked there).
fn allowed_host(host: &url::Host<&str>, open: &[Subnet]) -> bool {
    let allowed = |ip| allowed_ip(ip, open);
    match host {
        url::Host::Ipv4(ip) => allowed(IpAddr::V4(*ip)),
        url::Host::Ipv6(ip) => allowed(IpAddr::V6(*ip)),
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            (name != "localhost" && !name.ends_with(".localhost"))
                || allowed(Ipv4Addr::LOCALHOST.into())
                || allowed(Ipv6Addr::LOCALHOST.into())
        }
    }
}

fn allowed_ip(ip: IpAddr, open: &[Subnet]) -> bool {
    is_public(ip) || open.iter().any(|net| net.contains(ip))
}

/// Where the client for a URL may connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// To any address.
    Any,
    /// To public addresses and those in these subnets.
    Open(Vec<Subnet>),
}

/// Where the client for `url` may connect, given the listed hosts; `None` when
/// the URL's host may not be fetched at all.
pub(crate) fn reach(listed: &[FetchHost], url: &url::Url) -> Option<Reach> {
    let here = || listed.iter().filter(|entry| entry.on_port_of(url));
    if here().any(|entry| entry.names(url)) {
        return Some(Reach::Any);
    }
    let open: Vec<Subnet> = here().filter_map(FetchHost::subnet).collect();
    allowed_host(&url.host()?, &open).then_some(Reach::Open(open))
}

/// The addresses that share the first `bits` bits of `ip`, whose other bits
/// are zero. With all its bits it is that one address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Subnet {
    ip: IpAddr,
    bits: u8,
}

impl Subnet {
    fn one(ip: IpAddr) -> Self {
        let ip = ip.to_canonical();
        let bits = if ip.is_ipv4() { 32 } else { 128 };
        Self { ip, bits }
    }

    /// `ip` with only its first `bits` bits kept.
    fn first(ip: IpAddr, bits: u8) -> IpAddr {
        let bits = u32::from(bits);
        match ip {
            IpAddr::V4(ip) => {
                let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
                Ipv4Addr::from(u32::from(ip) & mask).into()
            }
            IpAddr::V6(ip) => {
                let mask = u128::MAX.checked_shl(128 - bits).unwrap_or(0);
                Ipv6Addr::from(u128::from(ip) & mask).into()
            }
        }
    }

    fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        ip.is_ipv4() == self.ip.is_ipv4() && Self::first(ip, self.bits) == self.ip
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Listed {
    Name(String),
    Net(Subnet),
}

/// A host or subnet that `.torrent` links may lead to although it is not
/// public, on one port or on all of them
/// ([`EngineConfig::fetch_allow`](crate::EngineConfig::fetch_allow)).
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct FetchHost {
    listed: Listed,
    port: Option<u16>,
}

impl FetchHost {
    /// Whether this entry is about the port of `url`: the scheme's own when
    /// the URL has none.
    fn on_port_of(&self, url: &url::Url) -> bool {
        self.port
            .is_none_or(|port| url.port_or_known_default() == Some(port))
    }

    /// Whether this is the name `url` writes.
    fn names(&self, url: &url::Url) -> bool {
        matches!((&self.listed, url.host()), (Listed::Name(name), Some(url::Host::Domain(host)))
            if name == host.trim_end_matches('.'))
    }

    fn subnet(&self) -> Option<Subnet> {
        match self.listed {
            Listed::Net(net) => Some(net),
            Listed::Name(_) => None,
        }
    }
}

fn port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|&port| port != 0)
}

/// `192.168.1.0` and `24` or `24:9117`; an IPv6 address may be in brackets.
fn parse_subnet(ip: &str, rest: &str) -> Option<FetchHost> {
    let ip: IpAddr = match ip.strip_prefix('[') {
        Some(ip) => ip.strip_suffix(']')?.parse::<Ipv6Addr>().ok()?.into(),
        None => ip.parse().ok()?,
    };
    let (bits, port) = match rest.split_once(':') {
        Some((bits, text)) => (bits, Some(port(text)?)),
        None => (rest, None),
    };
    let bits = bits.parse().ok()?;
    // An IPv4 address written as an IPv6 one is compared as IPv4.
    if bits > Subnet::one(ip).bits || ip.to_canonical() != ip {
        return None;
    }
    let listed = Listed::Net(Subnet { ip, bits });
    Some(FetchHost { listed, port })
}

/// An address or a name, with or without a port.
fn parse_host(entry: &str) -> Option<FetchHost> {
    if let Ok(ip) = entry.parse::<Ipv6Addr>() {
        let listed = Listed::Net(Subnet::one(ip.into()));
        return Some(FetchHost { listed, port: None });
    }
    let (name, port) = match entry.rsplit_once(':') {
        Some((name, text)) if !entry.ends_with(']') => (name, Some(port(text)?)),
        _ => (entry, None),
    };
    let listed = match url::Host::parse(name.trim_end_matches('.')).ok()? {
        // `192.168.1` would be 192.168.0.1.
        url::Host::Ipv4(ip) if ip.to_string() == name => Listed::Net(Subnet::one(ip.into())),
        url::Host::Ipv4(_) => return None,
        url::Host::Ipv6(ip) => Listed::Net(Subnet::one(ip.into())),
        url::Host::Domain(name) => {
            let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
            if !name.bytes().all(plain) {
                return None;
            }
            Listed::Name(name)
        }
    };
    Some(FetchHost { listed, port })
}

impl std::str::FromStr for FetchHost {
    type Err = String;

    /// `HOST[:PORT]` or `SUBNET[:PORT]`: an IP address (an IPv6 one in brackets
    /// before a port), a name, or a subnet such as `192.168.1.0/24`. A
    /// wildcard, a URL, a shortened address or a subnet written with another
    /// address than its first is an error, so an entry never allows something
    /// else than it seems to.
    fn from_str(input: &str) -> Result<Self, String> {
        let entry = input.trim();
        let parsed = match entry.split_once('/') {
            Some((ip, rest)) => parse_subnet(ip, rest),
            None => parse_host(entry),
        };
        let parsed = parsed.ok_or_else(|| {
            format!(
                "{input}: expected an address, a name as links write it, or a subnet, each with or without a port, such as 192.168.1.10:9117 or 192.168.1.0/24"
            )
        })?;
        if let Listed::Net(Subnet { ip, bits }) = parsed.listed {
            let first = Subnet::first(ip, bits);
            if first != ip {
                return Err(format!(
                    "{input}: the subnet is written {first}/{bits}; for one address, leave out /{bits}"
                ));
            }
        }
        Ok(parsed)
    }
}

impl TryFrom<String> for FetchHost {
    type Error = String;

    fn try_from(entry: String) -> Result<Self, String> {
        entry.parse()
    }
}

/// A resolver that yields only the addresses of a name that are public or in
/// these subnets, and fails with [`PrivateAddress`] when it has none.
pub(crate) struct Guard(pub(crate) Vec<Subnet>);

impl Resolve for Guard {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let open = self.0.clone();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|addr| allowed_ip(addr.ip(), &open))
                .collect();
            if addrs.is_empty() {
                return Err(PrivateAddress.into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_unicast_addresses_pass() {
        for refused in [
            "0.0.0.0",
            "127.0.0.1",
            "127.255.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.255",
            "192.0.0.170",
            "198.18.0.1",
            "224.0.0.251",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "::127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2002:c0a8:0101::1",
        ] {
            assert!(!is_public(refused.parse().unwrap()), "{refused}");
        }
        for public in [
            "1.1.1.1",
            "8.8.8.8",
            "100.128.0.1",
            "172.32.0.1",
            "192.0.2.1",
            "2606:4700::1111",
            "::ffff:1.1.1.1",
            "2002:0808:0808::1",
        ] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[test]
    fn hosts_written_in_a_url_are_checked() {
        let allowed = |url: &str| allowed_host(&url::Url::parse(url).unwrap().host().unwrap(), &[]);
        for refused in [
            "http://127.0.0.1/",
            "http://127.1/",
            "http://2130706433/",
            "http://[::ffff:7f00:1]/",
            "http://localhost:9117/",
            "http://LOCALHOST./",
            "http://api.localhost/",
        ] {
            assert!(!allowed(refused), "{refused}");
        }
        assert!(allowed("https://indexer.example/dl/1"));
        assert!(allowed("http://93.184.216.34/"));
    }

    fn reach_with(entries: &[&str], url: &str) -> Option<Reach> {
        let listed: Vec<FetchHost> = entries.iter().map(|e| e.parse().unwrap()).collect();
        reach(&listed, &url::Url::parse(url).unwrap())
    }

    #[test]
    fn listed_hosts_and_subnets_are_open() {
        for (entry, url) in [
            ("192.168.1.10:9117", "http://192.168.1.10:9117/dl/1?key=a"),
            ("192.168.1.10", "http://192.168.1.10:9117/"),
            ("192.168.1.10", "https://192.168.1.10/"),
            ("192.168.1.10:80", "http://192.168.1.10/"),
            ("192.168.1.10:443", "https://192.168.1.10/"),
            ("192.168.1.10:9117", "http://[::ffff:192.168.1.10]:9117/"),
            ("127.0.0.1:9117", "http://localhost:9117/"),
            ("::1", "http://localhost/"),
            ("[fd00::1]:9117", "http://[fd00:0::1]:9117/"),
            ("[fd00::1]", "http://[fd00::1]:9117/"),
            ("fd00::1", "http://[fd00::1]:9117/"),
            (" 10.0.0.2:9696 ", "http://10.0.0.2:9696/"),
            ("192.168.1.0/24", "http://192.168.1.0:9117/"),
            ("192.168.1.0/24", "http://192.168.1.255/"),
            ("192.168.1.0/24:9117", "http://192.168.1.77:9117/"),
            ("192.168.1.10/32", "http://192.168.1.10:9117/"),
            ("172.16.0.0/12", "http://172.31.255.255/"),
            ("127.0.0.0/8", "http://localhost:9117/"),
            ("0.0.0.0/0", "http://10.1.2.3/"),
            ("fd00::/64", "http://[fd00::ffff:ffff]:9117/"),
            ("[fd00::]/64:9117", "http://[fd00::2]:9117/"),
            ("fd00::/64:9117", "http://[fd00::2]:9117/"),
        ] {
            let reach = reach_with(&[entry], url);
            assert!(matches!(reach, Some(Reach::Open(_))), "{entry} {url}");
        }
        for (entry, url) in [
            ("jackett:9117", "http://Jackett:9117/"),
            ("NAS.lan.:9117", "http://nas.lan:9117/"),
            ("nas.lan:9117", "http://nas.lan.:9117/"),
            ("localhost:9117", "http://localhost:9117/"),
        ] {
            assert_eq!(reach_with(&[entry], url), Some(Reach::Any), "{entry} {url}");
        }
        for (entry, url) in [
            ("192.168.1.10:9117", "http://192.168.1.10:9118/"),
            ("192.168.1.10:9117", "http://192.168.1.10/"),
            ("192.168.1.10:80", "https://192.168.1.10/"),
            ("192.168.1.10:9117", "http://192.168.1.11:9117/"),
            ("192.168.1.10:9117", "http://192.168.1.10:9117@10.0.0.1/"),
            ("localhost:9117", "http://127.0.0.1:9117/"),
            ("127.0.0.1:9117", "http://localhost:9118/"),
            ("192.168.1.0/24", "http://192.168.0.255/"),
            ("192.168.1.0/24", "http://192.168.2.0/"),
            ("192.168.1.0/24", "http://localhost/"),
            ("192.168.1.0/24", "http://[64:ff9b::192.168.1.10]/"),
            ("192.168.1.0/24:9117", "http://192.168.1.77/"),
            ("192.168.1.10/32", "http://192.168.1.11/"),
            ("0.0.0.0/0", "http://[::1]/"),
            ("::/0", "http://127.0.0.1/"),
            ("::/0", "http://[::ffff:127.0.0.1]/"),
            ("fd00::/64", "http://[fd00:0:0:1::]/"),
        ] {
            assert_eq!(reach_with(&[entry], url), None, "{entry} {url}");
        }
    }

    /// What a name may resolve to is what is listed for the URL's port, so a
    /// name cannot open another port of a listed address.
    #[test]
    fn a_names_addresses_are_limited_by_the_port() {
        let entries = ["192.168.1.0/24:9117", "10.0.0.2", "nas.lan:9117"];
        let nets = |entries: &[&str]| {
            let nets = entries.iter().map(|e| e.parse::<FetchHost>().unwrap());
            Some(Reach::Open(nets.filter_map(|e| e.subnet()).collect()))
        };
        for (url, open) in [
            (
                "http://indexer.example:9117/",
                nets(&["192.168.1.0/24", "10.0.0.2"]),
            ),
            ("http://indexer.example/", nets(&["10.0.0.2"])),
            ("http://nas.lan/", nets(&["10.0.0.2"])),
            ("http://nas.lan:9117/", Some(Reach::Any)),
            (
                "http://evil.nas.lan:9117/",
                nets(&["192.168.1.0/24", "10.0.0.2"]),
            ),
        ] {
            assert_eq!(reach_with(&entries, url), open, "{url}");
        }
        assert_eq!(reach_with(&[], "http://a.example/"), nets(&[]));
    }

    #[test]
    fn an_entry_is_what_it_seems_to_be() {
        for bad in [
            "",
            ":9117",
            "*",
            "*.lan",
            "*:9117",
            "192.168.1",
            "192.168.1:9117",
            "192.168.1/24",
            "192.168.1.*",
            "192.168.1.1-192.168.1.9",
            "3232235786",
            "0xc0a8010a",
            "192.168.1.10:",
            "192.168.1.10:0",
            "192.168.1.10:99999",
            "192.168.1.10:9117/",
            "192.168.1.0:9117/24",
            "192.168.1.0/",
            "192.168.1.0/33",
            "192.168.1.0/255.255.255.0",
            "192.168.1.0/24/",
            "192.168.1.0/24:",
            "192.168.1.0/24:0",
            "[192.168.1.0]/24",
            "fd00::/129",
            "[fd00::/64",
            "::ffff:192.168.1.0/120",
            "nas.lan/24",
            "192.168.1.10:9117,192.168.1.11:9117",
            "127.0.0.1/32;192.168.1.1",
            "nas.lan,jackett",
            "http://192.168.1.10:9117",
            "http://nas.lan",
            "user@nas.lan",
            "[fd00::1",
            "nas lan",
        ] {
            assert!(bad.parse::<FetchHost>().is_err(), "{bad}");
        }
        // Not the first address: either the subnet or this one could be meant.
        for (entry, subnet) in [
            ("192.168.1.10/24:9117", "192.168.1.0/24"),
            ("10.0.0.1/0", "0.0.0.0/0"),
            ("fd00::1/64", "fd00::/64"),
        ] {
            let error = entry.parse::<FetchHost>().unwrap_err();
            assert!(error.contains(&format!(" {subnet};")), "{error}");
        }
    }

    /// The resolver keeps a name's addresses in the open subnets, and only
    /// those: what it returns is all the client connects to.
    #[tokio::test]
    async fn names_reach_only_the_open_subnets() {
        let resolve = async |entry: &str| {
            let net = entry.parse::<FetchHost>().unwrap().subnet().unwrap();
            let addrs = Guard(vec![net]).resolve("localhost".parse().unwrap()).await;
            addrs.map(|addrs| addrs.map(|addr| addr.ip()).collect::<Vec<_>>())
        };
        let v4 = resolve("127.0.0.0/8").await.unwrap();
        assert!(!v4.is_empty() && v4.iter().all(|ip| *ip == Ipv4Addr::LOCALHOST));
        let error = resolve("192.168.1.0/24").await.unwrap_err();
        assert!(error.is::<PrivateAddress>(), "{error:?}");
    }

    /// A name that resolves only to loopback fails the request with
    /// [`PrivateAddress`] in its source chain, which callers report.
    #[tokio::test]
    async fn names_resolving_to_private_addresses_are_refused() {
        let client = crate::http_client()
            .no_proxy()
            .dns_resolver(Guard(Vec::new()))
            .build()
            .unwrap();
        // Straight to the client, past the name check: the resolver refuses.
        let error = client.get("http://localhost:9/").send().await.unwrap_err();
        let mut source: Option<&(dyn std::error::Error + 'static)> = Some(&error);
        let mut found = false;
        while let Some(error) = source {
            found |= error.is::<PrivateAddress>();
            source = error.source();
        }
        assert!(found, "{error:?}");
    }
}
