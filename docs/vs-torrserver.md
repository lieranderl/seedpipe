# seedpipe vs TorrServer on an Android TV box

Measured 2 December 2026 on the RT-G2 box, against TorrServer MatriX.152 running on the same box. The aim is to know where seedpipe stands against the server most Android TV users of torrent catalogs (Lampa, NUM, MSX) already run, and what to say about it.

**In one line:** on the same box, with the same torrent and the same 64 MiB RAM cache, seedpipe started streams about twice as fast, sustained about 1.8× the download rate on a quarter of the CPU, used about a third of the memory at rest, and gave memory back after a stream ended. TorrServer seeked about as fast, with a slightly better worst case, and has far more features and a large, active community.

## Setup

| | |
|---|---|
| Device | RT-G2 Android TV box: Android 14, 4 ARMv8 cores running 32-bit (armeabi-v7a) userspace, 3.3 GiB RAM |
| seedpipe | TV app 0.1.0 at commit `a5e0801` (release build, armv7), cache 64 MiB, 3 torrents in its library |
| TorrServer | MatriX.152 `torrserver` linux/android-arm7 binary (official release), running under Termux, cache 64 MiB (`CacheSize`), RAM only (`UseDisk` false), 46 torrents in its database |
| Torrent | Ubuntu 26.04.1 desktop ISO, 6.04 GiB, 256 KiB pieces, same magnet for both (one tracker, `https://torrent.ubuntu.com/announce`, plus DHT) |
| Client | `curl` on the box itself, on loopback, so Wi-Fi to another machine is never the limit (players such as Vimu or MX Player read the same way) |

Method, per run, one server at a time: remove the torrent from both and wait 10 s; record idle memory; add the magnet and time until the file list is known; read the first 16 MiB (about 10 s of 1080p video); seek: 8 fresh range requests of 4 MiB at fixed points (30, 62, 15, 91, 47, 78, 5 and 55 % of the file); read 256 MiB from 20 % (capped at 90 s); remove the torrent; record the memory left 15 s later. CPU time comes from `/proc/<pid>/stat`, memory from `dumpsys meminfo` (PSS) and `/proc/<pid>/status` (RSS, threads), sampled every 2 s. Eight cold runs alternated the servers (sp ts ts sp ts sp sp ts), so swarm conditions drifting over the 10 minutes affected both equally. Raw results: [`bench/history/20261202-rtg2-vs-torrserver.jsonl`](../bench/history/20261202-rtg2-vs-torrserver.jsonl).

## Results

Medians of four cold runs each (32 seeks each).

| | seedpipe | TorrServer | |
|---|---|---|---|
| Magnet to file list | **1.2 s** | 3.8 s | seedpipe 3× faster |
| First 16 MiB (start of playback) | **2.5 s** | 5.4 s | seedpipe 2.2× faster |
| Seek, 4 MiB, median | **1.06 s** | 1.20 s | about even |
| Seek, 90th percentile | **1.71 s** | 1.86 s | about even |
| Seek, worst of 32 | 3.31 s | **2.00 s** | TorrServer |
| Sustained download | **16.8 MiB/s** (9.8–25.1) | 9.4 MiB/s (8.5–10.9) | seedpipe 1.8× |
| CPU time for the run (same bytes) | **21 s** | 85 s | seedpipe 4× less |
| Average CPU load while streaming | **54 %** of one core | 152 % (1.5 cores) | |
| Memory at rest (PSS) | **43 MiB** | 123 MiB | seedpipe about ⅓ |
| Memory while streaming (PSS, peak) | **117 MiB** | 177 MiB | |
| Memory 15 s after the stream (PSS) | **50 MiB** | 175 MiB | TorrServer keeps its peak |
| Threads | 35 | 45 | |

Notes on reading these:

- PSS is the fair memory figure on Android. seedpipe's RSS (147 MiB idle) mostly counts the Android framework pages every app shares with the system; its PSS, which splits shared pages among their users, is 43 MiB. TorrServer is a plain native process, so its RSS (108 MiB) and PSS (123 MiB, which includes 15 MiB swapped out) are close.
- seedpipe's process is the whole TV app, UI included. TorrServer's figure is the server alone, with no UI loaded; its official Android client (TorrServe) runs as a second app on top.
- TorrServer's memory did not come back down after a stream ended: 175 MiB 15 s later, against 177 MiB at peak, and in the earlier tests its resident memory (RSS) rose from run to run, from 50 to 147 MiB. seedpipe fell back to 50 MiB, as designed (free cache slabs are returned to the system after 5–10 s).
- TorrServer's idle figure may include state for its 46 stored torrents; seedpipe had 3. Neither had any of them active.
- Speeds come from a live public swarm. seedpipe's sustained rate ranged from 9.8 to 25.1 MiB/s, TorrServer's from 8.5 to 10.9 MiB/s. The start, CPU and memory gaps held in every single run; the seek medians were within run-to-run noise of each other.

### Earlier runs the same evening

Before the seek fix in `a5e0801`, seedpipe's seeks had a long tail (90th percentile 3.2 s, worst 5.8 s, against TorrServer's 1.75 s and 2.65 s). The cause was a new request after a seek starting with loose deadlines, and the request it replaced keeping its readahead in flight for 3 s. After the fix, a seek-only run gave seedpipe a median of 0.80 s, a 90th percentile of 1.29 s and a worst case of 1.72 s, against TorrServer's 1.31 s, 1.47 s and 3.16 s in the same session.

## Size

| | seedpipe | TorrServer |
|---|---|---|
| Android TV package | **6.85 MiB** APK with only the armv7 build; 16.5 MiB with armv7 and arm64 | TorrServe client APK 11.4 MiB (MatriX.145.Client), which then downloads the server binary |
| Engine / server binary | **6.7 MiB** `libseedpipe.so` (armv7), 9.7 MiB (arm64) | **61.4 MiB** `torrserver` (android-arm7), 61.8 MiB (android-arm64) |
| Total on the device | **7.1 MiB** code + 2.5 MiB data (Android's own accounting) | about 73 MiB (client + server binary), plus a 16 MiB database file |
| Desktop binary | 11.4 MiB (macOS arm64), 12.3 MiB (Linux x86_64 musl) | 57–64 MiB per platform |

TorrServer's next generation ("Silo", a rewrite on its own branch) ships 32–39 MB binaries, but its README says it does not build or run yet.

## Features

| | seedpipe | TorrServer |
|---|---|---|
| Install on Android TV | One self-contained APK, sideloaded from the GitHub release (from 0.1.0) or built from source | Client APK, then the server is downloaded from inside it |
| Prebuilt releases | From 0.1.0, the first release: Linux, FreeBSD, macOS, Windows and Android command-line binaries, the TV APK, Homebrew and Scoop, a Docker image (amd64, arm64, arm/v7) | Every platform, Docker, AppImage, iOS framework; frequent releases (14 tags in Oct–Nov 2026) |
| Catalog integration | Lampa plugin served by seedpipe itself; replaces Lampa's torrent playback and its Torrents page | Native backend for Lampa, NUM, Media Station X |
| Search | None built in (via Lampa's parsers) | Rutor and Torznab (Jackett, Prowlarr) built in |
| Resume and watched | Shared across the CLI, web console, TV app and Lampa; next episode | Viewed and timecode tracking (timecodes new in MatriX.152) |
| Playback health | Needed vs actual rate per stream (ok / marginal / too slow), shown before and during playback | None |
| Metrics | Prometheus `/metrics` (peers, scheduler, cache, health, HTTP, host) | None |
| Security | Token in a header, loopback-only management by default, signed expiring player links, phone pairing by QR, DNS-rebinding and cross-site guards | Optional HTTP Basic accounts; media routes need no credentials; IP/Referer firewall |
| HTTPS | Own certificate (`--tls-cert`, `--tls-key`) or self-signed (`--tls-self-signed`) | Self-signed or own certificate, reloaded live; Let's Encrypt guides; force-HTTPS modes |
| Web UI | Console: library, add, sort and search, stats, settings, in-browser MP4/WebM player; API docs with Try it | Web UI: library, settings, cache view |
| API | REST under `/api/v1`, OpenAPI description, CORS for web apps | Action-style JSON, Swagger page, MCP endpoint for AI agents |
| DLNA | Yes, opt-in: in the TV app (**DLNA for smart TVs**, off by default) and in desktop builds with the `dlna` feature (`serve --dlna`; not in the release archives, Homebrew, Scoop or the Docker image). Read-only, LAN-only, Continue watching and episode order, SRT subtitles for Samsung; tried by hand on a Samsung Tizen TV and a Mi TV box | Yes (optional) |
| FUSE, WebDAV, Telegram bot | No | Yes (optional) |
| Disk cache | No: RAM only, by design | Optional |
| Transcoding | No (non-goal) | GStreamer builds on desktop (not Android) |
| Subtitles | Sidecar SRT/VTT (as WebVTT), ASS/SSA; handed to external players | Sidecar SRT/ASS/SSA/VTT to WebVTT, cp1251 support |
| Peer encryption (MSE/PE) | Optional build feature, untested against other clients | Yes |
| BitTorrent v2 | No | No (only on an experimental branch) |
| Device testing | By hand: the RT-G2 box above; for DLNA, a Samsung Tizen TV and a Mi TV box | Wide real-world use |
| Community | One developer | 3,276 GitHub stars, 401 forks |

TorrServer facts come from its MatriX.152 release, README and `server/settings/btsets.go`, its issue tracker (memory reports such as #968, concurrency fixes #909, #916, #929, #982) and the TorrServe repository, checked on 2 December 2026.

## Reproducing

The run used a small script on a computer next to the box: it drives both servers' APIs (seedpipe through `adb forward` of its loopback API, with the TV app's token; TorrServer on port 8090), runs `curl -r` on the box over `adb shell` for every read, and samples `/proc` and `dumpsys meminfo`. For a fair comparison, keep both caches equal, run one server at a time, alternate the order, start every run cold (torrent removed from both), and read on the device itself.
