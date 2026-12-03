//! `serve --public-origin` is daemon-wide: its host is answered by tokenless
//! playback like an `--allow-host` name, and a malformed value is named in
//! the error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
};

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(extra: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seedpipe"));
    command
        .args([
            "serve",
            "--no-state",
            "--listen",
            "127.0.0.1:0",
            "--no-dht",
            "--no-upnp",
        ])
        .args(extra)
        .env_remove("SEEDPIPE_CONFIG")
        .env_remove("SEEDPIPE_TOKEN")
        .env_remove("SEEDPIPE_LAN_CONTROL");
    command
}

/// Start `serve` with `extra` and return it with its HTTP address.
fn serve(extra: &[&str]) -> (Running, String) {
    let mut child = Running(
        command(extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let addr = line.trim().strip_prefix("http://").unwrap().to_owned();
    (child, addr)
}

/// The response to `GET path` addressed to `host`.
fn get(addr: &str, host: &str, path: &str) -> String {
    let mut socket = TcpStream::connect(addr).unwrap();
    write!(
        socket,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn the_public_origin_host_is_answered_by_tokenless_playback() {
    let path = "/stream/0123456789abcdef0123456789abcdef01234567/0";
    let (_plain, addr) = serve(&[]);
    let refused = get(&addr, "media.example", path);
    assert!(refused.contains("host-not-allowed"), "{refused}");

    let (_public, addr) = serve(&["--public-origin", "https://media.example:8443"]);
    let answered = get(&addr, "media.example:8443", path);
    assert!(!answered.contains("host-not-allowed"), "{answered}");
    assert!(answered.starts_with("HTTP/1.1 404 "), "{answered}");
    let other = get(&addr, "other.example", path);
    assert!(other.contains("host-not-allowed"), "{other}");
}

#[test]
fn a_malformed_public_origin_is_named() {
    let out = command(&["--public-origin", "https://media.example/path"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("a public origin is"), "{stderr}");
}
