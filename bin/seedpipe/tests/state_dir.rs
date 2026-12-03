//! CDX-4: an explicit state directory that cannot be opened stops `serve`; a
//! default one that cannot be opened leaves it running without a store, and the
//! status report, settings and `/metrics` say so.
#![cfg(feature = "persist")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod isolated;

use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

/// A regular file: unusable as a directory (nothing can be created below it).
fn not_a_dir(name: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("seedpipe-statedir-{}-{name}", std::process::id()));
    std::fs::write(&path, b"not a directory").unwrap();
    path
}

fn serve(extra: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seedpipe"));
    command.envs(isolated::env());
    command
        .args(["serve", "--listen", "127.0.0.1:0", "--no-dht", "--no-upnp"])
        .args(extra)
        .env_remove("SEEDPIPE_STATE_DIR")
        .env_remove("SEEDPIPE_CONFIG")
        .env_remove("SEEDPIPE_TOKEN")
        .env_remove("SEEDPIPE_LAN_CONTROL")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn an_unusable_explicit_state_dir_stops_serve() {
    let file = not_a_dir("explicit");
    let dir = file.join("state");
    let mut child = Running(
        serve(&["--state-dir", dir.to_str().unwrap()])
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "serve kept running without its state store"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(!status.success());
    let mut stderr = String::new();
    std::io::Read::read_to_string(child.0.stderr.as_mut().unwrap(), &mut stderr).unwrap();
    assert!(stderr.contains("state store"), "stderr: {stderr}");
    let _ = std::fs::remove_file(file);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unusable_default_state_dir_is_reported() {
    let home = not_a_dir("home");
    let mut child = Running(
        serve(&[])
            .env("HOME", &home)
            .env("LOCALAPPDATA", &home)
            .env_remove("XDG_STATE_HOME")
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let base = line.trim().to_owned();
    assert!(
        base.starts_with("http://"),
        "unexpected first line {line:?}"
    );
    let client = seedpipe_engine::http_client().build().unwrap();
    let get = |path: &str| client.get(format!("{base}{path}")).send();

    let status: serde_json::Value =
        serde_json::from_str(&get("/api/v1/status").await.unwrap().text().await.unwrap()).unwrap();
    assert_eq!(status["persistence"]["enabled"], false);
    assert_eq!(status["persistence"]["status"], "error");
    assert!(
        status["persistence"]["error"]
            .as_str()
            .is_some_and(|e| !e.is_empty())
    );

    let settings: serde_json::Value =
        serde_json::from_str(&get("/api/v1/settings").await.unwrap().text().await.unwrap())
            .unwrap();
    assert_eq!(settings["persisted"], false);
    assert!(settings["persistence_error"].as_str().is_some());

    let metrics = get("/metrics").await.unwrap().text().await.unwrap();
    assert!(
        metrics.contains("\nseedpipe_persistence_enabled{reason=\"error\"} 0\n"),
        "{metrics}"
    );
    // Liveness is unchanged.
    assert_eq!(get("/healthz").await.unwrap().status(), 200);
    drop(child);
    let _ = std::fs::remove_file(home);
}

/// The base URL a `serve` child prints first.
fn base_url(child: &mut Running) -> String {
    let mut line = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    line.trim().to_owned()
}

/// `/metrics` names the free space of the state directory (which remote
/// `seedpipe doctor` checks), and nothing when there is no store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metrics_report_state_directory_space() {
    let state = tempfile::tempdir().unwrap();
    let client = seedpipe_engine::http_client().build().unwrap();
    let scrape = async |child: &mut Running| {
        let base = base_url(child);
        let page = client.get(format!("{base}/metrics")).send().await.unwrap();
        page.text().await.unwrap()
    };
    let mut child = Running(
        serve(&["--state-dir", state.path().to_str().unwrap()])
            .spawn()
            .unwrap(),
    );
    let metrics = scrape(&mut child).await;
    let free = metrics
        .lines()
        .find_map(|l| l.strip_prefix("seedpipe_host_state_free_bytes "))
        .unwrap_or_else(|| panic!("no state free space in {metrics}"));
    assert!(free.parse::<f64>().is_ok_and(|v| v > 0.0), "{free}");
    drop(child);

    let mut child = Running(serve(&["--no-state"]).spawn().unwrap());
    let metrics = scrape(&mut child).await;
    assert!(!metrics.contains("seedpipe_host_state_free_bytes"));
}
