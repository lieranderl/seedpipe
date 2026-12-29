//! What `serve` prints where: its addresses, then routine lines, on stdout, and
//! only problems on stderr, which OpenWrt's log and others record as errors.
#![cfg(feature = "persist")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod isolated;

#[path = "../../../crates/engine/tests/support/mod.rs"]
mod support;

use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use support::Fixture;

const TOKEN: &str = "serve-output-test-token";

/// A home directory whose per-user config file holds `config`, and that file.
fn home_with_config(config: &str) -> (tempfile::TempDir, PathBuf) {
    let home = tempfile::tempdir().unwrap();
    let dir = if cfg!(target_os = "macos") {
        home.path().join("Library/Application Support/seedpipe")
    } else {
        home.path().join("seedpipe")
    };
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.json");
    std::fs::write(&file, config).unwrap();
    (home, file)
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(home: &Path, args: &[&str]) -> Child {
    command(home, args).spawn().unwrap()
}

fn command(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_seedpipe"));
    command
        .envs(isolated::env().map(|(name, _)| (name, home)))
        .args(["serve", "--listen", "0.0.0.0:0", "--no-dht", "--no-upnp"])
        .args(["--no-natpmp", "--no-update-check"])
        .args(args)
        .env("SEEDPIPE_STATE_DIR", home.join("state"))
        .env_remove("SEEDPIPE_CONFIG")
        .env_remove("SEEDPIPE_TOKEN")
        .env_remove("SEEDPIPE_LAN_CONTROL")
        .env_remove("SEEDPIPE_LOG_LEVEL")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// The first line, which callers read alone, is the address; every other line
/// of a healthy run is on stdout too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_healthy_run_prints_nothing_of_its_own_on_stderr() {
    let (home, config) = home_with_config("{}");
    let mut child = Running(serve(
        home.path(),
        &[
            "--token",
            TOKEN,
            "--lan-control",
            "--https-listen",
            "127.0.0.1:0",
            "--tls-self-signed",
        ],
    ));
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut http = String::new();
    stdout.read_line(&mut http).unwrap();
    let port = http
        .trim()
        .strip_prefix("http://0.0.0.0:")
        .unwrap_or_else(|| panic!("unexpected first line {http:?}"));
    let base = format!("http://127.0.0.1:{port}");

    let client = seedpipe_engine::http_client()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let post = |path: &str, body: Vec<u8>| {
        client
            .post(format!("{base}{path}"))
            .bearer_auth(TOKEN)
            .header("content-type", "application/x-bittorrent")
            .body(body)
            .send()
    };
    let fixture = Fixture::new(256 * 1024, &[1024 * 1024 + 3], 67);
    let torrent = [b"d4:info", &fixture.meta_info[..], b"e"].concat();
    assert_eq!(
        post("/api/v1/torrents", torrent).await.unwrap().status(),
        201
    );
    let restart = post("/api/v1/restart", Vec::new()).await.unwrap();
    assert_eq!(restart.status(), 202);

    // The restarted engine has the torrent from the store, not loaded.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let list = client
            .get(format!("{base}/api/v1/torrents"))
            .bearer_auth(TOKEN)
            .send();
        let all: Vec<serde_json::Value> = list.await.unwrap().json().await.unwrap();
        if all[0]["loaded"] == false {
            break;
        }
        assert!(Instant::now() < deadline, "no restart: {all:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    child.0.kill().unwrap();
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).unwrap();
    let lines: Vec<&str> = rest.lines().collect();

    assert!(lines[0].starts_with("https://127.0.0.1:"), "{lines:#?}");
    assert_eq!(lines[1], format!("seedpipe: config {}", config.display()));
    for part in [
        "; LAN control on; ",
        "all interfaces|on the network at",
        "a new self-signed certificate",
        "restarting the engine",
        "1 stored torrent",
    ] {
        assert!(
            lines
                .iter()
                .any(|line| part.split('|').any(|p| line.contains(p))),
            "no {part:?} in {lines:#?}"
        );
    }
    let mut stderr = String::new();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(!stderr.contains("seedpipe: "), "{stderr}");
}

/// A start that fails has no address to print; the config file it found is
/// named next to the error.
#[test]
fn a_failed_start_prints_only_on_stderr() {
    let (home, config) = home_with_config(r#"{"lan_control": true}"#);
    let out = serve(home.path(), &[]).wait_with_output().unwrap();
    assert!(!out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut lines = stderr.lines();
    assert_eq!(
        lines.next(),
        Some(format!("seedpipe: config {}", config.display()).as_str())
    );
    let error = lines.next().unwrap_or_default();
    assert!(error.contains("requires a token"), "{stderr}");
}

/// Why a start failed is in the log file too, and among the last warnings,
/// which the next run shows.
#[test]
fn a_failed_start_is_in_the_log() {
    let home = tempfile::tempdir().unwrap();
    let log = home.path().join("serve.log");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let https = taken.local_addr().unwrap().to_string();
    let args = ["--token", TOKEN, "--https-listen", &https];
    let args = [&args[..], &["--tls-self-signed", "--log-file"]].concat();
    let args = [&args[..], &[log.to_str().unwrap()]].concat();
    let out = serve(home.path(), &args).wait_with_output().unwrap();
    assert!(!out.status.success());

    let stderr = String::from_utf8_lossy(&out.stderr);
    let why = stderr.trim_end().strip_prefix("seedpipe: ").unwrap();
    assert!(why.contains(&https), "{why}");
    let log = std::fs::read_to_string(log).unwrap();
    assert!(
        log.ends_with(&format!("Z ERROR seedpipe: {why}\n")),
        "{log}"
    );
    let kept = std::fs::read_to_string(home.path().join("state/events.log")).unwrap();
    assert!(
        kept.ends_with(&format!(" ERROR seedpipe: {why}\n")),
        "{kept}"
    );
}

/// What `serve` has to complain about is a line of the log, with its time and
/// level, wherever that goes, and among the last warnings.
#[test]
fn problems_go_to_the_log() {
    for in_file in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("serve.log");
        let mut args = vec!["--lan-control", "--token", "short-1"];
        if in_file {
            args.extend(["--log-file", file.to_str().unwrap()]);
        }
        let mut child = Running(serve(home.path(), &args));
        let mut http = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .read_line(&mut http)
            .unwrap();
        child.0.kill().unwrap();
        let mut stderr = String::new();
        let mut pipe = child.0.stderr.take().unwrap();
        pipe.read_to_string(&mut stderr).unwrap();
        let log = if in_file {
            assert_eq!(stderr, "");
            std::fs::read_to_string(file).unwrap()
        } else {
            stderr
        };
        let problem = "WARN seedpipe::daemon: the token has fewer than 8 characters";
        assert!(log.contains(&format!("Z  {problem}")), "{log}");
        assert!(!log.contains("a random one to use"), "{log}");
        let kept = std::fs::read_to_string(home.path().join("state/events.log")).unwrap();
        assert!(kept.contains(&format!(" {problem}")), "{kept}");
    }
}

/// With `error`, however it is set, `serve` prints its addresses and nothing
/// below an error, while the last warnings are kept as ever; `-v` goes before it.
#[test]
fn only_errors_are_logged_when_asked() {
    let run = |config: &str, variable: &str, args: &[&str], lines: usize| {
        let (home, _) = home_with_config(config);
        let secure = ["--https-listen", "127.0.0.1:0", "--tls-self-signed"];
        let args = [&["--lan-control", "--token", "short-1"], &secure[..], args].concat();
        let mut command = command(home.path(), &args);
        if !variable.is_empty() {
            command.env("SEEDPIPE_LOG_LEVEL", variable);
        }
        let mut child = Running(command.spawn().unwrap());
        let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
        let mut first = String::new();
        for _ in 0..lines {
            stdout.read_line(&mut first).unwrap();
        }
        let kept = home.path().join("state/events.log");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !std::fs::read_to_string(&kept).is_ok_and(|text| text.contains("fewer than 8")) {
            assert!(
                Instant::now() < deadline,
                "no warning in {}",
                kept.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(300));
        child.0.kill().unwrap();
        stdout.read_to_string(&mut first).unwrap();
        let mut stderr = String::new();
        let mut pipe = child.0.stderr.take().unwrap();
        pipe.read_to_string(&mut stderr).unwrap();
        (first, stderr)
    };
    let quiet = [
        run(r#"{"log_level": "error"}"#, "", &[], 2),
        run("{}", "ERROR", &[], 2),
        run(r#"{"log_level": "debug"}"#, "", &["--log-level", "off"], 2),
    ];
    for (stdout, stderr) in quiet {
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 2, "{stdout}");
        assert!(lines[0].starts_with("http://"), "{stdout}");
        assert!(lines[1].starts_with("https://"), "{stdout}");
        assert_eq!(stderr, "");
    }
    let (stdout, stderr) = run(r#"{"log_level": "error"}"#, "off", &["-v"], 3);
    assert!(stdout.contains("; LAN control on; "), "{stdout}");
    assert!(stderr.contains(" WARN seedpipe::daemon: the token has"));
}

/// Where stderr is the systemd journal each line of the log has its severity,
/// the reason a start failed too, and no second time stamp. The variable alone
/// does not make it one.
#[cfg(target_os = "linux")]
#[test]
fn the_journal_gets_the_severity() {
    use std::os::linux::fs::MetadataExt;
    let run = |args: &[&str], elsewhere: bool| {
        let home = tempfile::tempdir().unwrap();
        // The journal is a socket; what counts is the device and inode.
        let path = home.path().join("journal");
        let file = std::fs::File::create(&path).unwrap();
        let at = file.metadata().unwrap();
        let journal = format!("{}:{}", at.st_dev(), at.st_ino() + u64::from(elsewhere));
        let mut child = Running(
            command(home.path(), args)
                .env("JOURNAL_STREAM", journal)
                .stderr(file)
                .spawn()
                .unwrap(),
        );
        let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
        let mut lines = String::new();
        // To the end of a failed start, else to a line after the warning.
        while stdout.read_line(&mut lines).unwrap() > 0 && !lines.contains("LAN control on") {}
        child.0.kill().unwrap();
        assert!(!lines.contains('<'), "{lines}");
        std::fs::read_to_string(path).unwrap()
    };
    let short = ["--lan-control", "--token", "short-1"];
    let problem = "WARN seedpipe::daemon: the token has fewer than 8 characters";
    let log = run(&short, false);
    assert!(log.starts_with(&format!("<4>{problem}")), "{log}");
    let log = run(&short, true);
    assert!(log.contains(&format!("Z  {problem}")), "{log}");
    assert!(!log.contains("<4>"), "{log}");
    let log = run(&["--lan-control"], false);
    assert!(log.starts_with("<3>seedpipe: "), "{log}");
    assert!(log.contains("requires a token"), "{log}");
    // The same where the log itself is elsewhere.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("log");
    let log = run(
        &["--lan-control", "--log-file", file.to_str().unwrap()],
        false,
    );
    assert!(log.starts_with("<3>seedpipe: "), "{log}");
    let log = run(&["--log-level", "loud"], false);
    assert!(log.starts_with("<3>error: invalid value 'loud'"), "{log}");
    assert!(log.lines().all(|line| line.starts_with("<3>")), "{log}");
}
