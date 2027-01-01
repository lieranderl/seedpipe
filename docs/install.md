# Install

**English** · [Русский](install.ru.md)

Every way to install seedpipe. The short version is in the [README](../README.md#install); after installing, go on to the [Quick start](../README.md#quick-start).

| You have | Use |
|---|---|
| macOS or Linux with Homebrew | [Homebrew](#homebrew-macos-and-linux) |
| Windows | [Scoop](#scoop-windows), or the [Windows archive](#windows-archive) |
| A server or NAS | [Docker](#docker), or a [release archive](#release-archives) |
| An OpenWrt router | [OpenWrt](#openwrt) |
| A Keenetic, Netcraze or other router with Entware | [Entware](#entware-keenetic-netcraze) |
| An Android TV or TV box | [Android TV](#android-tv) |
| A Samsung TV from 2021 on, or an LG TV with webOS 4.0 or newer | [Samsung TV](samsung-tv.md), [LG TV](lg-tv.md) |
| Termux or adb on Android | [Android command line](#android-command-line-termux-adb) |
| A desktop browser that should play MKV | [Desktop browser playback with HLS](#desktop-browser-playback-with-hls) |
| Another platform, or optional features | [From source](#from-source) and [Build features](#build-features) |

## Homebrew (macOS and Linux)

```bash
brew install lieranderl/seedpipe/seedpipe
brew upgrade seedpipe             # later, to update
```

The formula covers macOS (universal) and Linux on x86_64 and aarch64.
`brew services start seedpipe` runs the daemon in the background with no
options: the API only, for this computer only, without the web console (set
`"web_ui": true` in the [config file](guide.md#configuration-and-lifecycle)
to add it). `seedpipe service install -- --web-ui` instead runs it with the
options you give; see [Run as a service](#run-as-a-service).

## Scoop (Windows)

```powershell
scoop bucket add seedpipe https://github.com/lieranderl/scoop-seedpipe
scoop install seedpipe
scoop update seedpipe             # later, to update
```

The manifest covers x86_64 and ARM64. To run the daemon in the background on
Windows, use a service wrapper such as NSSM; see
[Run as a service](guide.md#run-as-a-service).

## Desktop browser playback with HLS

The web console plays MP4 and WebM directly. It also plays supported MKV files
in a desktop browser once GStreamer is installed and `--web-hls` is on.
Seedpipe itself comes with the rest: its packages and archives for macOS,
Windows, and Linux on x86_64 and aarch64 hold `seedpipe-hls-worker`, which
remuxes MKV for the browser. GStreamer stays a separate install because it is
large and nothing else in seedpipe uses it.

1. Install [seedpipe](#install), then GStreamer.

   macOS or Linux, with Homebrew:

   ```bash
   brew install gstreamer
   ```

   Windows, with Scoop (open a new terminal after the install):

   ```powershell
   scoop bucket add extras
   scoop install extras/gstreamer
   ```

   GStreamer also needs the Microsoft Visual C++ runtime, which Scoop does not
   install with it. Most PCs have it; if yours does not, install it for
   [x64](https://aka.ms/vc14/vc_redist.x64.exe) or
   [ARM64](https://aka.ms/vc14/vc_redist.arm64.exe).

   With a [release archive](#release-archives), install GStreamer with the
   base, good, bad and libav plugins as the
   [HLS worker guide](../packaging/hls/README.md) describes for each platform,
   and keep `seedpipe` and `seedpipe-hls-worker` in the same directory: the
   daemon looks for the worker beside itself, then on `PATH`.

2. Start the daemon with the web console and HLS:

   ```bash
   seedpipe serve --web-ui --web-hls
   ```

   It checks GStreamer first, and if something is missing it stops and says
   what to install. The first start after installing or upgrading GStreamer
   scans every plugin, which can take a minute or more.

3. Open [http://127.0.0.1:7373/ui](http://127.0.0.1:7373/ui) (sign in with
   the token only if you configured one), open a torrent, pick an MKV file
   and choose **Watch in browser**.

To run it in the background, install it as a service of your user (a launchd
agent on macOS, a systemd user unit on Linux) with the options it needs.
`brew services` starts the daemon without options, so stop that one first
(`brew services stop seedpipe`):

```bash
seedpipe service install -- --web-ui --web-hls
```

The prebuilt Linux worker requires glibc 2.39 or later. Everything else in
seedpipe runs without it.

**Coming from `seedpipe-hls`.** Up to 1.5.2, HLS was a package of its own.
`seedpipe-hls` still works for now, with the same files and GStreamer, but a
later release will remove it. Your library and settings stay as they are. To
switch with Homebrew:

```bash
brew install gstreamer lieranderl/seedpipe/seedpipe
brew uninstall seedpipe-hls
```

If it runs as a service, run the `seedpipe service install` command above
before you uninstall it, with every other option you gave `seedpipe-hls`: it
replaces the old service together with its options. With Scoop, run
`scoop install extras/gstreamer seedpipe/seedpipe`, then
`scoop uninstall seedpipe-hls`.

H.264 and HEVC video stay at source quality; HEVC also needs browser and
system decoder support (Safari on a Mac has it). AAC audio passes through, and
AC-3, E-AC-3 and supported DTS are converted to stereo AAC. Embedded SRT and ASS/SSA
subtitles are shown as plain text. The [HLS worker guide](../packaging/hls/README.md)
has the details.

**Web apps.** The same conversion is on the API, so a web app can play MKV
from your daemon as it plays `/stream` links: it reads the file's audio tracks,
starts a session, polls it, and hands the signed manifest URL to hls.js (no
token in the media URLs). `GET /api/v1/status` reports `"hls": true` when it is
on, and `--web-ui` is optional for it. A web app on another origin (such as
`https://app.example`) needs the daemon started with that origin listed:

```bash
seedpipe serve --web-hls --cors-origin https://app.example
```

See [Desktop HLS](http-api.md#desktop-hls) in the HTTP API reference.

## Docker

```bash
export SEEDPIPE_TOKEN="$(openssl rand -hex 16)"; echo "$SEEDPIPE_TOKEN"   # keep it: the console asks for it
docker run -d --name seedpipe --restart unless-stopped \
  -e SEEDPIPE_TOKEN -v seedpipe:/data \
  -p 7373:7373 -p 6881:6881 -p 6881:6881/udp \
  ghcr.io/lieranderl/seedpipe:latest serve --no-upnp --web-ui
```

Then open `http://<host>:7373/ui` and sign in with the token. To stay on one release, use its tag (such as `:1.11.0`) instead of `latest`, and add `--no-update-check` if the console should not say when a newer one is out.

For Docker Compose, copy [`packaging/docker/compose.yaml`](../packaging/docker/compose.yaml) into a directory, put `SEEDPIPE_TOKEN=...` in a `.env` file next to it and run `docker compose up -d`. The image needs a token, because requests from outside the container count as network control. The image cannot play MKV in the browser: it has no [HLS worker](#desktop-browser-playback-with-hls). [Docker](guide.md#docker) covers ports, state, memory, upgrades and `make image`.

## Android TV

Download `seedpipe-tv-X.Y.Z.apk` from the latest release and sideload it: copy it to the TV and open it with a file manager, or from a computer on the same network with network debugging on, run `adb connect <tv-ip>` and `adb install -r seedpipe-tv-X.Y.Z.apk`. Later releases install from the app itself (**Settings > About > Check for updates**). A Yandex station takes `seedpipe-tv-X.Y.Z-yaos.apk` instead, installed through Я.Диалоги, and its updates are installed the same way ([Yandex stations](android-tv.md#yandex-stations)). [Android TV](android-tv.md#install) has the details, the app's settings and how to build the APK yourself.

## Android command line (Termux, adb)

The Android archives hold a standalone `seedpipe` for Android's own libc. Pick the archive that matches the device's userspace ABI (`adb shell getprop ro.product.cpu.abilist`) and run it from Termux or from `adb shell`; see [Standalone binary](android-tv.md#standalone-binary).

## Release archives

Prebuilt downloads start with version 0.1.0. Every release on the [Releases page](https://github.com/lieranderl/seedpipe/releases) carries the files below, a `SHA256SUMS` file, and `THIRD-PARTY-LICENSES.txt`. `X.Y.Z` stands for the release's version, such as 1.0.0.

| Platform | Targets | Download |
|---|---|---|
| Linux | x86_64, aarch64, armv7, i686, riscv64 | `seedpipe-X.Y.Z-linux-ARCH.tar.gz`: a static musl binary, no dependencies |
| macOS | Apple silicon and Intel | `seedpipe-X.Y.Z-macos-universal.tar.gz`: a universal binary |
| Windows | x86_64, ARM64 | `seedpipe-X.Y.Z-windows-x86_64.zip`, `-windows-arm64.zip`: `seedpipe.exe`, C runtime linked in |
| FreeBSD | x86_64 | `seedpipe-X.Y.Z-freebsd-x86_64.tar.gz` |
| Android TV | arm64-v8a, armeabi-v7a | `seedpipe-tv-X.Y.Z.apk`: the TV app with the engine built in, for both; `seedpipe-tv-X.Y.Z-armeabi-v7a.apk`, `-arm64-v8a.apk`: smaller, for one ABI; `seedpipe-tv-X.Y.Z-yaos.apk`: the same for Yandex stations |
| Android (command line) | arm64-v8a, armeabi-v7a | `seedpipe-X.Y.Z-android-arm64-v8a.tar.gz`, `-android-armeabi-v7a.tar.gz`: a standalone binary for Termux or adb |
| OpenWrt | ARM64, x86_64 | `seedpipe-X.Y.Z-openwrt-ARCH.ipk` (24.10 and older) and `.apk` (25.12, not an Android app): [router packages](#openwrt); from 1.5.2 on |
| Samsung TV | Tizen 6.0 and newer | `seedpipe-X.Y.Z-samsung-tizen.tpk`: [Samsung TV](samsung-tv.md); from 1.7.0 |
| LG TV | webOS 4.0 and newer | `seedpipe-X.Y.Z-lg-webos.ipk`: [LG TV](lg-tv.md); from 1.7.0 |
| Browser extension | Chrome 140 or newer | `seedpipe-browser-X.Y.Z.zip`: the [Chrome extension](browser-extension.md), to unpack and load; easier from the [Chrome Web Store](https://chromewebstore.google.com/detail/seedpipe/kikdmfmeeegmmfedbanadhomnlnfbgfk); from 1.4.0 |
| Docker | amd64, arm64, arm/v7 | `ghcr.io/lieranderl/seedpipe:X.Y.Z`, and `latest` for the newest stable release |

Each archive holds one directory, `seedpipe-X.Y.Z-NAME/`, with the binary, README, LICENSE, NOTICE and THIRD-PARTY-LICENSES.txt. The macOS, Windows, and Linux x86_64 and aarch64 archives also hold `seedpipe-hls-worker` and HLS.md, for [browser playback of MKV](#desktop-browser-playback-with-hls) with GStreamer. The [release workflow](release.md) builds, size-gates and checksums every artefact, and signs them where keys are configured; [Artefacts](release.md#artefacts) describes every file.

### Linux, FreeBSD and macOS archives

```bash
v=1.11.0   # set this to the version you want from the Releases page
base=https://github.com/lieranderl/seedpipe/releases/download/v$v
curl -LO "$base/seedpipe-$v-linux-x86_64.tar.gz" -LO "$base/SHA256SUMS"
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf "seedpipe-$v-linux-x86_64.tar.gz"
sudo install "seedpipe-$v-linux-x86_64/seedpipe" /usr/local/bin/
seedpipe --version
```

To [play MKV in a browser](#desktop-browser-playback-with-hls), install the worker next to it from the same directory (macOS, and Linux on x86_64 and aarch64):

```bash
sudo install "seedpipe-$v-linux-x86_64/seedpipe-hls-worker" /usr/local/bin/
```

Set `v` to the latest version and swap `linux-x86_64` for your platform's name from the table. On macOS, where `sha256sum` may be missing, compare `shasum -a 256 FILE` with the file's line in `SHA256SUMS`. `gh attestation verify FILE --repo lieranderl/seedpipe` (GitHub CLI 2.49 or later) also checks that a file was built by this repository's release workflow; see [Checking a download](release.md#checking-a-download).

### OpenWrt

Releases from 1.5.2 on carry packages for routers with an ARM64 (`aarch64`) or x86-64 CPU. On the router, as root, with OpenWrt 24.10 or newer:

```bash
wget -O- https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/openwrt/install.sh | sh
```

It installs seedpipe as a service and prints the console's address and token. Run it again to update. A firmware upgrade keeps the settings and the library, but not the package: run it once more afterwards. The [package guide](../packaging/openwrt/README.md) covers the settings, memory, a library on a USB drive and installing without the script. [Lampa](lampa.md) needs one more setting. The Android TV app can [show and play the router's library](android-tv.md#another-seedpipe-on-the-network).

The packages were checked on OpenWrt 24.10 and 25.12 in virtual machines. On a real router, one user of a test package on ImmortalWrt 24.10 has reported the console and Lampa pairing working; if you try one, please [tell us how it went](https://github.com/lieranderl/seedpipe/discussions).

#### OpenWrt without a package

On another CPU, use the static Linux binary. These steps were checked with 1.5.1 on OpenWrt 25.12 (aarch64) in a virtual machine with 256 MB of RAM.

| `uname -m` on the router | Archive |
|---|---|
| `aarch64` | `linux-aarch64` |
| `armv7l` | `linux-armv7`; needs a CPU with a hardware FPU (VFP), which some routers lack |
| `x86_64` | `linux-x86_64` |
| `i686` | `linux-i686` |
| `riscv64` | `linux-riscv64` |
| `mips`, `mips64` | none: there is no MIPS build |

The binary takes about 13 MB of storage. In that check the process used 10 MB of RAM at rest and up to 52 MB while streaming, with the options below. A torrent with very large pieces takes [more](../packaging/openwrt/README.md#memory).

Unpack the archive on your computer and copy the binary to the router (use its address and your archive's name):

```bash
ssh root@192.168.1.1 'cat > /usr/bin/seedpipe && chmod +x /usr/bin/seedpipe' < seedpipe-X.Y.Z-linux-aarch64/seedpipe
```

`seedpipe service install` needs systemd, which OpenWrt does not have. Create `/etc/init.d/seedpipe` on the router instead, with a long token of your own:

```sh
#!/bin/sh /etc/rc.common
USE_PROCD=1
START=95
STOP=10

start_service() {
    procd_open_instance
    procd_set_param command /usr/bin/seedpipe serve --web-ui \
        --profile tv --cache-burst off \
        --listen 0.0.0.0:7373 --lan-control \
        --state-dir /etc/seedpipe
    procd_set_param env SEEDPIPE_TOKEN="your-token" SEEDPIPE_EVENTS_DIR=/tmp/log/seedpipe SEEDPIPE_SYSLOG=1
    procd_set_param respawn
    procd_set_param stdout 1
    procd_set_param stderr 1
    procd_close_instance
}
```

`STOP=10` lets seedpipe close its library before a reboot. Then start it, now and at every boot:

```bash
chmod 700 /etc/init.d/seedpipe
/etc/init.d/seedpipe enable
/etc/init.d/seedpipe start
logread -e seedpipe
```

The console is at `http://192.168.1.1:7373/ui`. It uses plain HTTP, so do not open port 7373 to the WAN; OpenWrt's default firewall keeps it closed.

A firmware upgrade keeps only the files it is told to. To keep seedpipe, its token and its library:

```bash
printf '/etc/init.d/seedpipe\n/etc/rc.d/S95seedpipe\n/etc/rc.d/K10seedpipe\n/etc/seedpipe/\n/usr/bin/seedpipe\n' >> /etc/sysupgrade.conf
```

Run `/etc/init.d/seedpipe stop` before the upgrade: it copies the library while seedpipe still runs, without the latest positions.

The library is written to the router's flash, rarely while you watch; `SEEDPIPE_EVENTS_DIR` keeps the log of warnings in RAM. With a USB drive mounted, point `--state-dir` at a directory on it; the drive keeps it through a firmware upgrade, so leave that path out of `sysupgrade.conf`, which would copy it onto the flash. To update seedpipe, run `/etc/init.d/seedpipe stop`, copy the new binary as above and start it again.

### Entware (Keenetic, Netcraze)

For routers with an ARM64 (`aarch64`) or x86-64 CPU and [Entware](https://github.com/Entware/Entware/wiki) installed in `/opt`. There is no build for MIPS, which many Keenetic models have; `uname -m` prints the CPU. In Entware's shell, as root:

```bash
opkg update && opkg install curl ca-bundle && curl -fsSL https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/entware/install.sh | sh
```

It installs seedpipe, starts it at every boot and prints the console's address and token. Run it again to update. The [Entware guide](../packaging/entware/README.md) covers the settings, memory, moving from a setup by hand and removal. [Lampa](lampa.md) needs one more setting.

The installer was checked with Keenetic's Entware set in an ARM64 virtual machine, not yet on a real router; if you try it, please [tell us how it went](https://github.com/lieranderl/seedpipe/discussions).

### Windows archive

Unpack the Windows zip and put `seedpipe.exe` on your `PATH`, with
`seedpipe-hls-worker.exe` in the same directory if you want to
[play MKV in a browser](#desktop-browser-playback-with-hls);
`Get-FileHash seedpipe-X.Y.Z-windows-x86_64.zip` prints the SHA-256 to
compare with `SHA256SUMS`.

## From source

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

seedpipe is pure Rust plus two C crypto libraries (ring and aws-lc), so it builds wherever Rust has a standard library. The [`Makefile`](../Makefile) wraps the common builds, including cross-builds for Linux and Android: run `make` to list the targets.

## Build features

Every release build has the default features: the archives for all platforms, Homebrew, Scoop, the Docker image and the engine in the TV APK. The others need a build from source.

| Cargo feature | Default | Adds |
|---|---|---|
| `persist` | on | Library, resume marks and settings survive restarts |
| `web-ui` | on | The web console at `/ui`, and phone pairing by QR code |
| `api-docs` | on | The interactive API reference at `/api/docs` |
| `lampa` | on | The Lampa plugin at `/seedpipe.js` |
| `dlna` | on | `serve --dlna`: a read-only DLNA media server for smart TVs, Kodi and VLC on the LAN (off until you pass it) |
| `proxy` | off | `--proxy socks5://…`, `--bind-interface`, `--bind-address` |
| `mse` | on | BitTorrent protocol encryption, `--encryption` |
| `blocklist` | off | An IP blocklist for peers, `--blocklist` |
| `mdns` | off | `serve --mdns` advertises the daemon as `HOST.local` (Unix only) |

A few things depend on the platform rather than on the build:

- **Desktop HLS** (`--web-hls`) is not on Android or in the Docker image. It needs GStreamer, and the prebuilt worker comes only for macOS, Linux x86_64 and aarch64, and Windows; elsewhere, [build it yourself](../packaging/hls/README.md).
- **`seedpipe service`** supports Linux (systemd) and macOS (launchd).
- **Keeping the computer awake** while streaming works on macOS and Windows.

```bash
cargo build --locked --release -p seedpipe --features proxy,blocklist
cargo build --locked --release -p seedpipe --no-default-features --features persist   # smallest daemon
```

## Run as a service

`seedpipe service install` sets up a systemd user unit on Linux or a launchd agent on macOS, and can print a sandboxed system-wide unit. On Windows, run it under NSSM. See [Run as a service](guide.md#run-as-a-service).

```bash
seedpipe service install -- --web-ui
```
