//! The release workflow's helper scripts (.github/scripts): the version and
//! Android versionCode every artefact carries, the binary-size gate, and the
//! nightly perf gate.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn script(name: &str, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new("bash");
    command
        .arg(root().join(".github/scripts").join(name))
        .args(args)
        .env_remove("GITHUB_STEP_SUMMARY")
        .env_remove("SIZE_GATE_PERCENT");
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `version.sh` on a manifest with this workspace version: (version, code).
fn versions_of(version: &str) -> Option<(String, u64)> {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("Cargo.toml");
    std::fs::write(
        &manifest,
        format!("[package]\nversion = \"9.9.9\"\n\n[workspace.package]\nversion = \"{version}\"\n"),
    )
    .unwrap();
    let out = script("version.sh", &[manifest.to_str().unwrap()], &[]);
    out.status.success().then(|| parse_versions(&stdout(&out)))
}

fn parse_versions(text: &str) -> (String, u64) {
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key} in {text:?}"))
            .to_owned()
    };
    (
        field("version"),
        field("android_version_code").parse().unwrap(),
    )
}

#[test]
fn upgrade_uses_the_previous_stable_release() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stable");
    let previous = |tag: &str| script("previous-release.sh", &[tag, path.to_str().unwrap()], &[]);
    assert!(
        !previous("v1.1.0").status.success(),
        "missing input must fail"
    );
    std::fs::write(
        &path,
        "v1.9.9\nv1.0.0\nv1.0.1\nv1.1.0\nv1.10.0\nv1.2.0-rc.2",
    )
    .unwrap();
    for (tag, expected) in [
        ("v1.0.0", ""),
        ("v1.1.0", "v1.0.1"),
        ("v1.1.0-rc.2", "v1.0.1"),
        ("v1.3.0", "v1.1.0"),
        ("v1.10.0", "v1.9.9"),
    ] {
        let out = previous(tag);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(stdout(&out).trim(), expected, "{tag}");
    }
}

#[test]
fn version_script_reads_the_workspace_version() {
    let out = script("version.sh", &[], &[]);
    assert!(out.status.success(), "{out:?}");
    let (version, code) = parse_versions(&stdout(&out));
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
    // The AndroidManifest carries no version of its own: build.sh injects this
    // code and name, so the workspace version is the only one to bump.
    assert_eq!(versions_of(&version).unwrap().1, code);
}

#[test]
fn android_version_codes_increase_with_every_release() {
    let ordered = [
        "0.1.0",
        "0.1.1",
        "0.2.0-rc.1",
        "0.2.0-rc.2",
        "0.2.0",
        "0.10.0",
        "1.0.0-rc.1",
        "1.0.0",
        "1.0.99",
        "1.999.0",
        "2.0.0",
        "209.999.99",
    ];
    let codes: Vec<u64> = ordered
        .iter()
        .map(|v| versions_of(v).unwrap_or_else(|| panic!("{v} rejected")).1)
        .collect();
    assert_eq!(codes[0], 10_099);
    assert!(codes.windows(2).all(|w| w[0] < w[1]), "{codes:?}");
    // Play's ceiling.
    assert!(*codes.last().unwrap() <= 2_100_000_000);
    for unsupported in [
        "1.2",
        "01.2.3",
        "1.2.3-beta.1",
        "1.2.3-rc.0",
        "1.2.3-rc.99",
        "1.1000.0",
        "1.0.100",
        "210.0.0",
    ] {
        assert!(versions_of(unsupported).is_none(), "{unsupported} accepted");
    }
}

fn gate(dir: &Path, bytes: usize, baseline: &str, envs: &[(&str, &str)]) -> Output {
    let file = dir.join("seedpipe");
    std::fs::write(&file, vec![0u8; bytes]).unwrap();
    let base = dir.join("size-baseline");
    std::fs::write(&base, baseline).unwrap();
    script(
        "size-gate.sh",
        &[
            "x86_64-unknown-linux-musl",
            file.to_str().unwrap(),
            base.to_str().unwrap(),
        ],
        envs,
    )
}

#[test]
fn size_gate_fails_on_growth_over_the_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let baseline = "# comment\naarch64-linux-android 5\nx86_64-unknown-linux-musl 1000\n";
    assert!(gate(dir.path(), 1000, baseline, &[]).status.success());
    assert!(
        gate(dir.path(), 1150, baseline, &[]).status.success(),
        "15% is allowed"
    );
    let over = gate(dir.path(), 1151, baseline, &[]);
    assert!(!over.status.success());
    assert!(
        stdout(&over).contains("::error::x86_64-unknown-linux-musl grew to 1151 bytes"),
        "{over:?}"
    );
    assert!(
        gate(dir.path(), 1151, baseline, &[("SIZE_GATE_PERCENT", "16")])
            .status
            .success()
    );
    let shrunk = gate(dir.path(), 849, baseline, &[]);
    assert!(shrunk.status.success());
    assert!(stdout(&shrunk).contains("::notice::"), "{shrunk:?}");

    let summary = dir.path().join("summary.md");
    let summary_env = [("GITHUB_STEP_SUMMARY", summary.to_str().unwrap())];
    assert!(
        !gate(dir.path(), 2000, baseline, &summary_env)
            .status
            .success()
    );
    assert!(
        gate(dir.path(), 1000, baseline, &summary_env)
            .status
            .success()
    );
    let table = std::fs::read_to_string(&summary).unwrap();
    assert_eq!(table.matches("| Artefact |").count(), 1, "{table}");
    assert!(table.contains("over the +15% limit"), "{table}");
}

#[test]
fn size_gate_warns_without_a_baseline_and_records_one() {
    let dir = tempfile::tempdir().unwrap();
    let missing = gate(dir.path(), 1234, "aarch64-linux-android 5\n", &[]);
    assert!(missing.status.success(), "{missing:?}");
    assert!(
        stdout(&missing).contains("Add \"x86_64-unknown-linux-musl 1234\""),
        "{missing:?}"
    );
    assert!(
        !gate(dir.path(), 10, "x86_64-unknown-linux-musl 1MB\n", &[])
            .status
            .success()
    );

    let file = dir.path().join("seedpipe");
    let base = dir.path().join("size-baseline");
    std::fs::write(
        &base,
        "# sizes\naarch64-linux-android 5\nx86_64-unknown-linux-musl 1\n",
    )
    .unwrap();
    let record = |bytes: usize| {
        std::fs::write(&file, vec![0u8; bytes]).unwrap();
        let out = script(
            "size-gate.sh",
            &[
                "--record",
                "x86_64-unknown-linux-musl",
                file.to_str().unwrap(),
                base.to_str().unwrap(),
            ],
            &[],
        );
        assert!(out.status.success(), "{out:?}");
    };
    record(4321);
    assert_eq!(
        std::fs::read_to_string(&base).unwrap(),
        "# sizes\naarch64-linux-android 5\nx86_64-unknown-linux-musl 4321\n"
    );
    std::fs::write(&base, "# sizes\n").unwrap();
    record(77);
    assert_eq!(
        std::fs::read_to_string(&base).unwrap(),
        "# sizes\nx86_64-unknown-linux-musl 77\n"
    );
}

#[test]
fn size_gate_with_require_fails_without_a_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("seedpipe");
    std::fs::write(&file, vec![0u8; 1234]).unwrap();
    let base = dir.path().join("size-baseline");
    let check = |baseline: &str| {
        std::fs::write(&base, baseline).unwrap();
        script(
            "size-gate.sh",
            &[
                "--require",
                "x86_64-unknown-linux-musl",
                file.to_str().unwrap(),
                base.to_str().unwrap(),
            ],
            &[],
        )
    };
    let missing = check("aarch64-linux-android 5\n");
    assert!(!missing.status.success(), "{missing:?}");
    assert!(
        stdout(&missing).contains("Add \"x86_64-unknown-linux-musl 1234\""),
        "{missing:?}"
    );
    assert!(check("x86_64-unknown-linux-musl 1234\n").status.success());
    assert!(!check("x86_64-unknown-linux-musl 1000\n").status.success());
}

/// The pull-request gate is required, and every release archive and the
/// image carry the license and the notices Apache-2.0 asks to keep.
#[test]
fn release_workflow_ships_the_license_and_requires_the_size_gate() {
    let ci = std::fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert!(
        ci.contains("size-gate.sh --require seedpipe/x86_64-unknown-linux-musl"),
        "ci.yml's size job must fail without a baseline"
    );

    // The root LICENSE is the Apache-2.0 text, the same file the vendored
    // crate ships, and the root NOTICE carries the vendored crate's notice.
    let license = std::fs::read_to_string(root().join("LICENSE")).unwrap();
    let vendored_license =
        std::fs::read_to_string(root().join("vendor/librqbit-bencode/LICENSE")).unwrap();
    assert_eq!(
        license, vendored_license,
        "LICENSE must be the Apache-2.0 text"
    );
    let notice = std::fs::read_to_string(root().join("NOTICE")).unwrap();
    let vendored = std::fs::read_to_string(root().join("vendor/librqbit-bencode/NOTICE")).unwrap();
    assert!(
        notice.contains(vendored.trim()),
        "NOTICE must carry vendor/librqbit-bencode/NOTICE"
    );
    let release = std::fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let archives = release.matches(r#"README.md "dist/$dir/""#).count()
        + release.matches("'README.md',").count();
    assert_eq!(archives, 4, "linux, macos, windows and android packages");
    // Each archive carries the license, the notices and the third-party
    // notices, generated once by the licenses job every packaging job waits for.
    assert_eq!(
        release
            .matches(r#"cp LICENSE NOTICE THIRD-PARTY-LICENSES.txt "dist/$dir/""#)
            .count()
            + release
                .matches("'README.md', 'LICENSE', 'NOTICE', 'THIRD-PARTY-LICENSES.txt' $dir")
                .count(),
        archives
    );
    assert!(release.contains("bash .github/scripts/third-party-licenses.sh"));
    assert_eq!(
        release.matches("needs: [meta, licenses").count(),
        6,
        "linux, macos, windows, android, tv and tv-packages need the licenses job"
    );
    assert_eq!(
        release.matches("name: third-party-licenses").count(),
        7,
        "uploaded once, downloaded by the six packaging jobs"
    );
    // The TV APK must carry all three as assets.
    assert!(release.contains("for asset in LICENSE NOTICE THIRD-PARTY-LICENSES.txt; do"));
    let dockerfile = std::fs::read_to_string(root().join("Dockerfile")).unwrap();
    assert!(
        dockerfile
            .contains("COPY LICENSE NOTICE THIRD-PARTY-LICENSES.txt /usr/share/doc/seedpipe/"),
        "{dockerfile}"
    );
    let formula =
        std::fs::read_to_string(root().join("packaging/homebrew/seedpipe.rb.in")).unwrap();
    assert!(
        formula.contains(
            r#"doc.install "README.md", "HLS.md", "LICENSE", "NOTICE", "THIRD-PARTY-LICENSES.txt""#
        ),
        "{formula}"
    );
    // CI generates the notices too, so an unaccepted license fails a push.
    assert!(ci.contains("bash .github/scripts/third-party-licenses.sh"));
}

/// The quoted strings of the TOML array that starts with `key = [`.
fn toml_list(text: &str, key: &str) -> Vec<String> {
    let start = text
        .find(&format!("\n{key} = ["))
        .unwrap_or_else(|| panic!("no {key} list"));
    let body = &text[start..];
    let body = &body[..body.find(']').unwrap()];
    body.lines()
        .filter_map(|line| {
            let line = line.split('#').next()?.trim();
            Some(line.strip_prefix('"')?.split('"').next()?.to_owned())
        })
        .collect()
}

/// cargo-about accepts exactly the licenses cargo-deny allows, and the one
/// exception (option-ext's MPL-2.0) in both.
#[test]
fn about_accepts_what_deny_allows() {
    let deny = std::fs::read_to_string(root().join("deny.toml")).unwrap();
    let about = std::fs::read_to_string(root().join("about.toml")).unwrap();
    let allowed = toml_list(&deny, "allow");
    assert!(allowed.contains(&"MIT".to_owned()), "{allowed:?}");
    assert_eq!(toml_list(&about, "accepted"), allowed);
    assert!(deny.contains(r#"{ allow = ["MPL-2.0"], crate = "option-ext" }"#));
    assert!(about.contains("[option-ext]\naccepted = [\"MPL-2.0\"]"));
}

/// oci-context.sh puts the third-party notices next to LICENSE and NOTICE,
/// and refuses to lay out an image without them.
#[test]
fn oci_context_carries_the_third_party_notices() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("seedpipe");
    std::fs::write(&binary, b"binary").unwrap();
    let notices = dir.path().join("notices.txt");
    std::fs::write(&notices, b"third-party notices").unwrap();
    let out = dir.path().join("oci");
    let pair = format!("amd64={}", binary.display());
    let args = [out.to_str().unwrap(), pair.as_str()];

    let missing = dir.path().join("missing.txt");
    let refused = script(
        "oci-context.sh",
        &args,
        &[("SEEDPIPE_THIRD_PARTY", missing.to_str().unwrap())],
    );
    assert!(!refused.status.success(), "{refused:?}");

    let made = script(
        "oci-context.sh",
        &args,
        &[("SEEDPIPE_THIRD_PARTY", notices.to_str().unwrap())],
    );
    assert!(made.status.success(), "{made:?}");
    for file in ["LICENSE", "NOTICE", "amd64/seedpipe"] {
        assert!(out.join(file).is_file(), "{file}");
    }
    assert_eq!(
        std::fs::read(out.join("THIRD-PARTY-LICENSES.txt")).unwrap(),
        b"third-party notices"
    );
}

/// The normal desktop archives carry the HLS worker, the gate insists on it,
/// and the Linux jobs' bare workers stay out of the release.
#[test]
fn desktop_archives_carry_the_hls_worker() {
    let release = std::fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let worker =
        std::fs::read_to_string(root().join(".github/actions/build-hls-worker/action.yml"))
            .unwrap();
    assert_eq!(worker.matches("--check").count(), 3);
    let job = |name: &str| {
        let (_, rest) = release.split_once(&format!("\n  {name}:\n")).unwrap();
        // Up to the next key at the jobs' level.
        let end = rest
            .match_indices("\n  ")
            .find(|(at, _)| !rest[at + 3..].starts_with([' ', '#']))
            .map_or(rest.len(), |(at, _)| at);
        &rest[..end]
    };
    for builder in ["hls-worker-linux", "macos", "windows"] {
        assert!(
            job(builder).contains("uses: ./.github/actions/build-hls-worker"),
            "{builder}"
        );
    }
    let linux = job("linux");
    assert!(linux.contains("needs: [meta, licenses, hls-worker-linux]"));
    assert_eq!(linux.matches("hls: true").count(), 2);
    assert!(linux.contains(r#""dist/$dir/seedpipe-hls-worker""#));
    assert!(job("macos").contains(r#"cp target/hls-release/seedpipe-hls-worker "dist/$dir/""#));
    assert!(job("windows").contains("Copy-Item target/hls-release/seedpipe-hls-worker.exe $dir"));
    assert!(job("gate").contains(r#""seedpipe-hls-worker${EXE#seedpipe}""#));
    for publisher in ["sums", "release"] {
        assert!(
            job(publisher).contains("rm -f dist/seedpipe-hls-worker-*"),
            "{publisher}"
        );
    }
    for old in ["-hls.tar.gz", "-hls.zip"] {
        assert!(!release.contains(old), "{old}");
    }
}

/// The Samsung and LG packages reach SHA256SUMS, and are never the
/// developer's kind, which answers a computer that has the key in it.
#[test]
fn the_tv_packages_are_in_the_release_checksums() {
    let release = std::fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let action =
        std::fs::read_to_string(root().join(".github/actions/build-tv-packages/action.yml"))
            .unwrap();
    assert!(release.contains("uses: ./.github/actions/build-tv-packages"));
    for script in ["webos/servers.sh", "webos/build.sh", "tizen/build.sh"] {
        assert!(
            action.contains(&format!("packaging/{script}\n")),
            "{script}"
        );
    }
    assert!(!action.contains("--developer"));
    let sums = release.split("\n  sums:\n").nth(1).unwrap();
    let needs = sums.lines().find(|line| line.contains("needs:")).unwrap();
    assert!(needs.contains("tv-packages"), "{needs}");
}

/// The browser extension is packed by a release and reaches SHA256SUMS.
#[test]
fn the_browser_extension_is_in_the_release_checksums() {
    let release = std::fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert!(release.contains("run: integrations/browser/pack.sh dist"));
    let sums = release.split("\n  sums:\n").nth(1).unwrap();
    let needs = sums.lines().find(|line| line.contains("needs:")).unwrap();
    assert!(needs.contains("browser-extension"), "{needs}");
}

/// Both OpenWrt packages build from an archive directory, and a release
/// candidate's version sorts before its release in each package manager.
#[test]
fn openwrt_packages_build_from_a_release_archive() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["LICENSE", "NOTICE", "THIRD-PARTY-LICENSES.txt"] {
        std::fs::write(dir.path().join(name), name).unwrap();
    }
    // As much of an AArch64 executable as the script looks at.
    let mut binary = vec![0u8; 64];
    binary[..5].copy_from_slice(b"\x7fELF\x02");
    binary[18] = 183;
    std::fs::write(dir.path().join("seedpipe"), &binary).unwrap();
    let build = |version: &str, arch: &str, revision: &str| {
        Command::new("python3")
            .arg(root().join(".github/scripts/build-openwrt.py"))
            .arg(dir.path())
            .args([version, arch])
            .arg(dir.path().join("out"))
            .args(["--revision", revision])
            .env("SOURCE_DATE_EPOCH", "1797950000")
            .output()
            .unwrap()
    };
    // Reads the packages back as opkg and apk do: nested archives in the
    // .ipk, two joined gzip members in the .apk.
    let read = r#"
import gzip, hashlib, io, sys, tarfile, zlib
out, version = sys.argv[1:]
stem = f"{out}/seedpipe-{version}-openwrt-aarch64_generic"
outer = tarfile.open(stem + ".ipk")
part = lambda name: tarfile.open(fileobj=io.BytesIO(outer.extractfile(name).read()))
control, data = part("./control.tar.gz"), part("./data.tar.gz")
print(control.extractfile("./control").read().decode())
config = data.getmember("./etc/config/seedpipe")
print("ipk config", oct(config.mode), config.uid)
print("ipk control", sorted((m.name, oct(m.mode)) for m in control if m.isfile()))
print("ipk conffiles", control.extractfile("./conffiles").read())
raw = open(stem + ".apk", "rb").read()
apk = tarfile.open(fileobj=io.BytesIO(gzip.decompress(raw)))
info = apk.extractfile(".PKGINFO").read().decode()
print(info)
first = zlib.decompressobj(31)
first.decompress(raw)
assert f"datahash = {hashlib.sha256(first.unused_data).hexdigest()}\n" in info
installed = [m for m in apk if m.isfile() and not m.name.startswith(".")]
for m in installed:
    assert m.pax_headers["APK-TOOLS.checksum.SHA1"] == hashlib.sha1(apk.extractfile(m).read()).hexdigest(), m.name
print("apk control", sorted((m.name, oct(m.mode)) for m in apk if m.name.startswith(".")))
for name in ["conffiles", "rusers"]:
    print("apk", name, apk.extractfile(f"lib/apk/packages/seedpipe.{name}").read())
for name in ["usr/bin/seedpipe", "etc/init.d/seedpipe"]:
    assert data.getmember("./" + name).mode == apk.getmember(name).mode == 0o755, name
config = apk.getmember("etc/config/seedpipe")
print("apk config", oct(config.mode), config.uid, len(config.pax_headers["APK-TOOLS.checksum.SHA1"]))
print("apk binary", len(apk.extractfile("usr/bin/seedpipe").read()))
"#;
    for (version, ipk, apk) in [
        ("1.6.0", "Version: 1.6.0-r1\n", "pkgver = 1.6.0-r1\n"),
        (
            "1.6.0-rc.2",
            "Version: 1.6.0~rc2-r1\n",
            "pkgver = 1.6.0_rc2-r1\n",
        ),
    ] {
        let built = build(version, "aarch64_generic", "1");
        assert!(built.status.success(), "{built:?}");
        let out = Command::new("python3")
            .args(["-c", read])
            .arg(dir.path().join("out"))
            .arg(version)
            .output()
            .unwrap();
        let text = stdout(&out);
        assert!(out.status.success(), "{out:?}");
        for expected in [
            ipk,
            apk,
            "ipk config 0o600 0\n",
            "apk config 0o600 0 40\n",
            "apk binary 64\n",
            "Require-User: seedpipe:seedpipe\n",
            "ipk control [('./conffiles', '0o644'), ('./control', '0o644'), ('./postinst', '0o755'), ('./prerm', '0o755')]\n",
            "ipk conffiles b'/etc/config/seedpipe\\n'\n",
            "apk control [('.PKGINFO', '0o644'), ('.post-install', '0o755'), ('.post-upgrade', '0o755'), ('.pre-deinstall', '0o755'), ('.pre-upgrade', '0o755')]\n",
            "apk conffiles b'/etc/config/seedpipe\\n'\n",
            "apk rusers b'seedpipe:seedpipe\\n'\n",
        ] {
            assert!(text.contains(expected), "no {expected:?} in {text}");
        }
    }
    let built = build("1.6.0", "aarch64_generic", "2");
    assert!(
        stdout(&built).contains("seedpipe-1.6.0-r2-openwrt-aarch64_generic.apk"),
        "{built:?}"
    );
    // A bad version, another machine's architecture and one with no binary.
    for (version, arch) in [
        ("1.6", "aarch64_generic"),
        ("1.6.0", "x86_64"),
        ("1.6.0", "mips_24kc"),
    ] {
        assert!(!build(version, arch, "1").status.success(), "{arch}");
    }
    // A FreeBSD binary, and one that needs a loader, as Android's does.
    let mut freebsd = binary.clone();
    freebsd[7] = 9;
    let mut dynamic = binary.clone();
    (dynamic[32], dynamic[54], dynamic[56]) = (64, 56, 1);
    dynamic.extend([3, 0, 0, 0]);
    dynamic.resize(64 + 56, 0);
    for wrong in [freebsd, dynamic] {
        std::fs::write(dir.path().join("seedpipe"), wrong).unwrap();
        let built = build("1.6.0", "aarch64_generic", "1");
        let error = String::from_utf8_lossy(&built.stderr);
        assert!(error.contains("not a static Linux binary"), "{built:?}");
    }
}

/// The names are those packaging/openwrt/install.sh asks a release for.
#[test]
fn openwrt_release_builds_every_package() {
    let dir = tempfile::tempdir().unwrap();
    for (name, machine) in [("linux-aarch64", 183), ("linux-x86_64", 62)] {
        let stem = format!("seedpipe-1.6.0-rc.1-{name}");
        let archive = dir.path().join(&stem);
        std::fs::create_dir(&archive).unwrap();
        for file in ["LICENSE", "NOTICE", "THIRD-PARTY-LICENSES.txt"] {
            std::fs::write(archive.join(file), file).unwrap();
        }
        let mut binary = vec![0u8; 64];
        binary[..5].copy_from_slice(b"\x7fELF\x02");
        binary[18] = machine;
        std::fs::write(archive.join("seedpipe"), binary).unwrap();
        let tar = Command::new("tar")
            .current_dir(dir.path())
            .args(["-czf", &format!("{stem}.tar.gz"), &stem])
            .status()
            .unwrap();
        assert!(tar.success());
    }
    let out = dir.path().join("out");
    let built = script(
        "openwrt-release.sh",
        &[
            "1.6.0-rc.1",
            dir.path().to_str().unwrap(),
            out.to_str().unwrap(),
        ],
        &[],
    );
    assert!(built.status.success(), "{built:?}");
    let mut names: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let mut expected = Vec::new();
    for arch in [
        "aarch64_cortex-a53",
        "aarch64_cortex-a72",
        "aarch64_cortex-a76",
        "aarch64_generic",
        "x86_64",
    ] {
        for kind in ["apk", "ipk"] {
            expected.push(format!("seedpipe-1.6.0-rc.1-openwrt-{arch}.{kind}"));
        }
    }
    assert_eq!(names, expected);
}

#[test]
fn package_manifests_render_from_the_release_sums() {
    let dir = tempfile::tempdir().unwrap();
    let hash = |n: u8| format!("{n:x}").repeat(64);
    let mut sums = String::new();
    for (n, name) in [
        "macos-universal.tar.gz",
        "linux-x86_64.tar.gz",
        "linux-aarch64.tar.gz",
        "windows-x86_64.zip",
        "windows-arm64.zip",
    ]
    .iter()
    .enumerate()
    {
        sums.push_str(&format!("{}  seedpipe-1.2.3-{name}\n", hash(n as u8 + 1)));
    }
    let sums_file = dir.path().join("SHA256SUMS");
    std::fs::write(&sums_file, &sums).unwrap();
    let out = dir.path().join("out");
    let render = || {
        script(
            "render-packaging.sh",
            &[
                "1.2.3",
                sums_file.to_str().unwrap(),
                "https://github.com/example/seedpipe/",
                out.to_str().unwrap(),
            ],
            &[],
        )
    };
    let rendered = render();
    assert!(rendered.status.success(), "{rendered:?}");

    let scoop: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("seedpipe.json")).unwrap()).unwrap();
    assert_eq!(scoop["version"], "1.2.3");
    let windows = &scoop["architecture"]["64bit"];
    assert_eq!(
        windows["url"],
        "https://github.com/example/seedpipe/releases/download/v1.2.3/seedpipe-1.2.3-windows-x86_64.zip"
    );
    assert_eq!(windows["hash"], hash(4));
    assert_eq!(windows["extract_dir"], "seedpipe-1.2.3-windows-x86_64");
    let arm64 = &scoop["architecture"]["arm64"];
    assert_eq!(
        arm64["url"],
        "https://github.com/example/seedpipe/releases/download/v1.2.3/seedpipe-1.2.3-windows-arm64.zip"
    );
    assert_eq!(arm64["hash"], hash(5));
    assert_eq!(arm64["extract_dir"], "seedpipe-1.2.3-windows-arm64");

    let formula = std::fs::read_to_string(out.join("seedpipe.rb")).unwrap();
    assert!(formula.contains("version \"1.2.3\""), "{formula}");
    assert!(
        formula.contains(
            "url \"https://github.com/example/seedpipe/releases/download/v1.2.3/seedpipe-1.2.3-macos-universal.tar.gz\""
        ),
        "{formula}"
    );
    for n in 1..=3 {
        assert!(
            formula.contains(&format!("sha256 \"{}\"", hash(n))),
            "{formula}"
        );
    }
    assert!(!formula.contains('@'), "{formula}");
    // The worker comes along, off PATH; GStreamer is only suggested.
    assert!(formula.contains("libexec.install worker"), "{formula}");
    assert!(formula.contains("brew install gstreamer"), "{formula}");
    assert!(formula.contains("glibc 2.39"), "{formula}");
    assert!(!formula.contains("depends_on \"gstreamer\""), "{formula}");
    let suggested = scoop["suggest"].as_object().unwrap();
    assert!(suggested.values().any(|app| app == "extras/gstreamer"));
    assert!(scoop.get("depends").is_none(), "{scoop}");

    // seedpipe-hls, the former HLS package: seedpipe and GStreamer, from the
    // same archives.
    let hls_formula = std::fs::read_to_string(out.join("seedpipe-hls.rb")).unwrap();
    assert!(hls_formula.contains("class SeedpipeHls < Formula"));
    assert!(
        hls_formula.contains("depends_on \"gstreamer\""),
        "{hls_formula}"
    );
    // Homebrew trusts a tap's formulae one by one: with this, an upgrade fails
    // where only seedpipe-hls was ever installed.
    assert!(
        !hls_formula.contains("depends_on \"seedpipe\""),
        "{hls_formula}"
    );
    let downloads = |formula: &str| -> Vec<String> {
        formula
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("url ") || line.starts_with("sha256 "))
            .map(str::to_string)
            .collect()
    };
    assert_eq!(downloads(&hls_formula), downloads(&formula));
    assert_eq!(downloads(&formula).len(), 6);
    let hls_scoop: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("seedpipe-hls.json")).unwrap())
            .unwrap();
    assert_eq!(hls_scoop["depends"], "extras/gstreamer");
    for key in ["version", "architecture", "autoupdate"] {
        assert_eq!(hls_scoop[key], scoop[key], "{key}");
    }
    assert_eq!(
        hls_scoop["bin"],
        serde_json::json!([["seedpipe.exe", "seedpipe-hls"], "seedpipe-hls-worker.exe"])
    );

    // A release missing an archive the templates name renders nothing.
    std::fs::write(
        &sums_file,
        sums.lines().take(3).collect::<Vec<_>>().join("\n"),
    )
    .unwrap();
    let missing = render();
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("seedpipe-1.2.3-windows-x86_64.zip"),
        "{missing:?}"
    );
}

/// Runs the perf gate on `current` against `baseline` (None: no such file);
/// also returns the history it wrote.
fn perf_gate(baseline: Option<&str>, current: &str) -> (Output, String) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("perf-baseline");
    if let Some(text) = baseline {
        std::fs::write(&base, text).unwrap();
    }
    let bench = dir.path().join("bench.tsv");
    let history = dir.path().join("history.tsv");
    std::fs::write(&bench, current).unwrap();
    let out = Command::new("python3")
        .arg(root().join(".github/scripts/perf-gate.py"))
        .args([&base, &bench, &history])
        .output()
        .unwrap();
    let rows = std::fs::read_to_string(&history).unwrap_or_default();
    (out, rows)
}

#[test]
fn perf_gate_fails_over_the_limit_and_records_every_run() {
    let baseline = "# comment\na.p50_ns\t100\n";
    // b has no baseline line: recorded, never gated.
    let (out, history) = perf_gate(Some(baseline), "a.p50_ns\t150\nb.p99_ns\t9999\n");
    assert!(out.status.success(), "1.5x is allowed: {out:?}");
    assert_eq!(history.lines().count(), 2, "{history}");

    let (out, history) = perf_gate(Some(baseline), "a.p50_ns\t151\nb.p99_ns\t9999\n");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        stdout(&out).contains("::error::perf-gate: a.p50_ns is 1.51x"),
        "{out:?}"
    );
    assert_eq!(history.lines().count(), 2, "a failed run is recorded too");
}

#[test]
fn perf_gate_never_passes_without_a_baseline_or_a_gated_metric() {
    let bad = [
        None,
        Some(""),
        Some("# only a comment\n"),
        Some("a.p50_ns 10\n"),
        Some("a.p50_ns\t0\n"),
    ];
    for baseline in bad {
        let (out, _) = perf_gate(baseline, "a.p50_ns\t10\n");
        assert_eq!(out.status.code(), Some(2), "{baseline:?}: {out:?}");
    }
    let (out, _) = perf_gate(Some("a.p50_ns\t10\nb.p50_ns\t10\n"), "a.p50_ns\t10\n");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        stdout(&out).contains("b.p50_ns was not measured"),
        "{out:?}"
    );
}

/// The committed baseline parses and gates these metrics. Its values are not
/// repeated here, so a new baseline needs no change to this test.
#[test]
fn the_committed_perf_baseline_gates_the_benchmarks() {
    let baseline = std::fs::read_to_string(root().join(".github/perf-baseline")).unwrap();
    let (out, _) = perf_gate(Some(&baseline), &baseline);
    assert!(out.status.success(), "{out:?}");
    for metric in ["fill_128p_4r.turn_p50_ns", "loopback_throughput.ns_per_mib"] {
        assert!(baseline.contains(&format!("\n{metric}\t")), "{metric}");
    }
}
