//! A torrent source given on the command line: a magnet URI, an info hash (40
//! hex or 32 base32 characters), a local `.torrent` file, an HTTP(S) URL of
//! one, or `-` for standard input (a `.torrent`, or a magnet or hash as text).

use std::{io::Read as _, time::Duration};

use seedpipe_engine::{EngineConfig, Id20, Link};

/// Largest `.torrent` read from a URL or standard input: the daemon's own
/// limit for an uploaded one.
const MAX_TORRENT: usize = 16 << 20;

/// How long fetching a `.torrent` URL may take in all.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// A source read into what the engine or daemon takes.
pub(crate) struct Source {
    pub(crate) link: Link,
    /// For a magnet or hash: the text to hand the daemon (a magnet URI as
    /// given, or the hash as 40 hex characters).
    pub(crate) text: Option<String>,
}

/// Whether `arg` reads as a source rather than the name of a registered
/// torrent: a magnet, a URL, standard input, or an existing `.torrent` file
/// (any other name is matched against the daemon's titles).
pub(crate) fn is_source(arg: &str) -> bool {
    arg == "-"
        || arg.starts_with("magnet:")
        || is_url(arg)
        || (arg.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(arg).is_file())
}

fn is_url(arg: &str) -> bool {
    let lower = arg.get(..8).unwrap_or(arg).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// An info hash written out: 40 hex or 32 base32 characters, either case.
pub(crate) fn info_hash(text: &str) -> Option<Id20> {
    let text = text.trim();
    match text.len() {
        40 if text.bytes().all(|b| b.is_ascii_hexdigit()) => text.parse().ok(),
        32 if text
            .bytes()
            .all(|b| matches!(b.to_ascii_uppercase(), b'A'..=b'Z' | b'2'..=b'7')) =>
        {
            text.to_ascii_uppercase().parse().ok()
        }
        _ => None,
    }
}

/// A magnet or info hash written as text.
fn from_text(text: &str) -> Option<Result<Source, String>> {
    let text = text.trim();
    if text.starts_with("magnet:") {
        return Some(
            Link::parse(text)
                .map(|link| Source {
                    link,
                    text: Some(text.to_owned()),
                })
                .map_err(|e| e.to_string()),
        );
    }
    let hash = info_hash(text)?;
    Some(Ok(Source {
        link: Link::Magnet {
            info_hash: hash,
            trackers: Vec::new(),
        },
        text: Some(hash.as_string()),
    }))
}

/// `.torrent` bytes, refused when they cannot be one (an HTML error page, say).
fn torrent(bytes: Vec<u8>, from: &str) -> Result<Source, String> {
    if bytes.first() != Some(&b'd') {
        return Err(format!("{from} is not a .torrent file"));
    }
    Ok(Source {
        link: Link::Torrent(bytes),
        text: None,
    })
}

/// Read `arg` (see the module docs). A URL is fetched as `egress` says: for
/// `info` and `stream`, the settings of their engine, so the request leaves
/// only through its `--proxy`, `--bind-interface` or `--bind-address`, or not
/// at all; `None` for a command that hands the source to a daemon, which
/// connects from wherever it runs.
pub(crate) async fn read(arg: &str, egress: Option<&EngineConfig>) -> Result<Source, String> {
    if let Some(source) = from_text(arg) {
        return source;
    }
    if arg == "-" {
        let bytes = tokio::task::spawn_blocking(|| {
            let mut bytes = Vec::new();
            std::io::stdin()
                .lock()
                .take(MAX_TORRENT as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("cannot read standard input: {e}"))?;
        if bytes.len() > MAX_TORRENT {
            return Err("standard input holds more than a .torrent file can (16 MiB)".into());
        }
        if let Some(source) = std::str::from_utf8(&bytes).ok().and_then(from_text) {
            return source;
        }
        return torrent(bytes, "standard input");
    }
    if is_url(arg) {
        return torrent(fetch(arg, egress).await?, arg);
    }
    let bytes = std::fs::read(arg).map_err(|e| format!("cannot read {arg}: {e}"))?;
    torrent(bytes, arg)
}

/// GET a `.torrent` URL, at most [`MAX_TORRENT`] bytes, through `egress`
/// (see [`read`]); refused when the egress cannot carry HTTP here.
async fn fetch(url: &str, egress: Option<&EngineConfig>) -> Result<Vec<u8>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("cannot fetch {url}: {e}");
    let client = match egress {
        Some(cfg) => seedpipe_engine::http_client_for(cfg).map_err(|e| fail(&e))?,
        None => seedpipe_engine::http_client(),
    };
    let client = client
        .timeout(FETCH_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|e| fail(&e))?;
    let mut response = client.get(url).send().await.map_err(|e| fail(&e))?;
    if !response.status().is_success() {
        return Err(fail(&response.status()));
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_TORRENT as u64)
    {
        return Err(fail(&"larger than a .torrent file can be (16 MiB)"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| fail(&e))? {
        if bytes.len() + chunk.len() > MAX_TORRENT {
            return Err(fail(&"larger than a .torrent file can be (16 MiB)"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_in_hex_or_base32() {
        let hex = "cfe1119f124881ca70f7306f32e292194c88c195";
        for text in [
            hex,
            "Z7QRDHYSJCA4U4HXGBXTFYUSDFGIRQMV",
            "z7qrdhysjca4u4hxgbxtfyusdfgirqmv",
            " Z7QRDHYSJCA4U4HXGBXTFYUSDFGIRQMV\n",
        ] {
            let source = from_text(text)
                .and_then(Result::ok)
                .unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                source.text.as_deref(),
                Some(hex),
                "the daemon gets hex: {text}"
            );
            assert!(
                matches!(source.link, Link::Magnet { info_hash, .. } if info_hash.as_string() == hex)
            );
        }
        assert!(from_text("not a hash").is_none());
        assert!(from_text(&"0".repeat(39)).is_none());
    }

    #[test]
    fn base32_magnets_keep_their_text() {
        let magnet = "magnet:?xt=urn:btih:Z7QRDHYSJCA4U4HXGBXTFYUSDFGIRQMV&dn=x";
        let source = from_text(magnet)
            .and_then(Result::ok)
            .unwrap_or_else(|| panic!("{magnet}"));
        assert_eq!(source.text.as_deref(), Some(magnet));
        assert!(
            matches!(source.link, Link::Magnet { info_hash, .. } if info_hash.as_string().starts_with("cfe1119f"))
        );
    }

    #[tokio::test]
    async fn file_errors_name_the_path() {
        let err = read("/nonexistent/x.torrent", None)
            .await
            .err()
            .unwrap_or_default();
        assert!(
            err.starts_with("cannot read /nonexistent/x.torrent: "),
            "{err}"
        );
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let page = dir.path().join("page.torrent");
        std::fs::write(&page, "<html>").unwrap_or_else(|e| panic!("{e}"));
        let err = read(&page.display().to_string(), None)
            .await
            .err()
            .unwrap_or_default();
        assert!(err.ends_with("is not a .torrent file"), "{err}");
    }

    /// A local server answering every GET with a tiny `.torrent`, and the
    /// number of connections it has taken.
    async fn indexer() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let server = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let url = format!(
            "http://{}/a.torrent",
            server.local_addr().unwrap_or_else(|e| panic!("{e}"))
        );
        let taken = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&taken);
        tokio::spawn(async move {
            while let Ok((mut conn, _)) = server.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                let mut request = [0; 1024];
                let _ = conn.read(&mut request).await;
                let _ = conn
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nde",
                    )
                    .await;
            }
        });
        (url, taken)
    }

    /// Without an egress a URL is fetched directly, by a daemon client and by
    /// a one-shot command alike.
    #[tokio::test]
    async fn urls_are_fetched_directly_without_an_egress() {
        let (url, taken) = indexer().await;
        for cfg in [None, Some(&EngineConfig::default())] {
            let source = read(&url, cfg).await.unwrap_or_else(|e| panic!("{e}"));
            assert!(matches!(source.link, Link::Torrent(bytes) if bytes == b"de"));
        }
        assert_eq!(taken.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    /// `info` and `stream` fetch a URL only as their egress says: an
    /// unreachable proxy, an address of the other family or a missing
    /// interface fails the fetch, and the indexer is never contacted directly.
    #[cfg(feature = "proxy")]
    #[tokio::test]
    async fn urls_are_fetched_only_through_the_egress() {
        use std::net::{Ipv4Addr, Ipv6Addr};

        use seedpipe_wire::{Egress, Socks5Proxy};
        let (url, taken) = indexer().await;
        let fetch = |egress: Egress| {
            let url = url.clone();
            async move {
                let cfg = EngineConfig {
                    egress: Some(egress),
                    ..EngineConfig::default()
                };
                read(&url, Some(&cfg)).await.map(|source| source.link)
            }
        };
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("{e}"));
        let proxy = format!(
            "socks5://{}",
            closed.local_addr().unwrap_or_else(|e| panic!("{e}"))
        );
        drop(closed);
        let proxy = Socks5Proxy::parse(&proxy).unwrap_or_else(|e| panic!("{e}"));
        for (egress, why) in [
            (Egress::Socks5(proxy), "an unreachable proxy"),
            (
                Egress::Address(Ipv6Addr::LOCALHOST.into()),
                "an IPv6 source",
            ),
            (
                Egress::Interface("seedpipe-none0".into()),
                "a missing interface",
            ),
            (Egress::Interface("tun\0".into()), "a NUL in the name"),
        ] {
            let err = fetch(egress).await.err().unwrap_or_default();
            assert!(
                err.starts_with(&format!("cannot fetch {url}: ")),
                "{why}: {err}"
            );
        }
        assert_eq!(
            taken.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "never directly"
        );
        let link = fetch(Egress::Address(Ipv4Addr::LOCALHOST.into())).await;
        assert!(
            matches!(link, Ok(Link::Torrent(bytes)) if bytes == b"de"),
            "from the bound address"
        );
        assert_eq!(taken.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn sources_versus_names() {
        assert!(is_source("-") && is_source("magnet:?xt=x") && is_source("HTTPS://x/a.torrent"));
        assert!(!is_source("the show") && !is_source("cdcd"));
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let named = dir.path().join("movie");
        std::fs::write(&named, "d").unwrap_or_else(|e| panic!("{e}"));
        assert!(
            !is_source(&named.display().to_string()),
            "only a .torrent file is a source"
        );
        let torrent = dir.path().join("movie.torrent");
        std::fs::write(&torrent, "d").unwrap_or_else(|e| panic!("{e}"));
        assert!(is_source(&torrent.display().to_string()));
    }
}
