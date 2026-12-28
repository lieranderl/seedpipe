# seedpipe on LG webOS TVs

An `.ipk` that runs the seedpipe server on the TV itself, without root, through
LG's Developer Mode. [LG TV](../../docs/lg-tv.md) tells how to install and use
it. Every release carries it, next to the [package for Samsung TVs](../tizen).

| TV | What has been tried |
|---|---|
| OLED G5, webOS 11.2 (sold as webOS 26) | The first build: the server starts, stays up after the app is left and answers Lampa. It looked up no host name, so no torrent started. Names are looked up in two other ways since |
| Not named | A build before 1.7.0: a tester reports that everything works, with Lampa installed as an app of its own |

The app has one main screen: it starts the server when opened, shows how it is, the
addresses for Lampa and for the web console, answers Lampa's request for access
and makes a report to send back. A QR code opens the web console on a phone and
signs it in, with the one-time code of `seedpipe pair`. The token is on the
screen only when the server gives no code: people post photos of it. The library
and the player are the web console's and Lampa's. **Support Seedpipe** opens a
second screen with the ways to donate, the same as in the Android TV app. The
page makes those QR codes itself, so they need neither the server nor the service.

## Build

```bash
make licenses                 # THIRD-PARTY-LICENSES.txt
packaging/webos/servers.sh    # the two servers, in target/webos/servers
packaging/webos/build.sh      # target/webos/seedpipe-X.Y.Z-lg-webos.ipk
```

A release does this in CI (`.github/actions/build-tv-packages`).
[build.sh](build.sh) packs the servers with LG's `ares-package`. The package
names the commit it was built from, and the app restarts a server that another
package has started.

## How it works

| Part | What it does |
|---|---|
| `app/` | The page: ES5 and plain CSS, for Chromium 38 (webOS 3) and newer |
| `service/service.js` | The Luna service, `io.seedpipe.webos.service`. webOS ends it five idle seconds after a call |
| `service/engine.js` | Finds a folder it may write to and a place the binary may run from, starts it, asks it over HTTP, stops it. ES5 for Node.js 0.12 (webOS 3 and 4) |

- Which folders a service may write to, and run a file from, differs between
  webOS versions, so the service tries them: first the binaries in the package,
  then copies next to the data. The data is in the first of
  `/media/developer/seedpipe`, `/media/internal/.seedpipe`,
  `/media/developer/temp/seedpipe` and `/tmp/seedpipe` that takes files.
- webOS is reported to end a service together with the processes it started
  itself, so a shell that is gone at once starts the server. A second small
  shell stays with it and logs how it ended: `--- ended: 137` is a kill, as when
  the TV needs memory, 0 is a normal stop.
- An app sees no `/etc/resolv.conf`, and the release's static binary found no
  name on the TV: musl asks 127.0.0.1 for a name's IPv4 and IPv6 addresses and
  fails unless both are answered, while the TV's Node.js got its answers. So
  `bin/seedpipe` is linked against the TV's C library and asks as the TV's
  programs do. `bin/seedpipe-static` asks for IPv4 alone first
  ([getaddrinfo.c](getaddrinfo.c)). The service runs the first of the two that
  finds a name, without a network the one that did before, and the report says
  how each did.
- The settings are in `config.json` there: the `tv` profile without the cache
  burst, web console, control from the network and web apps on, DLNA off. DLNA
  would only serve other TVs: the server refuses it to its own device. The token
  is made on the TV at the first start.
- What `config.json` sets is greyed out in the web console, so it has only what
  the app needs. Up to 1.7.0 it also turned UPnP and NAT-PMP off; the next start
  takes that out and leaves the rest as it is.
- The package brings Mozilla's root certificates, since older TVs have outdated
  ones.

## Test without a TV

```bash
mkdir tv && cd tv    # a new, empty folder
ar x ../target/webos/seedpipe-X.Y.Z-lg-webos.ipk && tar -xzf data.tar.gz
../packaging/webos/test/test.js usr/palm/services/io.seedpipe.webos.service
../packaging/webos/test/tv.js usr/palm/applications/io.seedpipe.webos usr/palm/services/io.seedpipe.webos.service
```

The first takes the service through start, stop, a crash, Lampa's request, a
phone's sign-in and the report; the second serves the page on
`http://127.0.0.1:8099`. The packaged binaries need an ARM machine or qemu's binfmt handler, and the first
one an ARM C library (`libc6-armel-cross` and
`QEMU_LD_PREFIX=/usr/arm-linux-gnueabi` on Ubuntu); or put a build for your
computer in the service's `bin/`. `TV_NODE` names the Node.js that runs
the service: try 0.12.2, which LG's webOS 3 and 4 have. `test/choose.js` checks
which of the two servers is started, with shell scripts in their place, and
`test/support.js` that the ways to donate lead where the READMEs do.

LG's [webOS TV Simulator](https://webostv.developer.lge.com/develop/tools/simulator-installation)
runs the package's app and service too, with the web engine of the chosen webOS
version, on a Linux PC that can run the ARM binary (qemu again). Open the app's
folder with **App** and add the service's with **Service**. It answers only for
services whose name starts with `com.`, so replace `io.seedpipe.webos` with
`com.seedpipe.webos` in a copy first. It has none of a TV's limits on files,
processes and memory.

## Limits without root

- Nothing starts at power-on: open the app once after the TV was off.
- Developer Mode lasts 1000 hours, unless **EXTEND** is pressed in LG's app. It
  also ends after about ten starts without a network, or when the same account
  signs in on another TV. The TV then removes every app installed through it.
- webOS may end the server to free memory. The app says so when it is opened.
- Removing the app leaves its data folder on the TV. The server ends about 30
  seconds later. An update can end it as well: webOS mounts the service's folder,
  and a replaced one looks empty to the running server.
- The app speaks English and Russian only so far.
