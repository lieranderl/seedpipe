//! HTTPS end to end on the ring crypto provider: the listener from
//! `tls_acceptor` and a client from `http_client`, which verifies the server
//! against the given root.

#![allow(clippy::unwrap_used)]

/// Self-signed P-256 certificate for 127.0.0.1 and localhost, valid until 2126.
const CERT: &str = "-----BEGIN CERTIFICATE-----
MIIBpDCCAUqgAwIBAgIUIfYbIklGNFf9hVxsGWyw/NoK1ZEwCgYIKoZIzj0EAwIw
GDEWMBQGA1UEAwwNc2VlZHBpcGUgdGVzdDAgFw0yNjEyMDEwODEyNTZaGA8yMTI2
MTEwNzA4MTI1NlowGDEWMBQGA1UEAwwNc2VlZHBpcGUgdGVzdDBZMBMGByqGSM49
AgEGCCqGSM49AwEHA0IABAe2SGt54az6L+3DSBQg/fB6+nxWaCTPCosV9NHgl5rX
+p1rXqt5NZRg/CakvBL8m2nfeYmaxXAZ4B2WkMKAZ9ijcDBuMB0GA1UdDgQWBBSv
Ujx8wpWUXCaRsssjEqqjLXrxmTAaBgNVHREEEzARhwR/AAABgglsb2NhbGhvc3Qw
DAYDVR0TAQH/BAIwADAOBgNVHQ8BAf8EBAMCB4AwEwYDVR0lBAwwCgYIKwYBBQUH
AwEwCgYIKoZIzj0EAwIDSAAwRQIhAO0RNjKbRZLGqwTkiyjJx3Ye+JUSplYbST+H
NIWXnU3RAiBh/OanM6LsUzMM7mp7JyMkWHxwOUSY1fY9jW7X4ChUTg==
-----END CERTIFICATE-----
";

/// The key for [`CERT`]; generated for this test and used nowhere else.
const KEY: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg6PgAF/00Yu61P0av
8CbNYVYjypjuxWjNAAAjhNf4yhihRANCAAQHtkhreeGs+i/tw0gUIP3wevp8Vmgk
zwqLFfTR4Jea1/qda16reTWUYPwmpLwS/Jtp33mJmsVwGeAdlpDCgGfY
-----END PRIVATE KEY-----
";

#[tokio::test]
async fn https_round_trip_on_ring() {
    let dir = std::env::temp_dir().join(format!("seedpipe-tls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert, CERT).unwrap();
    std::fs::write(&key, KEY).unwrap();
    let tls = seedpipe_httpd::tls_acceptor(&cert, &key);
    std::fs::remove_dir_all(&dir).unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = axum::Router::new().route("/", axum::routing::get(|| async { "over TLS" }));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(seedpipe_httpd::serve_tls_router(
        app,
        listener,
        async {
            let _ = stopped.await;
        },
        tls.unwrap(),
    ));

    let root = reqwest::Certificate::from_pem(CERT.as_bytes()).unwrap();
    let client = seedpipe_engine::http_client()
        .tls_certs_only([root])
        .no_proxy()
        .build()
        .unwrap();
    let response = client
        .get(format!("https://127.0.0.1:{port}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "over TLS");

    // A server the root does not vouch for is refused.
    let other = seedpipe_engine::http_client().no_proxy().build().unwrap();
    assert!(
        other
            .get(format!("https://127.0.0.1:{port}/"))
            .send()
            .await
            .is_err()
    );

    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

/// A P-521 key, which ring cannot sign with; generated for this test only.
const P521_KEY: &str = "-----BEGIN PRIVATE KEY-----
MIHuAgEAMBAGByqGSM49AgEGBSuBBAAjBIHWMIHTAgEBBEIA7ErhBT0l05ejwE+Z
lplaolKVaLY3wxWoDLstoZYSmYJA4XvxvMTNcpOg9eROhMQzfdhHhFyP4eGx52tR
SmQrPfWhgYkDgYYABACZzo47rUeVT6VONmxeU6qvFXnDjA8s1yZP/0226N5AggjM
QhFM/ewHDBOnxnqkXndFozpOso/FNvsg2F4INIEPUgBEE9UsMWQaq3J3lgGFvw62
3TtgEfxE+2jHLBzPuT9PsLIh1oJYPXirg+HiDYn+KZ9aQKWU8WVU4dD7yeOX7iLD
eQ==
-----END PRIVATE KEY-----
";

#[test]
fn p521_key_is_refused_with_the_supported_kinds() {
    let dir = std::env::temp_dir().join(format!("seedpipe-tls-p521-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert, CERT).unwrap();
    std::fs::write(&key, P521_KEY).unwrap();
    let result = seedpipe_httpd::tls_acceptor(&cert, &key);
    std::fs::remove_dir_all(&dir).unwrap();

    let message = result.err().unwrap().to_string();
    assert!(
        message.contains("supported keys: RSA, ECDSA P-256 or P-384, Ed25519"),
        "{message}"
    );
}
