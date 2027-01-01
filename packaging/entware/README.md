# seedpipe under Entware

For Keenetic, Netcraze and other routers that run
[Entware](https://github.com/Entware/Entware/wiki) in `/opt`, with an ARM64
(`aarch64`) or x86-64 CPU. There is no MIPS build. On OpenWrt itself use the
[OpenWrt package](../openwrt/README.md).

## Install

In Entware's shell, as root:

```bash
opkg update && opkg install curl ca-bundle && curl -fsSL https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/entware/install.sh | sh
```

[install.sh](install.sh) downloads the latest release's static Linux binary,
checks its SHA-256, starts seedpipe and prints the console's address and
token. Run it again to update; the settings, the token and the library stay.
For a certain version, a release candidate included, end the command with
`sh -s -- X.Y.Z` instead of `sh`.

It needs curl because the `wget` that comes with Entware may not do HTTPS.

| What | Where |
|---|---|
| Binary | `/opt/bin/seedpipe` |
| Settings and token | `/opt/etc/seedpipe/config.json` |
| Library | `/opt/var/lib/seedpipe` |
| Service | `/opt/etc/init.d/S99seedpipe` |
| Logs | `seedpipe.log` and `events.log` in `/tmp/seedpipe`, in RAM: a reboot clears them |

seedpipe runs as root, like other Entware services. The console uses plain
HTTP: keep port 7373 closed to the internet.

## Settings

Edit `config.json`; the [guide](../../docs/guide.md#configuration-and-lifecycle)
lists its keys. A setting made here is locked in seedpipe's own console. The
service file sets where the logs are, so `events_dir` has no effect here. Then:

```bash
/opt/etc/init.d/S99seedpipe restart
```

An update replaces the service file, but keeps it switched off if you set
`ENABLED=no` in it or removed its execute permission.

Entware's service scripts do not restart a program that stops by itself. If
the console no longer answers, start the service again. They also hide why a
start failed, such as a mistake in `config.json`. The last lines of the log say it:

```bash
tail /tmp/seedpipe/seedpipe.log
```

Versions up to 1.8.0 do not log it. To see it there, run seedpipe in the shell
(Ctrl-C stops it):

```bash
/opt/bin/seedpipe serve --config /opt/etc/seedpipe/config.json
```

To allow an app that asks for access, such as the Android TV app or Lampa, from
the router instead of the console, use the two-digit number it shows:

```bash
seedpipe access NUMBER --config /opt/etc/seedpipe/config.json
```

[Lampa](../../docs/lampa.md#setup) needs one more setting, the first time.

### Fewer writes to the drive

While something plays, seedpipe saves the position to the library every 15
minutes, and soon after playback stops. `"save_every": 60` in `config.json`
makes that every hour. With `0`, positions and watched marks are written only
when the service stops, and a power cut loses them. Versions up to 1.6.1 do not
have this setting and do not start with it, so remove it before going back to one.

### A shorter log

The log in `/tmp/seedpipe` also says what seedpipe does, with the names of
torrents. `"log_level": "warn"` in `config.json` leaves warnings and errors, and
`"error"` only what needs you. Versions up to 1.8.0 do not have this setting and
do not start with it, so remove it before going back to one.

### A new token

All browsers, apps and TVs share the token. To take access from one of them,
make a new token:

```bash
head -c 16 /dev/urandom | hexdump -ve '1/1 "%02x"'; echo
```

Put it in `config.json` in place of the old `token` and restart the service as
above. Then sign in, pair or allow the others again.

### Memory

seedpipe keeps up to 32 MiB of a video in memory. On a router with more than
2 GB of RAM, that can grow to 128 MiB while a stream downloads flat out and more
than 1 GB is free. The rest of the process comes on top. `cache` sets the first
size and `cache_burst` the second.

A torrent with very large pieces needs more than that, whatever these settings
say: seedpipe makes room for three or four pieces, so 48 MiB for 16 MiB pieces
and 96 MiB for 32 MiB pieces, up to 256 MiB. Such pieces are usual in torrents of
many tens of gigabytes. On a router with little memory, pick a smaller release.

## Moving from a setup by hand

The installer stops when it finds a seedpipe it did not install. To move that
setup, first find its library: the directory with `seedpipe.redb`.

```bash
find /opt -name seedpipe.redb
```

Then stop the service, put its file aside and remove the old binary (use your
own paths):

```bash
/opt/etc/init.d/S99seedpipe stop
mv /opt/etc/init.d/S99seedpipe /opt/etc/S99seedpipe.old
rm /opt/bin/seedpipe
mkdir -p /opt/etc/seedpipe
```

Create `/opt/etc/seedpipe/config.json` with your old token and the library's
directory. The installer keeps a file it finds there:

```json
{
  "listen": "0.0.0.0:7373",
  "lan_control": true,
  "web_ui": true,
  "token": "YOUR-TOKEN",
  "state_dir": "/opt/seedpipe/state",
  "profile": "tv",
  "no_upnp": true,
  "no_natpmp": true
}
```

If you had a `config.json` before, copy it there instead and add what it lacks.
The new service passes this file to seedpipe and sets only the logs itself, so
also move the options and environment variables of the old service file, except
those for logs, under the key names in the
[guide's table](../../docs/guide.md#configuration-and-lifecycle). seedpipe does
not start with a key it does not know.

```bash
chmod 600 /opt/etc/seedpipe/config.json
```

Then run the install command.

## Remove

```bash
/opt/etc/init.d/S99seedpipe stop
rm -rf /opt/etc/init.d/S99seedpipe /opt/bin/seedpipe /tmp/seedpipe /opt/var/log/seedpipe.log*
```

The settings and the library stay; to delete them too, remove
`/opt/etc/seedpipe` and `/opt/var/lib/seedpipe`.
