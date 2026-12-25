//! Source rules from DESIGN §5 that clippy cannot express, checked by scanning
//! the workspace's production sources (`src/` of every crate and module, and of
//! the binary). Test code is skipped: `tests/` directories, `tests.rs` files and
//! everything from a `#[cfg(test)]` module to the end of its file (test modules
//! sit at the end of their file throughout this tree).
//!
//! - No `block_in_place` anywhere: it stalls a runtime worker.
//! - No `spawn_blocking` outside [`SPAWN_BLOCKING_ALLOWED`] (crates, modules and
//!   the binary). Each entry is blocking I/O that must not run on the runtime;
//!   a new call site needs its own entry and reason.
//! - No unbounded channels in production code: every queue has a bound.

use std::path::{Path, PathBuf};

/// Files allowed to call `spawn_blocking`, and how many times.
const SPAWN_BLOCKING_ALLOWED: &[(&str, usize, &str)] = &[
    (
        "crates/engine/src/persist.rs",
        1,
        "MetaStore reads and writes (redb fsyncs)",
    ),
    (
        "crates/engine/src/lib.rs",
        4,
        "known-peer list and saved DHT nodes, read and written in the MetaStore",
    ),
    (
        "crates/engine/src/listen.rs",
        2,
        "the kept automatic peer port, read and written in the MetaStore",
    ),
    (
        "crates/engine/src/blocklist.rs",
        1,
        "the IP blocklist file, read and parsed once on first use",
    ),
    (
        "crates/engine/src/network.rs",
        1,
        "listing interface addresses (getifaddrs, GetAdaptersAddresses on Windows)",
    ),
    (
        "crates/discovery/src/lsd.rs",
        1,
        "listing interface addresses after a network change, as in engine/src/network.rs",
    ),
    (
        "crates/httpd/src/dlna/mod.rs",
        1,
        "DLNA Browse: sorting a library or a large torrent's file list, two at a time",
    ),
    (
        "crates/httpd/src/network_access.rs",
        2,
        "network access settings load and save in the MetaStore",
    ),
    (
        "crates/httpd/src/settings_api.rs",
        2,
        "engine settings load and save in the MetaStore",
    ),
    (
        "crates/httpd/src/web_ui/mod.rs",
        1,
        "web console state save in the MetaStore",
    ),
    (
        "crates/httpd/src/posters.rs",
        1,
        "the TMDB key loads and saves in the MetaStore",
    ),
    (
        "crates/httpd/src/web_ui/settings.rs",
        2,
        "web console settings load and save in the MetaStore",
    ),
    (
        "bin/seedpipe/src/main.rs",
        1,
        "the CLI's file prompt reads a line from stdin",
    ),
    (
        "bin/seedpipe/src/source.rs",
        1,
        "a .torrent piped on stdin (`-`), read up to its size cap",
    ),
];

/// Constructors and types of unbounded channels (tokio, futures, crossbeam,
/// flume); std's argument-less `mpsc::channel` is [`std_channels`].
const UNBOUNDED: &[&str] = &[
    "unbounded_channel",
    "UnboundedSender",
    "UnboundedReceiver",
    "mpsc::unbounded",
    "channel::unbounded",
    "flume::unbounded",
];

/// Calls of `mpsc::channel` without a capacity (std's unbounded channel, with
/// or without a turbofish); tokio's `mpsc::channel(n)` takes one.
fn std_channels(code: &str) -> usize {
    code.match_indices("mpsc::channel")
        .filter(|(at, name)| {
            let mut rest = &code[at + name.len()..];
            if let Some(generic) = rest.strip_prefix("::<") {
                let mut depth = 1;
                let Some(end) = generic.find(|c| {
                    match c {
                        '<' => depth += 1,
                        '>' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                }) else {
                    return false;
                };
                rest = &generic[end + 1..];
            }
            rest.trim_start().starts_with("()")
        })
        .count()
}

/// `use` declarations that bring std's `channel` (or all of `std::sync::mpsc`)
/// into scope, so a bare `channel()` call is std's unbounded one.
fn std_channel_imports(code: &str) -> usize {
    let word = |s: &str, w: &str| {
        s.match_indices(w).any(|(at, _)| {
            let ident = |c: char| c.is_alphanumeric() || c == '_';
            !s[..at].ends_with(ident) && !s[at + w.len()..].starts_with(ident)
        })
    };
    code.match_indices("use ")
        .filter(|(at, _)| {
            let before = code[..*at].trim_end_matches("pub(crate) ");
            let before = before.trim_end_matches("pub ");
            before.is_empty() || before.ends_with('\n')
        })
        .filter(|(at, _)| {
            let rest = &code[at + 4..];
            let tree = rest[..rest.find(';').unwrap_or(rest.len())]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            tree.starts_with("std::sync::")
                && word(&tree, "mpsc")
                && (word(&tree, "channel") || tree.contains("mpsc::*"))
        })
        .count()
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Production `.rs` files under each `src/` of `dirs`, as repo-relative paths
/// with `/` separators.
fn sources(dirs: &[&str]) -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n != "tests") {
                    walk(&path, out);
                }
            } else if path.extension().is_some_and(|e| e == "rs")
                && path.file_name().is_some_and(|n| n != "tests.rs")
            {
                out.push(path);
            }
        }
    }
    let root = root();
    let mut files = Vec::new();
    for dir in dirs {
        let Ok(crates) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for krate in crates.flatten() {
            walk(&krate.path().join("src"), &mut files);
        }
    }
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let rel = path
                .strip_prefix(&root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            Some((rel, production(&text)))
        })
        .collect()
}

/// The code of `text` before its first `#[cfg(test)]` module, without `//`
/// comments.
fn production(text: &str) -> String {
    let mut out = String::new();
    let mut cfg_test = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#[cfg(test)]") {
            cfg_test = true;
            continue;
        }
        if cfg_test && trimmed.starts_with("#[") {
            continue;
        }
        if cfg_test
            && (trimmed.starts_with("mod ") || trimmed.starts_with("pub(crate) mod "))
            && trimmed.ends_with('{')
        {
            break;
        }
        cfg_test = false;
        let code = trimmed.split("//").next().unwrap_or_default();
        out.push_str(code);
        out.push('\n');
    }
    out
}

fn count(code: &str, needle: &str) -> usize {
    code.matches(needle).count()
}

#[test]
fn no_block_in_place() {
    let hits: Vec<_> = sources(&["crates", "modules", "bin"])
        .into_iter()
        .filter(|(_, code)| count(code, "block_in_place") > 0)
        .map(|(path, _)| path)
        .collect();
    assert!(hits.is_empty(), "block_in_place in {hits:?}");
}

#[test]
fn spawn_blocking_only_where_allowed() {
    let files = sources(&["crates", "modules", "bin"]);
    assert!(
        files.len() > 50,
        "the scan found only {} files: wrong root?",
        files.len()
    );
    let mut problems = Vec::new();
    for (path, code) in &files {
        let found = count(code, "spawn_blocking");
        let allowed = SPAWN_BLOCKING_ALLOWED
            .iter()
            .find(|(p, ..)| p == path)
            .map_or(0, |(_, n, _)| *n);
        if found != allowed {
            problems.push(format!(
                "{path}: {found} spawn_blocking call(s), {allowed} allowed"
            ));
        }
    }
    for (path, ..) in SPAWN_BLOCKING_ALLOWED {
        if !files.iter().any(|(p, _)| p == path) {
            problems.push(format!("{path}: allowed but not found"));
        }
    }
    assert!(
        problems.is_empty(),
        "update SPAWN_BLOCKING_ALLOWED with a reason, or move the work off the runtime another way:\n{}",
        problems.join("\n")
    );
}

#[test]
fn no_unbounded_channels() {
    let mut hits = Vec::new();
    for (path, code) in sources(&["crates", "modules", "bin"]) {
        for needle in UNBOUNDED {
            if count(&code, needle) > 0 {
                hits.push(format!("{path}: {needle}"));
            }
        }
        if std_channels(&code) + std_channel_imports(&code) > 0 {
            hits.push(format!("{path}: std::sync::mpsc::channel"));
        }
    }
    assert!(hits.is_empty(), "unbounded channels:\n{}", hits.join("\n"));
}

#[test]
fn scanner_skips_tests_and_comments() {
    let text = "fn a() { tokio::task::spawn_blocking(f); }\n\
                // spawn_blocking in a comment\n\
                let x = 1; // block_in_place\n\
                #[cfg(test)]\n\
                #[allow(clippy::unwrap_used)]\n\
                mod tests {\n\
                    fn b() { tokio::task::spawn_blocking(g); }\n\
                }\n";
    let code = production(text);
    assert_eq!(count(&code, "spawn_blocking"), 1);
    assert_eq!(count(&code, "block_in_place"), 0);
    // A cfg(test) item that is not a module does not end the scan.
    let code = production("#[cfg(test)]\nfn helper() {}\nfn c() { block_in_place(h) }\n");
    assert_eq!(count(&code, "block_in_place"), 1);
    assert_eq!(std_channels("let (a, b) = std::sync::mpsc::channel();"), 1);
    assert_eq!(std_channels("mpsc::channel::<Vec<(u8, u16)>>()"), 1);
    assert_eq!(std_channels("mpsc::channel(16)"), 0);
    assert_eq!(
        std_channels("mpsc::channel::<(SocketAddr, Option<u8>)>(QUEUE)"),
        0
    );
    assert_eq!(std_channels("mpsc::sync_channel(2)"), 0);
    for import in [
        "use std::sync::mpsc::{channel, Sender};\nlet (tx, rx) = channel();",
        "use std::sync::mpsc::channel;",
        "pub(crate) use std::sync::{\n    Arc,\n    mpsc::{self, channel as queue},\n};",
        "use std::sync::mpsc::*;",
    ] {
        assert_eq!(std_channel_imports(&production(import)), 1, "{import}");
    }
    for import in [
        "use std::sync::mpsc::{sync_channel, Receiver};",
        "use std::sync::{Arc, mpsc};",
        "use tokio::sync::mpsc::channel;",
        "use crossbeam::channel;",
    ] {
        assert_eq!(std_channel_imports(&production(import)), 0, "{import}");
    }
    assert!(
        UNBOUNDED
            .iter()
            .any(|n| "mpsc::unbounded_channel::<u8>()".contains(n))
    );
}

/// Normal (not dev or build) dependencies of a crate, from its manifest:
/// `[dependencies]`, `[target.'…'.dependencies]` and `[dependencies.NAME]`.
fn dependencies(manifest: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root().join(manifest)).unwrap_or_default();
    let mut deps = Vec::new();
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            let header = header.trim_end_matches(']');
            let table = header.rsplit_once('.').map_or(header, |(_, last)| last);
            inside = header == "dependencies" || table == "dependencies";
            if let Some(name) = header.strip_prefix("dependencies.") {
                deps.push(name.to_owned());
            }
            continue;
        }
        if inside && let Some((key, _)) = line.split_once('=') {
            let key = key.trim();
            if !key.is_empty() && !key.starts_with('#') {
                deps.push(key.split('.').next().unwrap_or(key).to_owned());
            }
        }
    }
    deps
}

/// DESIGN §3: the layering between crates.
#[test]
fn dependency_rules() {
    let only = |manifest: &str, allowed: &[&str]| {
        let extra: Vec<_> = dependencies(manifest)
            .into_iter()
            .filter(|d| !allowed.contains(&d.as_str()))
            .collect();
        assert!(extra.is_empty(), "{manifest} must not depend on {extra:?}");
    };
    only("crates/types/Cargo.toml", &[]);
    only("crates/sched/Cargo.toml", &["seedpipe-types", "smallvec"]);
    only(
        "crates/store/Cargo.toml",
        &[
            "seedpipe-types",
            "arc-swap",
            "bytes",
            "librqbit-sha1-wrapper",
            "libc",
            "windows-sys",
            "sha1_smol",
            "loom",
        ],
    );
    let above_wire = [
        "seedpipe-engine",
        "seedpipe-httpd",
        "seedpipe-store",
        "seedpipe-sched",
    ];
    for manifest in ["crates/wire/Cargo.toml", "crates/discovery/Cargo.toml"] {
        let deps = dependencies(manifest);
        assert!(!deps.is_empty(), "{manifest}: no dependencies read");
        let found: Vec<_> = deps
            .iter()
            .filter(|d| above_wire.contains(&d.as_str()))
            .collect();
        assert!(found.is_empty(), "{manifest} must not depend on {found:?}");
    }
    // Modules use the public APIs of engine and httpd only.
    let public = ["seedpipe-engine", "seedpipe-httpd", "seedpipe-types"];
    let mut modules = 0;
    for dir in std::fs::read_dir(root().join("modules"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let manifest = format!("modules/{}/Cargo.toml", dir.file_name().to_string_lossy());
        let internal: Vec<_> = dependencies(&manifest)
            .into_iter()
            .filter(|d| d.starts_with("seedpipe-") && !public.contains(&d.as_str()))
            .collect();
        assert!(
            internal.is_empty(),
            "{manifest} must not depend on {internal:?}"
        );
        modules += 1;
    }
    assert!(modules > 0, "no modules found");
}

#[test]
fn manifest_reader() {
    let deps = dependencies("crates/store/Cargo.toml");
    for want in ["seedpipe-types", "arc-swap", "windows-sys", "loom"] {
        assert!(deps.iter().any(|d| d == want), "{want} in {deps:?}");
    }
    assert!(
        !deps.iter().any(|d| d == "proptest"),
        "dev-dependencies skipped"
    );
}
