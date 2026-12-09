//! Review 3, lens: HTTP auth (item 3) and the CLI token plumbing.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{Router, http::Request, routing::get};
use seedpipe_engine::{Engine, EngineConfig};
use seedpipe_httpd::{Authenticator, TokenAuth};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

fn parts(uri: &str, headers: &[(&str, &str)]) -> axum::http::request::Parts {
    let mut b = Request::builder().uri(uri);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    b.body(()).unwrap().into_parts().0
}

/// `SEEDPIPE_TOKEN=` (set but empty) and `--token=` both reach the CLI as
/// `Some("")` (clap 4.6.10 with `env`), and the CLI builds `TokenAuth::new("")`.
/// That "auth" lets anyone in who appends `?token=` (or sends an empty header).
#[test]
fn empty_token_must_not_admit_empty_credentials() {
    let a = TokenAuth::new("");
    assert!(
        !a.allow(&parts("/stream/x/0?token=", &[])),
        "empty configured token admits `?token=`"
    );
    assert!(!a.allow(&parts("/stream/x/0", &[("x-seedpipe-token", "")])));
    assert!(!a.allow(&parts("/stream/x/0", &[("authorization", "Bearer ")])));
}

/// RFC 7235 §2.1 / RFC 6750: the auth scheme name is case-insensitive.
#[test]
fn bearer_scheme_is_case_insensitive() {
    let a = TokenAuth::new("s3cr3t");
    assert!(a.allow(&parts("/x", &[("authorization", "Bearer s3cr3t")])));
    assert!(
        a.allow(&parts("/x", &[("authorization", "bearer s3cr3t")])),
        "lower-case `bearer` rejected"
    );
    assert!(a.allow(&parts("/x", &[("authorization", "BEARER s3cr3t")])));
}

/// Management only accepts header credentials.
#[test]
fn token_parsing_edges() {
    let a = TokenAuth::new("k");
    assert!(!a.allow(&parts("/x?token=bad&token=k", &[])));
    assert!(!a.allow(&parts("/x/token=k", &[])));
    assert!(!a.allow(&parts("/x?xtoken=k", &[])));
    assert!(!a.allow(&parts("/x?token", &[])));
    assert!(a.allow(&parts("/x", &[("authorization", "Bearer   k  ")])));
}

async fn status(addr: SocketAddr, method: &str, path: &str) -> u16 {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut buf)).await;
    let head = String::from_utf8_lossy(&buf);
    head.split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

async fn spawn(app: Router) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = seedpipe_httpd::serve_router(app, listener, std::future::pending()).await;
    });
    addr
}

/// No request shape reaches a stream handler without the token.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_stream_bypass() {
    let eng = Engine::start(EngineConfig::default()).await;
    let auth: Arc<dyn Authenticator> = Arc::new(TokenAuth::new("k"));
    let addr = spawn(seedpipe_httpd::router_with(eng.clone(), auth)).await;
    let ih = "0123456789abcdef0123456789abcdef01234567";
    for (m, p) in [
        ("GET", format!("/stream/{ih}/0")),
        ("HEAD", format!("/stream/{ih}/0")),
        ("GET", format!("/stream/{ih}/0/a.mp4")),
        ("GET", format!("/stream/{ih}/0/a/b/c")),
        ("HEAD", format!("/stream/{ih}/0/a.mp4")),
        ("GET", format!("/stream/{ih}/0?token=")),
        ("GET", format!("/stream/{ih}/0?token=K")),
    ] {
        assert_eq!(status(addr, m, &p).await, 401, "{m} {p}");
    }
    // Shapes that do not match a route must not reach a handler either.
    for (m, p) in [
        ("GET", format!("/stream/{ih}/0/")),
        ("GET", format!("/%73tream/{ih}/0")),
        ("GET", format!("//stream/{ih}/0")),
        ("GET", format!("/stream/{ih}%2F0")),
        ("POST", format!("/stream/{ih}/0")),
        ("OPTIONS", format!("/stream/{ih}/0")),
    ] {
        let s = status(addr, m, &p).await;
        assert!(!(200..300).contains(&s), "{m} {p} -> {s}");
    }
    assert_eq!(status(addr, "GET", "/healthz").await, 200);
    eng.shutdown().await;
}

/// `router_with` documents "every route except /healthz behind auth", and
/// `router` says modules mount with `merge`; a module merged onto the
/// authenticated router is not covered (route_layer only wraps routes that
/// existed when it was applied).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn protected_module_routes_need_the_token() {
    let eng = Engine::start(EngineConfig::default()).await;
    let auth: Arc<dyn Authenticator> = Arc::new(TokenAuth::new("k"));
    // Module routes are wrapped with `protect` before merging (a layer only covers
    // routes that exist when it is applied).
    let module = seedpipe_httpd::protect(
        Router::new().route("/module/secret", get(|| async { "data" })),
        auth.clone(),
    );
    let app = seedpipe_httpd::router_with(eng.clone(), auth).merge(module);
    let addr = spawn(app).await;
    let s = status(addr, "GET", "/module/secret").await;
    eng.shutdown().await;
    assert_eq!(s, 401, "merged module route served without a token");
}

/// Status of one request with exactly these headers (and an optional body).
async fn status_with(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> u16 {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut buf)).await;
    String::from_utf8_lossy(&buf)
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

fn quiet_engine() -> EngineConfig {
    EngineConfig {
        dht: false,
        listen: None,
        upnp: false,
        ..EngineConfig::default()
    }
}

/// Without a token, any web page the user visits can reach the loopback API: a
/// DNS-rebinding page under its own host name, or a cross-site form (multipart
/// needs no CORS preflight). Both must be refused, while the CLI (no Origin, an
/// IP or localhost Host) and token clients keep working.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_api_refuses_rebinding_and_cross_site_requests() {
    let eng = Engine::start(quiet_engine()).await;
    let addr = spawn(seedpipe_httpd::router(eng.clone())).await;
    let local = addr.to_string();
    let list = "/api/v1/torrents";
    // DNS rebinding: a foreign host name is refused; IP literals and localhost pass.
    for (host, want) in [
        ("evil.example:7373", 403),
        ("evil.example", 403),
        (local.as_str(), 200),
        ("localhost:7373", 200),
        ("[::1]:7373", 200),
        ("192.168.1.20:7373", 200),
    ] {
        let s = status_with(addr, "GET", list, &[("Host", host)], "").await;
        assert_eq!(s, want, "{host}");
    }
    // Playback stays reachable by host name (LAN players).
    let ih = "0123456789abcdef0123456789abcdef01234567";
    let stream = format!("/stream/{ih}/0");
    let s = status_with(addr, "GET", &stream, &[("Host", "tv.lan")], "").await;
    assert_eq!(s, 404);
    // Cross-site state changes are refused, whatever the content type.
    let form = "multipart/form-data; boundary=b";
    let body = "--b\r\nContent-Disposition: form-data; name=\"link\"\r\n\r\n\
                magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567\r\n--b--\r\n";
    for extra in [
        ("Origin", "http://evil.example"),
        ("Origin", "null"),
        ("Origin", "http://localhost:3000"),
        ("Sec-Fetch-Site", "cross-site"),
        ("Sec-Fetch-Site", "same-site"),
    ] {
        let headers = [("Host", local.as_str()), ("Content-Type", form), extra];
        let s = status_with(addr, "POST", list, &headers, body).await;
        assert_eq!(s, 403, "{extra:?}");
    }
    let delete = format!("{list}/{ih}");
    let headers = [("Host", local.as_str()), ("Origin", "http://evil.example")];
    assert_eq!(
        status_with(addr, "DELETE", &delete, &headers, "").await,
        403
    );
    // The CLI (no Origin) and same-origin pages get through to the handler.
    let json = [
        ("Host", local.as_str()),
        ("Content-Type", "application/json"),
    ];
    assert_eq!(status_with(addr, "POST", list, &json, "{}").await, 400);
    let same_origin = format!("http://{local}");
    let headers = [
        ("Host", local.as_str()),
        ("Content-Type", "application/json"),
        ("Origin", same_origin.as_str()),
        ("Sec-Fetch-Site", "same-origin"),
    ];
    assert_eq!(status_with(addr, "POST", list, &headers, "{}").await, 400);
    let headers = [("Host", local.as_str())];
    assert_eq!(
        status_with(addr, "DELETE", &delete, &headers, "").await,
        404
    );
    eng.shutdown().await;

    // A token router answers its clients under any host name.
    let eng = Engine::start(quiet_engine()).await;
    let auth: Arc<dyn Authenticator> = Arc::new(TokenAuth::new("k"));
    let addr = spawn(seedpipe_httpd::router_with(eng.clone(), auth)).await;
    let headers = [("Host", "seedpipe.lan:7373"), ("x-seedpipe-token", "k")];
    assert_eq!(status_with(addr, "GET", list, &headers, "").await, 200);
    eng.shutdown().await;
}
