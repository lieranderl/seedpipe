//! `.torrent` links fetched by the server: an add or play whose `link` is an
//! `http(s)` URL (an indexer's download link, as search apps such as Lampa,
//! Jackett and Prowlarr hand out). The page that holds such a link usually
//! cannot fetch it itself: indexers send no CORS headers.
//!
//! Only requests the API admitted reach this (a token, or a loopback client
//! of a tokenless server), so the URL is the caller's own. The answer is never
//! passed back: a fetch either yields a torrent or fails with the HTTP status
//! or a short reason, so the server cannot be used to read other hosts' pages.
//! Indexers often redirect a download link to a magnet; that redirect ends the
//! fetch and the magnet is used.
//!
//! Every hop may reach only public addresses (NEW-API-2) and the hosts and
//! subnets listed with `--fetch-allow`, unless the server was started with
//! `--fetch-private`: the engine picks the client for each URL
//! ([`Engine::link_client`]), and that client checks the addresses a name
//! resolves to as it connects.

use std::time::Duration;

use axum::http::{StatusCode, header};
use seedpipe_engine::fetch_guard::PrivateAddress;
use seedpipe_engine::{Engine, Link};
use tokio::sync::Semaphore;

use crate::problem::Problem;

/// Largest `.torrent` accepted: the CLI's limit for one it fetches.
const MAX_TORRENT: usize = 16 << 20;

/// How long a fetch may take in all (a wait for a turn included), before the
/// add waits for metadata.
const FETCH_TIMEOUT: Duration = Duration::from_secs(20);

/// Redirects followed before giving up (a magnet ends the chain at once).
const MAX_REDIRECTS: usize = 5;

/// Fetches at once: each holds up to [`MAX_TORRENT`] while it downloads, so on
/// a TV with a small cache two is the most worth paying for. Others wait.
static FETCHES: Semaphore = Semaphore::const_new(2);

/// Whether `link` is an `http(s)` URL the server would fetch.
pub(crate) fn is_url(link: &str) -> bool {
    let lower = link.get(..8).unwrap_or(link).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

const fn failed(detail: &'static str) -> Problem {
    Problem::new(StatusCode::BAD_GATEWAY, "torrent-fetch-failed", detail)
}

const PRIVATE: Problem = failed(
    "the .torrent link leads to a loopback or LAN address, which this server fetches only from hosts and subnets listed with --fetch-allow, or from any with --fetch-private",
);

/// Whether `error` came from refusing a non-public address.
fn refused(error: &reqwest::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = source {
        if error.is::<PrivateAddress>() {
            return true;
        }
        source = error.source();
    }
    false
}

/// The client for a request to `url`, whose host may be fetched.
fn client_for(engine: &Engine, url: &url::Url) -> Result<reqwest::Client, Problem> {
    engine.link_client(url).ok_or(PRIVATE)?.map_err(|error| {
        tracing::warn!(%error, "no HTTP client for .torrent links");
        failed("this server cannot fetch .torrent links over its configured network path")
    })
}

/// Where the `redirects`th redirect, to `location`, leads from `url`: an
/// HTTP(S) URL, within [`MAX_REDIRECTS`].
fn next_hop(url: &url::Url, location: &str, redirects: usize) -> Result<url::Url, Problem> {
    url.join(location)
        .ok()
        .filter(|next| matches!(next.scheme(), "http" | "https") && redirects <= MAX_REDIRECTS)
        .ok_or(failed(
            "the .torrent link made too many redirects, or one off HTTP",
        ))
}

/// GET `url` and read it as a `.torrent`, or as the magnet it redirects to.
/// The request leaves through the engine's HTTP client, so only as its egress
/// allows (`--proxy`, `--bind-interface`, `--bind-address`), or not at all.
pub(crate) async fn fetch(engine: &Engine, url: &str) -> Result<Link, Problem> {
    let mut url = url::Url::parse(url).map_err(|_| crate::api::BAD_LINK)?;
    if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
        return Err(crate::api::BAD_LINK);
    }
    // Credentials in the URL would be sent on; a link from a search result
    // never needs them.
    if !url.username().is_empty() || url.password().is_some() {
        return Err(crate::api::BAD_LINK);
    }
    let mut client = client_for(engine, &url)?;
    let deadline = tokio::time::Instant::now() + FETCH_TIMEOUT;
    let _permit = tokio::time::timeout_at(deadline, FETCHES.acquire())
        .await
        .map_err(|_| failed("too many .torrent fetches at once; try again"))?
        .map_err(|_| failed("fetching .torrent files is shut down"))?;
    // The client follows no redirects: each is checked here, so the chain
    // stays on HTTP(S) and a magnet ends it.
    let mut redirects = 0;
    let mut response = loop {
        let response = client
            .get(url.clone())
            .timeout(deadline.saturating_duration_since(tokio::time::Instant::now()))
            .header(header::ACCEPT, "application/x-bittorrent, */*;q=0.1")
            .send()
            .await
            .map_err(|error| {
                if refused(&error) {
                    return PRIVATE;
                }
                failed(if error.is_timeout() {
                    "the .torrent link did not answer in time"
                } else {
                    "the .torrent link could not be reached"
                })
            })?;
        if !response.status().is_redirection() {
            break response;
        }
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or(failed("the .torrent link redirected nowhere"))?;
        if location.starts_with("magnet:") {
            return crate::api::remote_link(location);
        }
        redirects += 1;
        url = next_hop(&url, location, redirects)?;
        client = client_for(engine, &url)?;
    };
    if !response.status().is_success() {
        return Err(failed("the .torrent link answered with an error status"));
    }
    let too_large = || failed("the .torrent link is larger than a .torrent file can be (16 MiB)");
    let length = response.content_length();
    if length.is_some_and(|n| n > MAX_TORRENT as u64) {
        return Err(too_large());
    }
    // Sized up front when the length is known, so the buffer never doubles
    // past the limit.
    let mut bytes = Vec::with_capacity(length.map_or(0, |n| n as usize));
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| failed("the .torrent download was cut short"))?
    {
        if bytes.len() + chunk.len() > MAX_TORRENT {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    // A bencoded dictionary; an HTML login or error page is not one.
    if bytes.first() != Some(&b'd') {
        return Err(failed(
            "the .torrent link did not answer with a .torrent file",
        ));
    }
    Ok(Link::Torrent(bytes))
}

#[cfg(test)]
mod tests {
    use seedpipe_engine::EngineConfig;

    use super::*;

    #[test]
    fn urls_are_recognised_by_scheme() {
        assert!(is_url("http://indexer.example/dl/1.torrent"));
        assert!(is_url("HTTPS://indexer.example/dl?id=1"));
        assert!(!is_url("magnet:?xt=urn:btih:00"));
        assert!(!is_url("ftp://indexer.example/a.torrent"));
        assert!(!is_url("http"));
    }

    /// Each redirect is checked as the first URL is: an indexer cannot send
    /// the fetch to loopback, the LAN or cloud metadata unless allowed, all of
    /// it or that host.
    #[tokio::test]
    async fn redirects_to_private_hosts_are_refused() {
        let engine = |fetch_private, fetch_allow: &[&str]| {
            Engine::start(EngineConfig {
                fetch_private,
                fetch_allow: fetch_allow
                    .iter()
                    .map(|host| host.parse().unwrap())
                    .collect(),
                dht: false,
                listen: None,
                ..EngineConfig::default()
            })
        };
        let public = engine(false, &[]).await;
        let private = engine(true, &[]).await;
        let listed = engine(false, &["127.0.0.1:9117", "10.0.0.0/24"]).await;
        let from = url::Url::parse("https://indexer.example/dl/1").unwrap();
        let hop = |engine: &Engine, to: &str| {
            client_for(engine, &next_hop(&from, to, 1).unwrap()).map(drop)
        };
        for to in [
            "http://127.0.0.1:9117/api",
            "http://localhost/x",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::ffff:192.168.1.1]/",
            "//10.0.0.1/a.torrent",
        ] {
            assert_eq!(hop(&public, to), Err(PRIVATE), "{to}");
            assert_eq!(hop(&private, to), Ok(()), "with --fetch-private: {to}");
            let expected = if to.contains("127.0.0.1:9117") || to.contains("10.0.0.1") {
                Ok(())
            } else {
                Err(PRIVATE)
            };
            assert_eq!(hop(&listed, to), expected, "with --fetch-allow: {to}");
        }
        assert_eq!(hop(&listed, "http://127.0.0.1:9118/api"), Err(PRIVATE));
        assert_eq!(hop(&public, "/dl/2"), Ok(()));
        assert!(next_hop(&from, "https://mirror.example/1", MAX_REDIRECTS).is_ok());
        assert!(next_hop(&from, "/dl/2", MAX_REDIRECTS + 1).is_err());
        assert!(next_hop(&from, "ftp://mirror.example/1", 1).is_err());
    }
}
