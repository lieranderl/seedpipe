<p align="center">
  <img src="docs/seedpipe-icon.svg" alt="" width="96" height="96">
</p>

<h1 align="center">seedpipe</h1>

<p align="center">
  <strong>Instant torrent streaming for any player, from a tiny Rust engine with a hard memory cap.</strong>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License: Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.95%2B-orange" alt="Rust 1.95 or newer">
  <img src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows%20%7C%20Android%20TV%20%7C%20FreeBSD-lightgrey" alt="Platforms: Linux, macOS, Windows, Android TV, FreeBSD">
  <a href="https://github.com/lieranderl/seedpipe/releases/latest"><img src="https://img.shields.io/github/v/release/lieranderl/seedpipe?color=yellow" alt="Latest release"></a>
</p>

seedpipe turns a magnet link, `.torrent` file or info hash into an HTTP stream that VLC, mpv, IINA, MX Player, Vimu or a browser can play and seek while the pieces are still arriving. Media never touches the disk: it lives in a RAM cache with a hard cap, and memory goes back to the system seconds after a stream ends.

The same engine runs as a single command-line binary, as a daemon with a REST API, a web console and an optional DLNA server for smart TVs, and inside an Android TV app.

## Why seedpipe

Torrent streaming is usually a sequential mode added to a general-purpose client, or a large server built for a NAS. seedpipe is designed only for playback, and for small devices:

- **Playback starts sooner.** A deadline-driven scheduler fetches the bytes the player needs next before anything else, and races slow peers for the first blocks after a seek.
- **It stays light.** The standard binary has no runtime dependencies and is about 12–14 MiB on Linux, macOS and Android (18 MiB on Windows); the engine inside the TV app is 7–11 MiB. RAM use is capped by design, so it suits TV boxes with 1–2 GiB of memory, single-board computers and small home servers.
- **It works with your player.** Plain HTTP byte ranges and M3U playlists, with no player or browser plugin to install.

Measured with the 0.1.0 TV app on one Android TV box against TorrServer, the server that torrent catalog apps such as Lampa usually play through ([full benchmark](docs/vs-torrserver.md)):

| Same box, same torrent, same 64 MiB cache | seedpipe | TorrServer |
|---|---|---|
| Magnet to file list | **1.2 s** | 3.8 s |
| Start of playback (first 16 MiB) | **2.5 s** | 5.4 s |
| Sustained download | **16.8 MiB/s** | 9.4 MiB/s |
| CPU while streaming | **54 %** of one core | 152 % |
| Memory at rest (PSS) | **43 MiB** | 123 MiB |
| Memory 15 s after a stream | **50 MiB** | 175 MiB |
| Engine binary (armv7) | **6.7 MiB** | 61.4 MiB |

## Features

**Streaming**

- HTTP `Range` streaming with `206 Partial Content`, ETags and `HEAD` answered without touching the swarm.
- M3U/M3U8 playlists for a whole torrent, with subtitles for VLC.
- Sidecar subtitles (SRT, WebVTT, ASS/SSA) are found by name and language, and SRT is served as WebVTT with legacy code pages detected.
- **Stream health.** Before playback, seedpipe buffers 10 seconds and compares the bitrate the file needs with the rate the swarm delivers. While a file plays, each stream is reported as `ok`, `marginal` or `too slow`.
- Container and duration are read from bytes already in memory.

**Library and resume**

- A persistent library with categories, titles and posters, stored in an embedded database (redb).
- Resume points and watched marks shared across the CLI, web console, TV app and Lampa.
- Continue watching and next episode.
- The engine sleeps when idle and keeps paused players warm with their best peers.

**Web console** (`--web-ui`)

- Add, sort and search torrents.
- Live per-stream statistics.
- Engine settings, applied at once or with an in-place restart.
- In-browser playback of MP4 and WebM, plus optional [desktop HLS playback](#desktop-browser-playback-with-hls) for supported MKV files.
- Phone sign-in by QR code.
- A notice when a newer seedpipe release is out (the daemon asks GitHub once a day; `--no-update-check` turns it off).

**Security**

- Management is loopback-only by default; the token travels in a header, and wrong token guesses from other devices or from cross-site web pages are limited to about one a second.
- Players get signed, expiring links, never the token.
- One-time pairing codes for phones and TVs.
- DNS-rebinding and cross-site request guards.
- Self-signed TLS with a pinnable fingerprint, and a Content Security Policy on every page.
- Server-side `.torrent` downloads reach only public addresses unless `--fetch-private` is given.

**Networking**

- TCP and uTP, IPv4 and IPv6 dual-stack, the Fast extension (BEP 6) and magnet metadata exchange (BEP 9/10).
- DHT with a persisted routing table, HTTP and UDP trackers, PEX, Local Service Discovery.
- UPnP and NAT-PMP/PCP port mapping, and an outbound-only mode when no port can be opened.
- Download and upload rate limits applied live.
- Smart-ban for peers that send corrupt data.
- Private torrents (BEP 27) stay off the DHT, PEX and LSD.
- Opt-in build features: protocol encryption (MSE/PE), SOCKS5 proxy, interface binding for VPNs, an IP blocklist, and mDNS.

**Observability**

- Prometheus `/metrics` covering peers, the scheduler, the cache, stream health, HTTP and the host, on every platform including the TV.
- A ready-made [Grafana dashboard](monitoring/README.md).
- `seedpipe status --watch` and `seedpipe doctor` for live state and diagnostics.

**Integrations**

- An **Android TV app** with the engine built in: one APK, no separate server. It shows a notification when a newer release is out, and installs it from **Settings > About** once you confirm.
- A **[Lampa](docs/lampa.md) plugin** served by seedpipe itself, which plays Lampa's search results through seedpipe.
- A **[DLNA media server](docs/guide.md#dlna-for-smart-tvs)**, off by default, that smart TVs (Samsung, LG, Sony and others), Kodi and VLC can browse and play from with nothing installed; so far it has been tried by hand on a Samsung Tizen TV and a Mi TV box. The TV app has it as a switch (**DLNA for smart TVs**); on desktop it is the `dlna` build feature and `serve --dlna` (the desktop and Android command-line release binaries and the Docker image are built without it; the TV APK has it).
- Runs as a service: systemd, launchd or Windows (NSSM).

## How it works

```
 player ──HTTP Range──▶ httpd ──reader position──▶ torrent actor ──requests──▶ peers
   ▲                      │                       (scheduler, peer table)        │
   └──── 64 KiB frames ◀── RAM piece cache (slab pool, hard cap) ◀──── blocks ───┘
```

seedpipe is a Rust workspace of small crates: `wire` (peer protocol), `discovery` (DHT, trackers, LSD), `sched` (a pure, I/O-free scheduler), `store` (the memory pool), `engine` (actors and peers), `httpd` (HTTP, API and console) and `persist-redb`. Some of the techniques:

- **Deadline scheduling.** Every reader has a position and a measured playback rate. Each wanted block gets a deadline, and requests go out in strict classes: *critical* (the next MiB), *urgent* (due within 3 s), *readahead*, then container index ranges. The readahead window adapts to the ratio of download rate to bitrate.
- **Seek handling.** A seek is handled before the response headers are sent. Requests that no reader wants are retracted or cancelled, and critical blocks go to the peer with the lowest estimated arrival time. Late blocks are duplicated to a second holder within a 5 % traffic budget.
- **Per-peer pipelining.** Request depth follows each peer's bandwidth-delay product, with slow start and the `reqq` the peer advertises. Peers that ignore `Cancel` get shallower pipelines, and useless peers are replaced while a stream plays.
- **A memory pool with a hard cap.** Pieces live in 64 KiB slabs carved from lazily mapped 4 MiB arenas. Payload never exceeds the cap plus one piece. Eviction protects each reader's window and the media's index, and works across torrents. Free slabs are decommitted after 5 s (`madvise` on Unix, `VirtualFree` on Windows), so idle memory returns to the system.
- **Zero-copy hot path.** A peer's block is read from the socket straight into its slab. Verified pieces are served to players and peers as `Bytes` slices, with no copy. A cache hit takes no locks.
- **Bounded everything.** Channels, queues, connections and per-peer memory all have fixed limits. Backpressure flows from a slow actor into TCP.
- **Safety by generation counters.** Every claim, request and hash result carries a piece generation, so a late write can never land in reused memory.

The scheduler and memory pool are checked by a deterministic swarm simulator run on many random seeds, loom model checks of the lock-free paths, Miri, fuzzing of the wire codecs, and fake-swarm integration tests. The full design is in [DESIGN.md](docs/DESIGN.md).

## Install

The quickest way is a package manager. Each one puts `seedpipe` on your
`PATH` and updates it with the rest of your packages.

**macOS and Linux (Homebrew):**

```bash
brew install lieranderl/seedpipe/seedpipe
```

**Windows (Scoop):**

```powershell
scoop bucket add seedpipe https://github.com/lieranderl/scoop-seedpipe
scoop install seedpipe
```

**Docker** (amd64, arm64, arm/v7): `ghcr.io/lieranderl/seedpipe`; see
[Docker](#docker) below.

To play MKV files in a desktop browser, install `seedpipe-hls` instead of
`seedpipe` (same commands, other package name); see
[Desktop browser playback with HLS](#desktop-browser-playback-with-hls).
For the TV, see [Android TV](#android-tv).

Check the install with `seedpipe --version`, then go on to the
[Quick start](#quick-start).

### Homebrew (macOS and Linux)

```bash
brew install lieranderl/seedpipe/seedpipe
brew upgrade seedpipe             # later, to update
```

The formula covers macOS (universal) and Linux on x86_64 and aarch64.
`brew services start seedpipe` runs the daemon in the background with no
options: the API only, for this computer only, without the web console (set
`"web_ui": true` in the [config file](docs/guide.md#configuration-and-lifecycle)
to add it). `seedpipe service install -- --web-ui` instead runs it with the
options you give; see [Run as a service](#run-as-a-service).

### Scoop (Windows)

```powershell
scoop bucket add seedpipe https://github.com/lieranderl/scoop-seedpipe
scoop install seedpipe
scoop update seedpipe             # later, to update
```

The manifest covers x86_64 and ARM64. To run the daemon in the background on
Windows, use a service wrapper such as NSSM; see
[Run as a service](docs/guide.md#run-as-a-service).

### Desktop browser playback with HLS

The web console plays MP4 and WebM directly. To also play supported MKV files
in a desktop browser, install the HLS package instead of the plain one. It
holds the same daemon, installed as `seedpipe-hls`, plus the
`seedpipe-hls-worker` that remuxes MKV for the browser, and it installs
GStreamer for the worker. You do not need the plain `seedpipe` package as well.

`seedpipe-hls` uses the same configuration, state directory and port (7373) as
`seedpipe`, so it opens your existing library. Run one daemon at a time: if
the plain one runs as a service, stop it first (`brew services stop seedpipe`).
The HLS package has no `brew services` entry. To run it in the background,
install it as a service of your user (a launchd agent on macOS, a systemd
user unit on Linux) with the options it needs:

```bash
seedpipe-hls service install -- --web-ui --web-hls
```

1. Install it.

   macOS or Linux, with Homebrew:

   ```bash
   brew install lieranderl/seedpipe/seedpipe-hls
   ```

   Windows, with Scoop (the Extras bucket provides GStreamer; open a new
   terminal after the install):

   ```powershell
   scoop bucket add seedpipe https://github.com/lieranderl/scoop-seedpipe
   scoop bucket add extras
   scoop install seedpipe/seedpipe-hls
   ```

2. Check that the worker finds GStreamer and its plugins. It prints nothing
   and exits 0 when everything is there:

   ```bash
   seedpipe-hls-worker --check
   ```

3. Start the daemon with the web console and HLS:

   ```bash
   seedpipe-hls serve --web-ui --web-hls
   ```

4. Open [http://127.0.0.1:7373/ui](http://127.0.0.1:7373/ui) (sign in with
   the token only if you configured one), open a torrent, pick an MKV file
   and choose **Watch in browser**.

The prebuilt Linux worker requires glibc 2.39 or later.

**Manual install.** Download the `-hls` archive for your platform from the
[latest release](https://github.com/lieranderl/seedpipe/releases/latest).
Keep `seedpipe` and `seedpipe-hls-worker` in the same directory: the daemon
looks for the worker beside itself, then on `PATH`. Install GStreamer with the
base, good, bad and libav plugins, as the
[HLS worker guide](packaging/hls/README.md) describes for each platform. Then
run steps 2 to 4 from the extracted directory with `./seedpipe-hls-worker` and
`./seedpipe` (`.\seedpipe-hls-worker.exe` and `.\seedpipe.exe` on Windows).

H.264 and HEVC video stay at source quality; HEVC also needs browser and
system decoder support (Safari on a Mac has it). AAC audio passes through, and
AC-3, E-AC-3 and supported DTS are converted to stereo AAC. Embedded SRT and ASS/SSA
subtitles are shown as plain text. The [HLS worker guide](packaging/hls/README.md)
has the details.

**Web apps.** The same conversion is on the API, so a web app can play MKV
from your daemon as it plays `/stream` links: it reads the file's audio tracks,
starts a session, polls it, and hands the signed manifest URL to hls.js (no
token in the media URLs). `GET /api/v1/status` reports `"hls": true` when it is
on, and `--web-ui` is optional for it. A web app on another origin (such as
`https://app.example`) needs the daemon started with that origin listed:

```bash
seedpipe-hls serve --web-hls --cors-origin https://app.example
```

See [Desktop HLS](docs/http-api.md#desktop-hls) in the HTTP API reference.

### Docker

```bash
export SEEDPIPE_TOKEN="$(openssl rand -hex 16)"; echo "$SEEDPIPE_TOKEN"   # keep it: the console asks for it
docker run -d --name seedpipe --restart unless-stopped \
  -e SEEDPIPE_TOKEN -v seedpipe:/data \
  -p 7373:7373 -p 6881:6881 -p 6881:6881/udp \
  ghcr.io/lieranderl/seedpipe:latest serve --no-upnp --web-ui
```

Then open `http://<host>:7373/ui` and sign in with the token. To stay on one release, use its tag (such as `:0.6.1`) instead of `latest`, and add `--no-update-check` if the console should not say when a newer one is out.

For Docker Compose, copy [`packaging/docker/compose.yaml`](packaging/docker/compose.yaml) into a directory, put `SEEDPIPE_TOKEN=...` in a `.env` file next to it and run `docker compose up -d`. The image needs a token, because requests from outside the container count as network control. [Docker](docs/guide.md#docker) covers ports, state, upgrades and `make image`.

### Android TV

Download `seedpipe-tv-X.Y.Z.apk` from the latest release and sideload it: copy it to the TV and open it with a file manager, or from a computer on the same network with network debugging on, run `adb connect <tv-ip>` and `adb install -r seedpipe-tv-X.Y.Z.apk`. Later releases install from the app itself (**Settings > About > Check for updates**). [Android TV](docs/android-tv.md#install) has the details, the app's settings and how to build the APK yourself.

### Android command line (Termux, adb)

The Android archives hold a standalone `seedpipe` for Android's own libc. Pick the archive that matches the device's userspace ABI (`adb shell getprop ro.product.cpu.abilist`) and run it from Termux or from `adb shell`; see [Standalone binary](docs/android-tv.md#standalone-binary).

### Release archives

Prebuilt downloads start with version 0.1.0. Every release on the [Releases page](https://github.com/lieranderl/seedpipe/releases) carries the files below, a `SHA256SUMS` file, and `THIRD-PARTY-LICENSES.txt`. `X.Y.Z` stands for the release's version, such as 0.6.1.

| Platform | Targets | Download |
|---|---|---|
| Linux | x86_64, aarch64, armv7, i686, riscv64 | `seedpipe-X.Y.Z-linux-ARCH.tar.gz`: a static musl binary, no dependencies |
| macOS | Apple silicon and Intel | `seedpipe-X.Y.Z-macos-universal.tar.gz`: a universal binary |
| Windows | x86_64, ARM64 | `seedpipe-X.Y.Z-windows-x86_64.zip`, `-windows-arm64.zip`: `seedpipe.exe`, C runtime linked in |
| FreeBSD | x86_64 | `seedpipe-X.Y.Z-freebsd-x86_64.tar.gz` |
| Desktop HLS (optional) | macOS universal; Linux x86_64, aarch64; Windows x86_64, ARM64 | `seedpipe-X.Y.Z-NAME-hls.tar.gz` (Windows: `.zip`): `seedpipe` plus `seedpipe-hls-worker`, for [browser playback of MKV](#desktop-browser-playback-with-hls); needs GStreamer |
| Android TV | arm64-v8a, armeabi-v7a | `seedpipe-tv-X.Y.Z.apk`: the TV app with the engine built in |
| Android (command line) | arm64-v8a, armeabi-v7a | `seedpipe-X.Y.Z-android-arm64-v8a.tar.gz`, `-android-armeabi-v7a.tar.gz`: a standalone binary for Termux or adb |
| Docker | amd64, arm64, arm/v7 | `ghcr.io/lieranderl/seedpipe:X.Y.Z`, and `latest` for the newest stable release |

Each archive holds one directory, `seedpipe-X.Y.Z-NAME/`, with the binary, README, LICENSE, NOTICE and THIRD-PARTY-LICENSES.txt; an `-hls` archive also holds `seedpipe-hls-worker` and HLS.md. The [release workflow](docs/release.md) builds, size-gates and checksums every artefact, and signs them where keys are configured; [Artefacts](docs/release.md#artefacts) describes every file.

#### Linux, FreeBSD and macOS archives

```bash
v=0.6.1   # set this to the version you want from the Releases page
base=https://github.com/lieranderl/seedpipe/releases/download/v$v
curl -LO "$base/seedpipe-$v-linux-x86_64.tar.gz" -LO "$base/SHA256SUMS"
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf "seedpipe-$v-linux-x86_64.tar.gz"
sudo install "seedpipe-$v-linux-x86_64/seedpipe" /usr/local/bin/
seedpipe --version
```

Set `v` to the latest version and swap `linux-x86_64` for your platform's name from the table. On macOS, where `sha256sum` may be missing, compare `shasum -a 256 FILE` with the file's line in `SHA256SUMS`. `gh attestation verify FILE --repo lieranderl/seedpipe` (GitHub CLI 2.49 or later) also checks that a file was built by this repository's release workflow; see [Checking a download](docs/release.md#checking-a-download).

#### Windows archive

Unpack the Windows zip and put `seedpipe.exe` on your `PATH`;
`Get-FileHash seedpipe-X.Y.Z-windows-x86_64.zip` prints the SHA-256 to
compare with `SHA256SUMS`.

### From source

| Requirement | Notes |
|---|---|
| Rust 1.95 or newer | [rustup.rs](https://rustup.rs) |
| A C compiler | Whatever `cc` finds; CMake is not needed |
| NASM | Windows x86_64 only (or set `AWS_LC_SYS_PREBUILT_NASM=1`) |

```bash
git clone https://github.com/lieranderl/seedpipe.git && cd seedpipe
cargo build --locked --release -p seedpipe
# the binary is target/release/seedpipe (seedpipe.exe on Windows)
```

seedpipe is pure Rust plus two C crypto libraries (ring and aws-lc), so it builds wherever Rust has a standard library. The [`Makefile`](Makefile) wraps the common builds, including cross-builds for Linux and Android: run `make` to list the targets.

### Build features

The command-line release binaries, Homebrew and the Docker image are built with the default features; the TV APK is built with `persist`, `web-ui`, `lampa` and `dlna`. The others need a build from source.

| Cargo feature | Default | Adds |
|---|---|---|
| `persist` | on | Library, resume marks and settings survive restarts |
| `web-ui` | on | The web console at `/ui`, and phone pairing by QR code |
| `api-docs` | on | The interactive API reference at `/api/docs` |
| `lampa` | on | The Lampa plugin at `/seedpipe.js` |
| `proxy` | off | `--proxy socks5://…`, `--bind-interface`, `--bind-address` |
| `mse` | off | BitTorrent protocol encryption, `--encryption` |
| `blocklist` | off | An IP blocklist for peers, `--blocklist` |
| `mdns` | off | `serve --mdns` advertises the daemon as `HOST.local` (Unix only) |
| `dlna` | off | `serve --dlna`: a read-only DLNA media server for smart TVs, Kodi and VLC on the LAN |

```bash
cargo build --locked --release -p seedpipe --features proxy,mse,blocklist
cargo build --locked --release -p seedpipe --no-default-features --features persist   # smallest daemon
```

### Run as a service

`seedpipe service install` sets up a systemd user unit on Linux or a launchd agent on macOS, and can print a sandboxed system-wide unit. On Windows, run it under NSSM. See [Run as a service](docs/guide.md#run-as-a-service).

```bash
seedpipe service install -- --web-ui
```

## Quick start

After installing, check the binary with `seedpipe --version`.

**Play a torrent now.** `stream` buffers 10 seconds, starts the player and stops when the player exits:

```bash
seedpipe stream 'magnet:?xt=urn:btih:…' --exec 'mpv {url}'
```

**Keep a library and resume later.** Start the daemon with the web console:

```bash
seedpipe serve --web-ui            # console at http://127.0.0.1:7373/ui
```

`play` adds the torrent, picks the main video or the next episode, buffers and starts the player. The next `play` resumes where you stopped:

```bash
seedpipe play 'magnet:?xt=urn:btih:…' --exec mpv
seedpipe play 'part of the title' --exec mpv
```

**Android TV.** Open Seedpipe on the TV, add a magnet with the remote or from a phone (the **Phone** button shows a QR code that signs the phone in to the console), and pick a player. See [Android TV](docs/android-tv.md).

**Which version is this?** `seedpipe --version` prints it with the platform (and the commit and date in release builds); the web console's footer and the TV app's **Settings > About** show it too. Include it when you report a problem.

## Run the daemon

`seedpipe serve` starts the daemon. Out of the box it listens on
`127.0.0.1:7373` and answers this computer only:

| Surface | Default | Turn it on or change it |
|---|---|---|
| REST API at `/api/v1`, reference at `/api/docs` | Always on | Nothing to enable; see [HTTP API](#http-api) |
| Playback links (`/stream`, `/playlist`) and `/metrics` | Always on | |
| Web console at `/ui` | Off | `--web-ui`, then open [http://127.0.0.1:7373/ui](http://127.0.0.1:7373/ui) |
| MKV playback in the console and for web apps | Off | `--web-hls`, with the [HLS package](#desktop-browser-playback-with-hls) |
| Management from other devices | Off (this computer only) | A token plus `--lan-control` and `--listen 0.0.0.0:7373`, or HTTPS |
| Library, resume marks and settings | Saved between runs | `--state-dir` moves them, `--no-state` turns saving off |

Without a token nothing asks you to sign in, because only this computer can
reach management. Set one (`SEEDPIPE_TOKEN` in the environment, or `--token`)
before you open the daemon to the network; the console and the API then ask
for it.

**Common `serve` options**

| Option | Default | What it does |
|---|---|---|
| `--web-ui` | off | The web console at `/ui` |
| `--web-hls` | off | MKV playback in the console and over the API (`seedpipe-hls` package) |
| `--listen IP:PORT` | `127.0.0.1:7373` | The HTTP address; `0.0.0.0:7373` makes it reachable from the LAN |
| `--token TOKEN`, `SEEDPIPE_TOKEN` | none | The shared secret for the API, the console and the client commands |
| `--lan-control` | off | Accept management from the LAN over plain HTTP (needs a token) |
| `--https-listen IP:PORT`, `--tls-self-signed` | off | An HTTPS listener, with your certificate (`--tls-cert`, `--tls-key`) or a self-signed one |
| `--cache SIZE` | `64MiB` (`32MiB` with `--profile tv`) | The RAM cache for torrent data |
| `--profile desktop\|tv` | `desktop` | Smaller cache, fewer peers and one hashing thread for small devices |
| `--bt-port PORT` | picked automatically, then kept | The BitTorrent port to forward on your router |

For example, a daemon that phones and other computers on your network can use:

```bash
export SEEDPIPE_TOKEN="$(openssl rand -hex 16)"; echo "$SEEDPIPE_TOKEN"
seedpipe serve --web-ui --listen 0.0.0.0:7373 --lan-control
```

Every option can also come from an environment variable or from the config
file (`seedpipe config show` prints its path and where each setting comes
from). `seedpipe serve --help` lists them all, and the
[configuration table](docs/guide.md#configuration-and-lifecycle) in the user
guide gives each one's flag, variable and config key. The client commands
(`ls`, `add`, `play`, `status` and the rest) reach a daemon on another device
with `--server URL --token TOKEN`, plus `--allow-http` to send the token over
plain HTTP.

## Coming from TorrServer

- seedpipe has its own REST API and does not speak TorrServer's, so apps that call TorrServer directly do not work with it. Lampa works with seedpipe through the [Lampa plugin](docs/lampa.md) that seedpipe serves itself.
- The HTTP port is 7373 on desktop and in the TV app (the TV app moves to the first free port from 7374 to 7380 if 7373 is taken; its **Phone** screen shows the address), not TorrServer's 8090.
- The cache is RAM only, by design: there is no disk cache, FUSE or WebDAV, and no built-in search (Lampa's parsers, Jackett or Prowlarr find torrents).
- DLNA is there but off by default: the **DLNA for smart TVs** switch in the TV app, or `serve --dlna` in a build with the `dlna` feature.
- [seedpipe vs TorrServer](docs/vs-torrserver.md) has the benchmark and a feature-by-feature table.

## HTTP API

The daemon exposes a REST API under `/api/v1`, described by an [OpenAPI spec](docs/openapi.yaml). A running daemon also serves an interactive reference with "Try it" at `/api/docs`. Responses are JSON, and errors are `application/problem+json`. The API is always on. From this computer it needs no token unless one is set; from other devices it needs the token and `--lan-control` or HTTPS (see [Run the daemon](#run-the-daemon)). Send the token as `Authorization: Bearer TOKEN`; drop that header when no token is set.

One call takes a link to a playable URL:

```bash
curl -s -H "Authorization: Bearer $SEEDPIPE_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"link":"magnet:?xt=urn:btih:…"}' \
  http://127.0.0.1:7373/api/v1/play
# → {"info_hash":"…","file_name":"Movie.mkv","url":"http://127.0.0.1:7373/stream/…","playlist":"http://127.0.0.1:7373/playlist/….m3u?…",
#    "expires_in_seconds":…,"resume_position_ms":…,"prebuffer":{…}}
```

| Area | Endpoints |
|---|---|
| Library | `GET/POST /api/v1/torrents`, `GET/PATCH/DELETE /api/v1/torrents/{ih}`, `GET /api/v1/torrents/{ih}/files` |
| Playback | `POST /api/v1/play`, `POST /api/v1/torrents/{ih}/playback` (signed links), `…/files/{file}/prebuffer`, `GET /api/v1/torrents/{ih}/files/{file}/info` |
| Streams | `GET /stream/{ih}/{file}`, `GET /stream/{ih}/{file}.vtt`, `GET /playlist/{ih}.m3u` |
| Resume | `GET /api/v1/resume`, `PUT/DELETE …/files/{file}/resume`, `PUT/DELETE …/files/{file}/watched` |
| Live state | `GET /api/v1/status`, `GET /api/v1/torrents/{ih}/status`, `GET /api/v1/events` (Server-Sent Events), `GET /api/v1/adds` |
| Settings | `GET/PUT /api/v1/settings`, `POST /api/v1/restart`, `POST /api/v1/shutdown` |
| Pairing | `POST /api/v1/pairing`, `POST /api/v1/pairing/redeem` |
| Monitoring | `GET /metrics` (Prometheus), `GET /healthz` |

Lists page with stable cursors, `.torrent` URLs from indexers such as Jackett and Prowlarr are fetched server-side, and `--cors-origin` opens the API to web apps. Every endpoint is documented in [HTTP API](docs/http-api.md).

## Usage

| Command | What it does |
|---|---|
| `stream` | Serve one torrent over HTTP for a player, then stop |
| `play` | Add if needed, pick the file, resume and start the player |
| `serve` | Run the daemon: library, REST API, playback, metrics, the web console and (in `dlna` builds) DLNA |
| `add`, `edit`, `rm`, `ls` | Manage the library |
| `files`, `resume`, `info` | List files with resume marks, Continue watching, a torrent's contents |
| `playback` | Print a signed playback link or playlist |
| `status` | Live daemon, torrent and stream health, peers and cache (`--watch`), and a newer release when there is one |
| `pair` | Show a one-time code and QR code that sign a phone in |
| `doctor` | Check this machine and the daemon |
| `config`, `service`, `stop` | Show where settings come from, run as a service, stop the daemon |

`seedpipe --help` gives an overview, and `seedpipe <command> --help` lists a command's flags, defaults and environment variables. The [user guide](docs/guide.md) covers configuration files, TLS and tokens, and remote access through Tailscale, SSH or a reverse proxy.

**`.torrent` links.** An add or play may name an `http(s)` URL of a `.torrent` file, which the server downloads itself. By default it fetches only from public addresses, on every redirect too: links to loopback, the LAN (RFC 1918, IPv6 ULA), link-local addresses (cloud metadata included), CGNAT, multicast or reserved addresses fail with `502` `torrent-fetch-failed`, so a client cannot use the server to reach its local services. If your indexer (Jackett, Prowlarr) runs on the same host or the LAN, start `serve --fetch-private` (or set `"fetch_private": true` in the config file). Through `--proxy` the proxy resolves host names, so only addresses written in the link, and `localhost`, are refused there.

## Documentation

| Document | Contents |
|---|---|
| [User guide](docs/guide.md) | Commands, daemon, web console, configuration, services, TLS, remote access |
| [HTTP API](docs/http-api.md) | Endpoints, playback routes, errors, Prometheus metrics |
| [OpenAPI spec](docs/openapi.yaml) | The machine-readable API contract |
| [Android TV](docs/android-tv.md) | The TV app, and the standalone binary on Android |
| [Lampa plugin](docs/lampa.md) | Playing Lampa's search results through seedpipe |
| [Monitoring](monitoring/README.md) | Prometheus config and Grafana dashboard |
| [Design](docs/DESIGN.md) | Architecture, scheduler, memory budget, lifecycle and test plan |
| [Releasing](docs/release.md) | Release pipeline, artefacts, signing and size gates |
| [Docker](docs/guide.md#docker) | The image, Docker Compose and `make image` |
| [DLNA for smart TVs](docs/guide.md#dlna-for-smart-tvs) | Playing the library on smart TVs, Kodi and VLC over DLNA |
| [Benchmark](docs/vs-torrserver.md) | seedpipe and TorrServer head to head on an Android TV box, and a feature comparison |
| [Changelog](CHANGELOG.md) | What changed in each release |
| [Privacy](PRIVACY.md) | What seedpipe stores, and what third parties and the LAN see |
| [Security](SECURITY.md) | Supported versions, reporting a vulnerability, the security model |
| [Contributing](CONTRIBUTING.md) | Building, testing and the ground rules for changes |

## Contributing

Bug reports, measurements from new devices and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the build, the test suites (unit, deterministic simulation, loom, Miri and fuzzing) and the ground rules. Report security issues privately as described in [SECURITY.md](SECURITY.md).

## Legal

seedpipe is a general-purpose BitTorrent client and HTTP streaming server. It ships with no content, indexes, trackers or search, and the project does not host or link to any media. You are responsible for complying with copyright and other laws where you use it: only download and share content you have the right to. While streaming, seedpipe uploads pieces to other peers, as BitTorrent always does, which shows your IP address to the swarm. Lampa, TorrServer, VLC and other product names are trademarks of their owners; seedpipe is not affiliated with or endorsed by them.

## Privacy

The developers collect nothing: seedpipe has no accounts, analytics, telemetry or crash reports. A few minutes after it starts and then once a day, the daemon (and the engine in the TV app) asks GitHub for the latest release's version number, so the console and the TV can say when a newer one is out; GitHub sees your IP address and the seedpipe version, nothing is downloaded or installed, and `--no-update-check` or the **Check for updates** setting turns it off. Your library, settings and viewing history stay on your device. It does contact third parties as a BitTorrent client must (peers, trackers, the DHT and its bootstrap routers, your router for port mapping, your LAN for local discovery, and poster image hosts), and the TV app's web console listens on the LAN by default. The DLNA server, when you turn it on, shows the library's titles and Continue watching to every device on the LAN. [PRIVACY.md](PRIVACY.md) lists each of these, what they see, how to turn them off and how to delete your data.

## License

seedpipe is licensed under the [Apache License, Version 2.0](LICENSE); see also [NOTICE](NOTICE). It includes modified copies of librqbit-bencode and librqbit-dualstack-sockets (Apache-2.0). The web console bundles [Lucide](https://lucide.dev) icons (ISC) and [Datastar](https://data-star.dev), [DaisyUI](https://daisyui.com) and [Tailwind CSS](https://tailwindcss.com) output (MIT); their license texts are in [`crates/httpd/src/web_ui/assets`](crates/httpd/src/web_ui/assets). Release archives, the Docker image and the TV app also carry `THIRD-PARTY-LICENSES.txt`, the licenses and copyright notices of every Rust crate and asset built into them (`make licenses` writes it; see [docs/release.md](docs/release.md)). Contributions are accepted under the same license (see [CONTRIBUTING.md](CONTRIBUTING.md)).
