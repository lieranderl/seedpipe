//! What the daemon client says and exits with when things go wrong: an
//! unreachable daemon, a magnet whose metadata is slow, and when `playback`
//! signs its link.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod isolated;

use std::{
    process::Output,
    sync::{Arc, Mutex},
};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A fake daemon: answers each request with `reply(index, "METHOD /path")`
/// (status, extra header lines, body) and records the request lines.
async fn fake_daemon(
    reply: impl Fn(usize, &str) -> (u16, &'static str, String) + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            // The head, then as much body as Content-Length says.
            let head_end = loop {
                let n = socket.read(&mut chunk).await.unwrap_or(0);
                if n == 0 {
                    break None;
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break Some(i + 4);
                }
            };
            let Some(head_end) = head_end else { continue };
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let length: usize = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse().unwrap_or(0))
                })
                .unwrap_or(0);
            while buf.len() < head_end + length {
                let n = socket.read(&mut chunk).await.unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let line = head.lines().next().unwrap_or_default();
            let request = line.rsplit_once(' ').map_or(line, |(r, _)| r).to_owned();
            let index = {
                let mut seen = log.lock().unwrap();
                seen.push(request.clone());
                seen.len() - 1
            };
            let (status, headers, body) = reply(index, &request);
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), seen)
}

async fn seedpipe(args: Vec<String>) -> Output {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_seedpipe"))
        .envs(isolated::env())
        .args(args)
        .env_remove("SEEDPIPE_SERVER")
        .env_remove("SEEDPIPE_TOKEN")
        .output()
        .await
        .unwrap()
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreachable_daemon_names_the_cause_and_how_to_start_it() {
    // Nobody listens on port 1, and it is below the ports the system hands to the
    // tests beside this one. Holding a port without listening is no substitute:
    // macOS then lets a connection time out instead of refusing it.
    let port = 1;
    let out = seedpipe(args(&[
        "ls",
        "--server",
        // The user name and password for a reverse proxy stay out of it.
        &format!("http://me:hunter2@127.0.0.1:{port}"),
    ]))
    .await;
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(69), "{stderr}");
    let server = format!("cannot reach the daemon at http://127.0.0.1:{port}/: ");
    assert!(stderr.contains(&server), "{stderr}");
    assert!(!stderr.contains("hunter2"), "{stderr}");
    assert!(
        stderr.to_ascii_lowercase().contains("refused"),
        "the root cause: {stderr}"
    );
    assert!(stderr.contains("seedpipe serve"), "{stderr}");
}

/// Behind a reverse proxy the address keeps answering once the daemon has
/// gone, with a gateway error: `stop` counts that as stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_behind_a_proxy_sees_the_gateway_error_as_stopped() {
    let (server, seen) = fake_daemon(|_, request| match request {
        "POST /api/v1/shutdown" => (202, "", String::new()),
        _ => (502, "", String::new()),
    })
    .await;
    let started = std::time::Instant::now();
    let out = seedpipe(args(&["stop", "--server", &server])).await;
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("stopped"), "{stderr}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(seen.lock().unwrap().iter().any(|r| r == "GET /healthz"));
}

/// A daemon listening on loopback only has no console a phone can open, so
/// `pair` does not print a LAN address that leads nowhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pair_refuses_a_console_the_lan_cannot_reach() {
    let (server, _) = fake_daemon(|_, _| {
        (
            201,
            "",
            r#"{"code":"ABCD-EFGH","expires_in_secs":300}"#.to_owned(),
        )
    })
    .await;
    let out = seedpipe(args(&["pair", "--server", &server])).await;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{stdout}");
    assert!(stderr.contains("--console-url"), "{stderr}");
    assert!(!stdout.contains("ABCD-EFGH"), "{stdout}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn add_waits_out_slow_metadata_then_exits_tempfail() {
    let (server, seen) = fake_daemon(|index, _| match index {
        0 | 1 => (
            503,
            "Retry-After: 1\r\n",
            r#"{"type":"urn:seedpipe:problem:torrent-unavailable","status":503,"detail":"torrent metadata is still resolving"}"#.to_owned(),
        ),
        _ => (
            504,
            "",
            r#"{"type":"urn:seedpipe:problem:metadata-timeout","status":504,"detail":"no peer sent the torrent's metadata within the metadata timeout"}"#.to_owned(),
        ),
    })
    .await;
    let magnet = format!("magnet:?xt=urn:btih:{}", "ab".repeat(20));
    let out = seedpipe(args(&["add", &magnet, "--server", &server])).await;
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(75), "{stderr}");
    assert!(
        stderr.contains("fetching the torrent's metadata"),
        "{stderr}"
    );
    assert!(
        stderr.contains("504") && stderr.contains("metadata timeout"),
        "{stderr}"
    );
    assert_eq!(seen.lock().unwrap().len(), 3, "retried both 503s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn playback_signs_its_link_after_buffering() {
    let hash = "cd".repeat(20);
    let (server, seen) = fake_daemon(|index, request| {
        if request.ends_with("/playback") {
            let path = format!(r#"{{"path":"/stream/{}/0/a.mkv?playback={index}","expires_in_seconds":60}}"#, "cd".repeat(20));
            (200, "", path)
        } else {
            let ready = r#"{"ready_bytes":10,"target_bytes":10,"percent":100,"ready":true,"health":"ok","needed_bytes_per_sec":null,"download_bytes_per_sec":0}"#;
            (200, "", ready.to_owned())
        }
    })
    .await;
    let out = seedpipe(args(&[
        "playback",
        &hash,
        "--file",
        "0",
        "--prebuffer",
        "5",
        "--server",
        &server,
    ]))
    .await;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen = seen.lock().unwrap().clone();
    let last = seen.len() - 1;
    assert!(seen[last].ends_with("/playback"), "signed last: {seen:?}");
    assert!(
        seen[..last].iter().any(|r| r.ends_with("/prebuffer")),
        "{seen:?}"
    );
    assert!(
        stdout.trim().ends_with(&format!("playback={last}")),
        "the fresh link: {stdout}"
    );
}
