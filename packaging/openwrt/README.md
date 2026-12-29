# OpenWrt packages

`.github/scripts/build-openwrt.py` wraps the static Linux binary of a release
archive as an `.ipk` (OpenWrt 24.10 and older) and an `.apk` (25.12 and newer;
not an Android app). Releases from 1.5.2 on carry both.

## Build

It needs Python 3 only. Give it the unpacked archive, its version, the
router's package architecture and an output directory:

```bash
.github/scripts/build-openwrt.py seedpipe-1.5.1-linux-aarch64 1.5.1 aarch64_generic target/openwrt
```

The router prints its architecture with `cat /etc/apk/arch` (25.12) or
`opkg print-architecture` (24.10). The script lists the ones it knows; there is
no MIPS binary to package. Add `--revision 2` and so on when the package
changes but seedpipe's version does not: `opkg` skips a version it already has.

`.github/scripts/openwrt-release.sh` builds a release's whole set.

## Install

On the router, as root:

```bash
wget -O- https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/openwrt/install.sh | sh
```

[install.sh](install.sh) picks the latest release's package for the router,
checks its SHA-256, installs it and prints the console's address and token. Run
it again to update. For a certain version, a release candidate included, end
the command with `sh -s -- X.Y.Z` instead of `sh`.

The script needs OpenWrt 24.10 or newer. On 23.05 run
`opkg update && opkg install wget-ssl` first: the built-in `wget` there cannot
download from GitHub.

### By hand

Download the package from the
[release](https://github.com/lieranderl/seedpipe/releases) on a computer. Copy
it to `/tmp` on the router, with `scp -O` as OpenWrt has no SFTP
server. ARCH is what the router prints as in [Build](#build). The package is
not signed, so `apk` needs `--allow-untrusted`:

```bash
apk add --allow-untrusted /tmp/seedpipe-X.Y.Z-openwrt-ARCH.apk   # 25.12
opkg install /tmp/seedpipe-X.Y.Z-openwrt-ARCH.ipk                # 24.10
uci get seedpipe.main.token                                      # the console's token
```

The daemon starts at once and at every boot, as its own user, with the console
at `http://ROUTER-IP:7373/ui`. It uses plain HTTP: keep the port closed on the
WAN. Installing a newer package updates it.

### Moving from the manual setup

If you set seedpipe up [by hand](../../docs/install.md#openwrt-without-a-package) before, note
the token, `--state-dir` and any other options in `/etc/init.d/seedpipe`, then
remove that setup:

```bash
/etc/init.d/seedpipe stop; /etc/init.d/seedpipe disable
rm /etc/init.d/seedpipe /usr/bin/seedpipe
sed -i '/seedpipe/d' /etc/sysupgrade.conf
```

Install the package, then give it the old token, and the old `--state-dir` if
that was not `/etc/seedpipe`. The package takes over the library there:

```bash
uci set seedpipe.main.token='YOUR-TOKEN'
uci set seedpipe.main.state_dir='/mnt/sda1/seedpipe'
uci commit seedpipe
/etc/init.d/seedpipe reload
```

## Settings

They are in `/etc/config/seedpipe`. `uci commit` drops the comments in that
file; [seedpipe.config](seedpipe.config) keeps them.

```bash
uci set seedpipe.main.cache=48MiB
uci commit seedpipe
/etc/init.d/seedpipe reload
```

Use the service's `reload`: `reload_config` misses the first change to a config
file that was added since the router started. A setting made here is locked in
seedpipe's own console.

If the service does not start, `logread -e seedpipe` says why.

To allow an app that asks for access, such as the Android TV app or Lampa, from
the router instead of the console, use the two-digit number it shows:

```bash
SEEDPIPE_TOKEN="$(uci get seedpipe.main.token)" seedpipe access NUMBER
```

[Lampa](../../docs/lampa.md#setup) needs one more setting, the first time.

### A new token

All browsers, apps and TVs share the token. To take access from one of them,
make a new token, then sign in, pair or allow the others again:

```bash
uci set seedpipe.main.token="$(head -c 16 /dev/urandom | hexdump -ve '1/1 "%02x"')"
uci commit seedpipe
/etc/init.d/seedpipe reload
uci get seedpipe.main.token
```

### The log

`logread -e seedpipe` shows warnings (`daemon.warn`) and errors (`daemon.err`),
and a few lines about each start (`daemon.info`). To log errors only:

```bash
uci set seedpipe.main.log_level='error'
uci commit seedpipe
/etc/init.d/seedpipe reload
```

Each start still adds a line with seedpipe's address (`daemon.info`). `info` and
`debug` log more, `info` with the names of torrents. The console keeps showing
the last warnings in **Settings > About**. Until a version newer than 1.8.0 is
installed, the setting does nothing.

### Memory

seedpipe keeps up to 32 MiB of a video in memory. On a router with more than
2 GB of RAM, that can grow to 128 MiB while a stream downloads flat out and more
than 1 GB is free. The rest of the process comes on top. `cache` sets the first
size and `cache_burst` the second.

A torrent with very large pieces needs more than that, whatever these settings
say: seedpipe makes room for four pieces, so 64 MiB for 16 MiB pieces and
128 MiB for 32 MiB pieces, up to 256 MiB. Such pieces are usual in torrents of
many tens of gigabytes. On a router with little memory, pick a smaller release.

### What is written to the flash

The library, `seedpipe.redb` in `/etc/seedpipe`: when you add or remove a
torrent or change a setting, soon after playback stops, every 15 minutes while
something plays, and about once a day for the addresses that help find peers. The
log of the last warnings, `events.log`, is in RAM, in `/tmp/log/seedpipe/main`,
and a reboot clears it.

`save_every` changes the 15 minutes. With 0, positions and watched marks are
written only when the service stops, as it also does before a reboot; a power
cut or a [firmware upgrade](#firmware-upgrades-and-removal) loses them. Torrents
and settings are still saved at once:

```bash
uci set seedpipe.main.save_every=0
uci commit seedpipe
/etc/init.d/seedpipe reload
```

### The library on a USB drive

Create an empty directory on the mounted drive and name it. The drive needs a
Linux filesystem such as ext4, as the daemon does not run as root:

```bash
mkdir /mnt/sda1/seedpipe
uci set seedpipe.main.state_dir=/mnt/sda1/seedpipe
uci commit seedpipe
/etc/init.d/seedpipe reload
```

The new directory starts empty. To take the current library along, stop the
service before these commands, run `cp -a /etc/seedpipe/. /mnt/sda1/seedpipe/`
after the `mkdir`, and use `start` in place of `reload`.

While the drive is missing the service waits. It starts by itself once OpenWrt
mounts the drive (an enabled entry in `/etc/config/fstab`, with `block-mount`
installed); after mounting by hand, run `/etc/init.d/seedpipe start`.

## Firmware upgrades and removal

The settings and `/etc/seedpipe` survive a firmware upgrade and removing the
package. The package itself has to be installed again after a firmware upgrade.
A library on a USB drive stays on the drive; a `state_dir` elsewhere on the
flash needs its own line in `/etc/sysupgrade.conf`.

The upgrade copies the library while seedpipe still runs. Stop it first, so that
the latest positions are in the copy:

```bash
/etc/init.d/seedpipe stop
```
