//! The DLNA server against the real engine and a loopback seeder: Browse
//! lists a series in episode order with its subtitle, and the signed media
//! URLs it hands out stream with DLNA headers.
#![cfg(feature = "dlna")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../../engine/tests/support/mod.rs"]
mod support;

use std::{net::SocketAddr, sync::Arc, time::Duration};

use seedpipe_engine::{AddOptions, Engine, EngineConfig};
use support::{Faults, Fixture, seeder};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

/// One request on a fresh connection: status, head and body (`Connection: close`).
async fn request(addr: SocketAddr, head: &str, body: &str) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{head}\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut buf))
        .await
        .expect("response timed out")
        .unwrap();
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    let head = String::from_utf8_lossy(&buf[..end]).into_owned();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head, buf[end..].to_vec())
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

async fn browse(addr: SocketAddr, id: &str, flag: &str) -> String {
    let body = format!(
        r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1"><ObjectID>{id}</ObjectID><BrowseFlag>{flag}</BrowseFlag><Filter>*</Filter><StartingIndex>0</StartingIndex><RequestedCount>0</RequestedCount><SortCriteria></SortCriteria></u:Browse></s:Body></s:Envelope>"#
    );
    let head = "POST /dlna/cds/control HTTP/1.1\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPACTION: \"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"";
    let (status, _, body) = request(addr, head, &body).await;
    assert_eq!(status, 200);
    // The DIDL-Lite result, unescaped once.
    String::from_utf8(body)
        .unwrap()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// The text of every `<res ...>URL</res>` in a DIDL listing.
fn res_urls(didl: &str) -> Vec<String> {
    didl.split("<res ")
        .skip(1)
        .filter_map(|r| Some(r[r.find('>')? + 1..r.find("</res>")?].to_owned()))
        .collect()
}

#[tokio::test]
async fn a_series_browses_in_episode_order_and_streams_with_dlna_headers() {
    let e10 = support::pattern(30_000, 1);
    let e2 = support::pattern(20_000, 2);
    let srt = b"1\r\n00:00:01,000 --> 00:00:02,000\r\nHi\r\n\r\n".to_vec();
    let named: Vec<(String, u64)> = [
        ("Show S01E10.mkv", e10.len()),
        ("Show S01E2.mkv", e2.len()),
        ("Show S01E2.srt", srt.len()),
    ]
    .iter()
    .map(|(n, l)| (n.to_string(), *l as u64))
    .collect();
    let fx = Fixture::with_data(
        16 * 1024,
        &named,
        [e10.clone(), e2.clone(), srt.clone()].concat(),
    );
    let peers = vec![seeder(&fx, Faults::default()).await];
    let engine = Engine::start(EngineConfig::default()).await;
    let t = engine
        .add(
            fx.meta(),
            AddOptions {
                peers,
                ..AddOptions::default()
            },
        )
        .unwrap();
    let ih = t.info_hash().as_string();
    let server = Arc::new(seedpipe_httpd::DlnaServer::new("seedpipe on test", None).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let SocketAddr::V4(advertised) = addr else {
        unreachable!()
    };
    // What SSDP would advertise; TVs send it as `Host`.
    server.advertise(Some(advertised));
    // DLNA never answers loopback peers: its routes see this connection as
    // one from a TV on the LAN. The management API, on a router that is
    // loopback-only with a token, sees it as it is, and DLNA needs neither.
    let tv: SocketAddr = "192.168.1.20:40000".parse().unwrap();
    let dlna = seedpipe_httpd::with_dlna(axum::Router::new(), engine.clone(), server)
        .layer(axum::Extension(axum::extract::ConnectInfo(tv)));
    let app = seedpipe_httpd::local_control(seedpipe_httpd::router_with(
        engine.clone(),
        Arc::new(seedpipe_httpd::TokenAuth::new("k")),
    ))
    .merge(dlna);
    tokio::spawn(async move {
        let _ = seedpipe_httpd::serve_router(app, listener, std::future::pending()).await;
    });

    let root = browse(addr, "0", "BrowseDirectChildren").await;
    assert!(root.contains(&format!(
        r#"<container id="t/{ih}" parentID="0" restricted="1" searchable="0" childCount="2">"#
    )));
    assert!(!root.contains(r#"id="c""#), "nothing in progress yet");

    let folder = browse(addr, &format!("t/{ih}"), "BrowseDirectChildren").await;
    let e2_at = folder.find("<dc:title>Show S01E2</dc:title>").unwrap();
    let e10_at = folder.find("<dc:title>Show S01E10</dc:title>").unwrap();
    assert!(e2_at < e10_at, "episode order: {folder}");
    assert!(folder.contains("<NumberReturned>2</NumberReturned><TotalMatches>2</TotalMatches>"));
    assert!(folder.contains("http-get:*:video/x-matroska:DLNA.ORG_OP=01;"));
    assert!(folder.contains(r#"<sec:CaptionInfoEx sec:type="srt">"#));
    let urls = res_urls(&folder);
    // E2, its subtitle, E10.
    assert_eq!(urls.len(), 3, "{urls:?}");
    assert!(urls[0].ends_with("/1/Show%20S01E2.mkv") && urls[1].ends_with("/2/Show%20S01E2.srt"));
    let path = |url: &str| {
        url.strip_prefix(&format!("http://{addr}"))
            .unwrap()
            .to_owned()
    };
    assert!(
        !urls[0].contains("playback=") && !urls[0].contains("token"),
        "no management credential"
    );

    let item = browse(addr, &format!("f/{ih}/1"), "BrowseMetadata").await;
    assert!(item.contains(&format!(r#"<item id="f/{ih}/1" parentID="t/{ih}""#)));

    // A byte range of E2, with the headers renderers look for.
    let get = format!(
        "GET {} HTTP/1.1\r\nRange: bytes=100-199\r\ntransferMode.dlna.org: Streaming\r\ngetcaptionInfo.sec: 1",
        path(&urls[0])
    );
    let (status, head, body) = request(addr, &get, "").await;
    assert_eq!(status, 206, "{head}");
    assert_eq!(body, e2[100..200]);
    assert_eq!(header(&head, "transferMode.dlna.org"), Some("Streaming"));
    assert!(
        header(&head, "contentFeatures.dlna.org").is_some_and(|v| v.starts_with("DLNA.ORG_OP=01"))
    );
    assert_eq!(header(&head, "CaptionInfo.sec"), Some(urls[1].as_str()));
    // The subtitle itself, as SRT.
    let (status, head, body) = request(addr, &format!("GET {} HTTP/1.1", path(&urls[1])), "").await;
    assert_eq!(status, 200);
    assert_eq!(body, srt);
    assert_eq!(header(&head, "Content-Type"), Some("text/srt"));
    // HEAD answers without a body.
    let (status, head, _) = request(addr, &format!("HEAD {} HTTP/1.1", path(&urls[2])), "").await;
    assert_eq!(status, 200);
    assert_eq!(
        header(&head, "Content-Length"),
        Some(e10.len().to_string().as_str())
    );

    // A credential for one file does not open another, nor a forged one.
    let swapped = path(&urls[0]).replace("/1/Show", "/0/Show");
    assert_eq!(
        request(addr, &format!("GET {swapped} HTTP/1.1"), "")
            .await
            .0,
        403
    );
    let forged = format!("/dlna/media/9999999999.{}/{ih}/1/x.mkv", "0".repeat(64));
    assert_eq!(
        request(addr, &format!("GET {forged} HTTP/1.1"), "").await.0,
        403
    );
    // The management API stays closed to tokenless requests.
    assert_eq!(
        request(addr, "GET /api/v1/torrents HTTP/1.1", "").await.0,
        401
    );
    engine.shutdown().await;
}
