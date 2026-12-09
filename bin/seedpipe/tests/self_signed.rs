//! `serve --tls-self-signed`: the HTTPS listener serves a certificate kept in
//! the state directory, which a client trusting only that file accepts for
//! 127.0.0.1, and pairing codes name its port and fingerprint.
#![cfg(feature = "persist")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_self_signed_listener_serves_its_kept_certificate() {
    let state =
        std::env::temp_dir().join(format!("seedpipe-self-signed-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    let mut child = Running(
        Command::new(env!("CARGO_BIN_EXE_seedpipe"))
            .args(["serve", "--listen", "127.0.0.1:0", "--no-dht", "--no-upnp"])
            .args(["--https-listen", "127.0.0.1:0", "--tls-self-signed"])
            .args(cfg!(feature = "web-ui").then_some("--web-ui"))
            .env("SEEDPIPE_STATE_DIR", &state)
            .env("SEEDPIPE_TOKEN", "self-signed-test-token")
            .env_remove("SEEDPIPE_CONFIG")
            .env_remove("SEEDPIPE_LAN_CONTROL")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut http = String::new();
    let mut https = String::new();
    stdout.read_line(&mut http).unwrap();
    stdout.read_line(&mut https).unwrap();
    let https = https.trim().to_owned();
    assert!(https.starts_with("https://127.0.0.1:"), "{https:?}");
    let mut stderr = BufReader::new(child.0.stderr.take().unwrap());
    let fingerprint = loop {
        let mut line = String::new();
        assert!(
            stderr.read_line(&mut line).unwrap() > 0,
            "no fingerprint line"
        );
        if let Some((_, fingerprint)) = line.split_once("SHA-256 fingerprint ") {
            assert!(line.contains("a new self-signed certificate"), "{line}");
            break fingerprint.trim().replace(':', "").to_lowercase();
        }
    };
    assert_eq!(fingerprint.len(), 64);

    let pem = std::fs::read(state.join("self-signed-cert.pem")).unwrap();
    let client = seedpipe_engine::http_client()
        .tls_certs_only([reqwest::Certificate::from_pem(&pem).unwrap()])
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let health = client.get(format!("{https}/healthz")).send().await.unwrap();
    assert_eq!(health.status(), 200);
    let issued = client
        .post(format!("{https}/api/v1/pairing"))
        .bearer_auth("self-signed-test-token")
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let issued: serde_json::Value = serde_json::from_str(&issued).unwrap();
    let port: u16 = https.rsplit(':').next().unwrap().parse().unwrap();
    assert_eq!(issued["https_port"], port);
    assert_eq!(issued["tls_fingerprint"], fingerprint.as_str());
    // The console is on the HTTPS listener too (WEB-6).
    if cfg!(feature = "web-ui") {
        let console = client.get(format!("{https}/ui")).send().await.unwrap();
        assert_eq!(console.status(), 200);
        let policy = console.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(policy.contains("media-src 'self'"), "{policy}");
        assert!(
            console
                .text()
                .await
                .unwrap()
                .contains(r#"action="/ui/session""#)
        );
    }
    drop(child);
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn self_signed_needs_an_https_listener_and_no_certificate_files() {
    for args in [
        &["--tls-self-signed"][..],
        &[
            "--tls-self-signed",
            "--https-listen",
            "127.0.0.1:0",
            "--tls-cert",
            "c.pem",
        ],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_seedpipe"))
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--no-state",
                "--no-dht",
                "--no-upnp",
            ])
            .args(args)
            .env_remove("SEEDPIPE_CONFIG")
            .env_remove("SEEDPIPE_TOKEN")
            .env_remove("SEEDPIPE_HTTPS_LISTEN")
            .env_remove("SEEDPIPE_TLS_CERT")
            .env_remove("SEEDPIPE_TLS_KEY")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--tls-self-signed") || stderr.contains("cannot be used with"),
            "{args:?}: {stderr}"
        );
    }
}
