# seedpipe vs TorrServer

Where seedpipe stands against TorrServer, the server most Android TV users of torrent catalogs (Lampa, NUM, MSX) already run, and what to say about it. The latest runs, on 11 and 12 December 2026, compare three servers on a Mac and on the RT-G2 Android TV box: the next, unreleased version, built at commit `9732639` ("new" below: fast seeders, 95% read-ahead, cache burst and the seek fixes listed under Unreleased in the [changelog](../CHANGELOG.md)), seedpipe 0.7.0, and TorrServer. The older 2 December runs with the TV app 0.1.0 are kept further down.

**In short:** the new build streams faster than 0.7.0 on both machines (about 2.5× on the Mac, about 1.4× on the TV box) and seeks faster (about 2× on the Mac; on the TV box 21% faster with open ranges and 2× with closed ranges). On the Mac it gets the file list sooner than TorrServer, and on both machines it uses about a third of TorrServer's CPU time. TorrServer still wins on some things: on the Mac it sustains more (52 against 38 MiB/s) and seeks faster; on the TV box its seeks are faster with the open ranges real players send (1.28 against 1.95 s at the median), while with closed ranges the two are even and sustained speed is about the same (both near the box's Wi-Fi limit). Start of playback (the first 16 MiB) is about even on both machines. At rest seedpipe uses far less memory; while streaming, its cache burst lets it grow above the configured cache, so on the Mac its median peak was higher than TorrServer's.

## Latest: 11 and 12 December 2026

### Setup

| | Mac | RT-G2 TV box |
|---|---|---|
| Machine | Apple M4, 16 GiB, macOS | RT-G2: Android 14, 4 ARMv8 cores with a 32-bit (armeabi-v7a) userspace, 3.3 GiB RAM; Wi-Fi on 2.4 GHz (2442 MHz, RSSI −38/−39 dBm, link 216–229 Mbps before and after every run) |
| new | Release build of `9732639`, `seedpipe serve --cache 64MiB` (cache burst on by default) | armv7 command-line build of `9732639`, `seedpipe serve --profile tv --cache 64MiB` |
| 0.7.0 | Homebrew 0.7.0, `--cache 64MiB` | armv7 command-line build of 0.7.0, same flags |
| TorrServer | MatriX.152 darwin-arm64, 64 MiB RAM cache | The Termux install from 2 December (version not re-checked), 64 MiB RAM cache, RAM only |
| Torrent | Ubuntu 26.04.1 desktop ISO (6.04 GiB, 256 KiB pieces), the same magnet for all: the Ubuntu tracker plus 32 public trackers | The same ISO, the Ubuntu tracker only, plus DHT |
| Client | `curl` on loopback | `curl` on the box itself, over `adb shell` |
| Window | 11 Dec 23:46 to 12 Dec 00:17 CET | 12 Dec 00:26 to 01:29 CET |

Method, per run, one server downloading at a time: remove the torrent from every server; record idle memory; add the magnet and time until the file list is known; read the first 16 MiB (about 10 s of 1080p video); seek with fresh 4 MiB requests at fixed points of the file; on the sustained runs, read 256 MiB from 20%; remove the torrent. Every run starts cold, and the servers take turns in a rotating order so a drifting swarm affects all of them alike.

Seeks were measured two ways:

- **Open range** (`Range: bytes=N-`, read 4 MiB, then hang up). This is what VLC, MX Player, Just Player and ExoPlayer-based players send. The time is wall-clock time until 4 MiB have arrived.
- **Closed range** (`Range: bytes=N-(N+4 MiB−1)`), as some clients and earlier benches send. The server knows where the request ends.

Runs: on the Mac, 6 rounds of each seek mode, 36 runs with 8 seeks each, plus the sustained read in every run. On the TV box, 6 open-range runs and 3 closed-range runs per server with 16 seeks each, then 3 sustained runs per server with 8 closed seeks. CPU time comes from `ps` on the Mac and `/proc/<pid>/stat` on the box; memory is the physical footprint (what Activity Monitor shows) on the Mac and PSS from `dumpsys meminfo` on the box.

### Mac

Medians of 12 runs per server (min–max in brackets); seeks pooled over all runs of a mode.

| | new | 0.7.0 | TorrServer |
|---|---|---|---|
| Magnet to file list | **0.42 s** | 2.66 s | 1.65 s |
| First 16 MiB | 0.96 s | 0.94 s | 1.06 s |
| Seek, open range, median / 90th percentile | 0.19 / 0.63 s | 0.54 / 1.26 s | **0.11 / 0.35 s** |
| Seek, closed range, median / 90th percentile | 0.16 / 0.54 s | 0.24 / 0.97 s | **0.10 / 0.29 s** |
| Sustained download | 37.7 MiB/s (22.2–62.8) | 15.2 MiB/s (6.9–27.6) | **52.3 MiB/s** (40.5–72.9) |
| CPU time per run | **4.2 s** | 7.5 s | 12.0 s |
| Memory at rest | 37 MiB | **24 MiB** | 60 MiB |
| Memory while streaming, peak | 156 MiB (97–225) | **88 MiB** | 128 MiB |

- New against 0.7.0: sustained p = 6e-5, seeks p = 3e-6 over all seeks, p = 0.03 over each run's median seek (Mann-Whitney). New against TorrServer: sustained p = 0.012, so TorrServer's sustained lead is real; seeks p = 2e-5 over all seeks but p = 0.07 over each run's median seek, so its seek lead is likely but not shown beyond doubt (seeks within one run share the same peers and are not independent).
- The new build's higher peak memory is most likely the cache burst at work (no build without it ran on the Mac): with `--cache 64MiB` the cache may grow to 256 MiB in all while a stream downloads flat out (half of the memory free beyond 1 GiB at most), and it shrinks back about 10 s later. Peak footprint was 130 MiB in the closed-range runs and 174 MiB in the open-range runs. `--cache-burst off` turns the burst off.
- First 16 MiB and the start of playback: no difference that the runs can show (p ≥ 0.6).
- The CPU load while busy is higher for the new build (42% of one core against 28% for 0.7.0) because it moves the same bytes in less time; per run it uses less CPU time. TorrServer ran at 129%.

Raw results: [`bench/history/20261211-macos-vs-torrserver-closed.jsonl`](../bench/history/20261211-macos-vs-torrserver-closed.jsonl) and [`-open.jsonl`](../bench/history/20261211-macos-vs-torrserver-open.jsonl).

### RT-G2 TV box

Seeks (seconds per 4 MiB seek; 96 open-range and 48 closed-range seeks per server):

| | new | 0.7.0 | TorrServer |
|---|---|---|---|
| Open range, median / 90th percentile / worst | 1.95 / 2.66 / 4.10 | 2.48 / 4.45 / 7.47 | **1.28 / 1.87 / 2.32** |
| Closed range, median / 90th percentile / worst | **1.18** / 1.87 / 2.54 | 2.44 / 5.96 / 9.36 | 1.30 / **1.79** / 5.24 |
| MiB downloaded during an open-range seek | 21.3 | 22.5 | 15.7 |
| MiB downloaded during a closed-range seek | **4.3** | 21.5 | 16.1 |

- Open ranges: new against 0.7.0 p = 5e-7 over all seeks (p = 0.01 over each run's median), new against TorrServer p = 9e-16 (p = 0.005 per run). TorrServer is about 35% quicker here, and this is the case real players hit.
- Closed ranges: new against TorrServer p = 0.31, so even; new against 0.7.0 p = 2e-13 over all seeks (with 3 runs per server a per-run comparison cannot reach p < 0.05, but every new run's median seek was below every 0.7.0 run's).
- Why: with a closed range the new build fetches just the range. With an open range it does not know where the player will stop, and its read-ahead competes with the piece the player waits for, about as in 0.7.0. Closing that gap is open work.

Start and sustained:

| | new | 0.7.0 | TorrServer |
|---|---|---|---|
| Magnet to file list (12 runs) | 1.77 s | **1.07 s** | 3.83 s |
| First 16 MiB (12 runs) | 2.74 s | 3.10 s | **2.42 s** |
| Sustained download (3 runs) | **11.0 MiB/s** (10.3–11.5) | 7.6 MiB/s (7.0–9.0) | 10.4 MiB/s (10.4–10.9) |
| CPU time per sustained run | **24 s** | 28 s | 72 s |
| CPU load while streaming | 64% of one core | **47%** | 171% |
| Memory at rest (PSS) | 14 MiB | **13 MiB** | 153 MiB |
| Memory while streaming, peak (PSS) | 114 MiB (87–144) | **81 MiB** | 162 MiB |

- Sustained speed is limited by the box's 2.4 GHz Wi-Fi: no run of any server on 2.4 GHz that day passed 11.6 MiB/s, so the new build's lead over TorrServer (11.0 against 10.4, p = 0.66) is within that limit and 3 runs' noise, and the two count as even. Against 0.7.0 it is +44%; all three new runs were faster than all three 0.7.0 runs, though 3 runs each cannot reach p < 0.05.
- The first 16 MiB and the file list differ within tracker and DHT noise (first 16 MiB, new against TorrServer p = 0.17).
- A build of commit `629cdd9` (fast seeders alone) sustained 9.1 MiB/s with a peak of 83 MiB, like 0.7.0. The extra peak memory of the new build comes from the later commits, most likely the cache burst (its peak varies from run to run with the memory the box has free), which a TV with less free memory would not start.
- These are the command-line builds, not the TV app: the at-rest figures exclude the app's UI (the 0.1.0 TV app measured 43 MiB PSS at rest on 2 December).

Raw results: [`bench/history/20261211-rtg2-final-seek-open.jsonl`](../bench/history/20261211-rtg2-final-seek-open.jsonl), [`-final-seek-closed.jsonl`](../bench/history/20261211-rtg2-final-seek-closed.jsonl) and [`-final-sustained.jsonl`](../bench/history/20261211-rtg2-final-sustained.jsonl). Earlier runs the same day: 0.1.0 against 0.7.0 against TorrServer, which showed no regression from 0.1.0 to 0.7.0 ([`20261211-rtg2-v0.1.0-v0.7.0-vs-torrserver.jsonl`](../bench/history/20261211-rtg2-v0.1.0-v0.7.0-vs-torrserver.jsonl)), and the seek-fix runs and breakdowns (`20261211-rtg2-seekfix-*.jsonl`, `20261211-rtg2-seek-breakdown-*.jsonl`). The ping field in the seek files holds round-trip times to public peers of the Ubuntu swarm.

### Simulator

The scheduler simulator ran the same before/after comparison without network: 11 scenarios, seeds 1–15, for 0.7.0, `629cdd9` and the new build with the cache burst on and off. Read rates rose on the capped-swarm scenarios (for example `hol_tv` 8.2 to 12.8 MB/s, `hol_desktop` 16.9 to 35.7 MB/s), closed-range seeks fell by about 37% on the TV scenario and open-range seeks by about 8%. It also shows what did not improve: stall time on `slow_swarm`, burst memory held with no gain on `seek_storm` and `uniform_slow_capped`, and more wasted download with open-range seeks. The simulator models peers, not real swarms; the real runs above decide. Details: [`bench/history/20261211-sim-before-after.md`](../bench/history/20261211-sim-before-after.md).

### Caveats

- **One swarm, one evening.** Every number comes from the public Ubuntu swarm in a single time window per machine. The swarm was fast that night: on the Mac seedpipe connected to 33–80 peers and TorrServer to 9–20. Another torrent, or the same one at another hour, can rank the servers differently.
- **Wi-Fi band.** On 5 December the box moved from 5 GHz (about 1200 Mbps) to 2.4 GHz (about 286 Mbps), and it stayed there for these runs. Every server tops out near 12 MiB/s on 2.4 GHz, so the TV numbers above cannot be compared with the 2 December runs below, which reached 25 MiB/s.
- **Another client on the box.** A Termux transmission-daemon on the box uploads about 1 MB/s and used 8–23 CPU-seconds per sustained run. It ran through every run of every server, so it affects all of them, but it takes part of the Wi-Fi and the CPU.
- **TV playback.** A logger checked every 30 s whether the TV was playing anything; it played nothing during the TV runs, so no run overlaps playback.
- **Run order on the Mac.** A counting bug in the first attempt's open-range check made some runs fail; all of that attempt's open-range runs were discarded and rerun, so open rounds 0–2 ran after closed rounds 0–2 instead of between them.
- **Small samples.** 3 sustained runs per server on the TV box and 6 per seek mode on the Mac. Differences given with a p-value above 0.05 are not shown to be real. Seek p-values over all seeks treat each seek as independent, which overstates certainty; the per-run p-values given next to them are the cautious ones.
- **Simulator against real swarms.** The simulator's percentages did not match the box's (open-range seeks against 0.7.0: −8% to −13% in the sim, −21% on the box; closed-range seeks: about −37% to −40% in the sim, −52% on the box), and it has no model of TorrServer, against which the box's open-range seeks stayed 50% slower. Treat simulator numbers as direction, not as promises.

## Older: 2 December 2026, TV app 0.1.0 on the RT-G2

Measured with the TV app 0.1.0 against TorrServer MatriX.152 on the same box, while it was still on 5 GHz Wi-Fi, so these speeds cannot be compared with the 11 December runs above. The CPU and at-rest memory gaps still hold. The others did not repeat on 11 December: the first 16 MiB came about even instead of twice as fast, the 1.8× sustained lead shrank to about even on 2.4 GHz Wi-Fi, and with open ranges TorrServer now seeks faster. These seeks used closed ranges.

As written then: on the same box, with the same torrent and the same 64 MiB RAM cache, seedpipe started streams about twice as fast, sustained about 1.8× the download rate on a quarter of the CPU, used about a third of the memory at rest, and gave memory back after a stream ended. TorrServer seeked about as fast, with a slightly better worst case, and has far more features and a large, active community.

### Setup

| | |
|---|---|
| Device | RT-G2 Android TV box: Android 14, 4 ARMv8 cores running 32-bit (armeabi-v7a) userspace, 3.3 GiB RAM |
| seedpipe | TV app 0.1.0 at commit `a5e0801` (release build, armv7), cache 64 MiB, 3 torrents in its library |
| TorrServer | MatriX.152 `torrserver` linux/android-arm7 binary (official release), running under Termux, cache 64 MiB (`CacheSize`), RAM only (`UseDisk` false), 46 torrents in its database |
| Torrent | Ubuntu 26.04.1 desktop ISO, 6.04 GiB, 256 KiB pieces, same magnet for both (one tracker, `https://torrent.ubuntu.com/announce`, plus DHT) |
| Client | `curl` on the box itself, on loopback, so Wi-Fi to another machine is never the limit (players such as Vimu or MX Player read the same way) |

Method, per run, one server at a time: remove the torrent from both and wait 10 s; record idle memory; add the magnet and time until the file list is known; read the first 16 MiB (about 10 s of 1080p video); seek: 8 fresh range requests of 4 MiB at fixed points (30, 62, 15, 91, 47, 78, 5 and 55 % of the file); read 256 MiB from 20 % (capped at 90 s); remove the torrent; record the memory left 15 s later. CPU time comes from `/proc/<pid>/stat`, memory from `dumpsys meminfo` (PSS) and `/proc/<pid>/status` (RSS, threads), sampled every 2 s. Eight cold runs alternated the servers (sp ts ts sp ts sp sp ts), so swarm conditions drifting over the 10 minutes affected both equally. Raw results: [`bench/history/20261202-rtg2-vs-torrserver.jsonl`](../bench/history/20261202-rtg2-vs-torrserver.jsonl).

### Results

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

#### Earlier runs the same evening

Before the seek fix in `a5e0801`, seedpipe's seeks had a long tail (90th percentile 3.2 s, worst 5.8 s, against TorrServer's 1.75 s and 2.65 s). The cause was a new request after a seek starting with loose deadlines, and the request it replaced keeping its readahead in flight for 3 s. After the fix, a seek-only run gave seedpipe a median of 0.80 s, a 90th percentile of 1.29 s and a worst case of 1.72 s, against TorrServer's 1.31 s, 1.47 s and 3.16 s in the same session.

## Size

| | seedpipe | TorrServer |
|---|---|---|
| Android TV package | **6.85 MiB** APK with only the armv7 build; 16.5 MiB with armv7 and arm64 (0.1.0) | TorrServe client APK 11.4 MiB (MatriX.145.Client), which then downloads the server binary |
| Engine / server binary | **7.5 MiB** `libseedpipe.so` (armv7), 10.7 MiB (arm64), at `9732639`; 6.7 and 9.7 MiB in 0.1.0 | **61.4 MiB** `torrserver` (android-arm7), 61.8 MiB (android-arm64) |
| Total on the device | **7.1 MiB** code + 2.5 MiB data (Android's own accounting, 0.1.0) | about 73 MiB (client + server binary), plus a 16 MiB database file |
| Desktop binary | 12.4 MiB (macOS arm64, at `9732639`; 11.4 MiB in 0.1.0), 12.3 MiB (Linux x86_64 musl, 0.1.0) | 57–64 MiB per platform |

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

The TV runs use [`bench/vs_torrserver.py`](../bench/vs_torrserver.py) on a computer next to the box, and the Mac runs [`bench/vs_torrserver_desktop.py`](../bench/vs_torrserver_desktop.py) with both servers on the same machine; `SEEK_MODE=open` makes either seek with open ranges. The TV script drives both servers' APIs (seedpipe through `adb forward` of its loopback API, with the TV app's token; TorrServer on port 8090), runs `curl -r` on the box over `adb shell` for every read, and samples `/proc` and `dumpsys meminfo`. For a fair comparison, keep both caches equal, run one server at a time, alternate the order, start every run cold (torrent removed from both), and read on the device itself.

The 11 December TV runs used working copies of the TV script that run several seedpipe builds side by side and 16 seeks per run; they are not in the repository. The open-range mode of `bench/vs_torrserver.py` itself has not been run on a TV yet, and it needs curl 7.63 or newer on the box.
