//! `seedpipe service` against stand-in `systemctl` and `launchctl` scripts in a
//! temporary HOME: the files it writes and the commands it runs, without
//! touching the real service manager.
#![cfg(any(target_os = "linux", target_os = "macos"))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{os::unix::fs::PermissionsExt, path::Path, process::Command};

const FAKE: &str = r#"#!/bin/sh
echo "${0##*/} $*" >> "$FAKE_LOG"
case "$*" in
  *is-active*) echo active ;;
  print*) printf '\tstate = running\n' ;;
esac
"#;

fn seedpipe(home: &Path, bin: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_seedpipe"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", bin)
        .env("FAKE_LOG", home.join("calls.log"))
        .output()
        .unwrap()
}

#[test]
fn install_status_and_uninstall_drive_the_service_manager() {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for name in ["systemctl", "launchctl"] {
        let path = bin.join(name);
        std::fs::write(&path, FAKE).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let unit = if cfg!(target_os = "macos") {
        home.path()
            .join("Library/LaunchAgents/io.seedpipe.serve.plist")
    } else {
        home.path().join(".config/systemd/user/seedpipe.service")
    };
    let calls = || std::fs::read_to_string(home.path().join("calls.log")).unwrap_or_default();

    let refused = seedpipe(
        home.path(),
        &bin,
        &["service", "install", "--", "--token", "x"],
    );
    assert!(!refused.status.success());
    assert!(!unit.exists());

    let args = ["service", "install", "--", "--no-dht", "-v"];
    let installed = seedpipe(home.path(), &bin, &args);
    assert!(
        installed.status.success(),
        "{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    let text = std::fs::read_to_string(&unit).unwrap();
    assert!(text.contains("--no-dht"));
    if cfg!(target_os = "macos") {
        assert!(text.contains("<string>serve</string>"));
        assert!(home.path().join("Library/Logs/seedpipe").is_dir());
        assert!(calls().contains("launchctl bootstrap gui/"), "{}", calls());
        assert!(calls().contains(&unit.display().to_string()));
    } else {
        assert!(text.contains("\"serve\" \"--no-dht\" \"-v\""));
        assert!(
            calls().contains(
                "systemctl --user daemon-reload\nsystemctl --user enable seedpipe.service\nsystemctl --user restart seedpipe.service\n"
            ),
            "{}",
            calls()
        );
    }

    let status = seedpipe(home.path(), &bin, &["service", "status"]);
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(status.contains("installed: "), "{status}");
    let running = if cfg!(target_os = "macos") {
        "state: running"
    } else {
        "state: active"
    };
    assert!(status.contains(running), "{status}");

    let removed = seedpipe(home.path(), &bin, &["service", "uninstall"]);
    assert!(removed.status.success());
    assert!(!unit.exists());
    let stopped = if cfg!(target_os = "macos") {
        "launchctl bootout gui/"
    } else {
        "systemctl --user disable --now seedpipe.service"
    };
    assert!(calls().contains(stopped), "{}", calls());
    let status = seedpipe(home.path(), &bin, &["service", "status"]);
    assert!(String::from_utf8_lossy(&status.stdout).starts_with("not installed"));
}
