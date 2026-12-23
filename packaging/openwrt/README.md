# OpenWrt packages

`.github/scripts/build-openwrt.py` wraps the static Linux binary of a release
archive as an `.ipk` (OpenWrt 24.10 and older) and an `.apk` (25.12 and newer;
not an Android app). Releases do not carry these packages yet.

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

## Install

Copy the package to `/tmp` on the router, with `scp -O` as OpenWrt has no SFTP
server. It is not signed, so `apk` needs `--allow-untrusted`:

```bash
apk add --allow-untrusted /tmp/seedpipe-1.5.1-openwrt-aarch64_generic.apk   # 25.12
opkg install /tmp/seedpipe-1.5.1-openwrt-aarch64_generic.ipk                # 24.10
uci get seedpipe.main.token                                                 # the console's token
```

The daemon starts at once and at every boot, as its own user, with the console
at `http://ROUTER-IP:7373/ui`. It uses plain HTTP: keep the port closed on the
WAN. Installing a newer package updates it.

### Moving from the manual setup

If you set seedpipe up [by hand](../../docs/install.md#openwrt) before, note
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
