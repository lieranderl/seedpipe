# seedpipe on Samsung TVs

A `.tpk` that runs the seedpipe server on the TV itself, without root, through
Samsung's Developer Mode. [Samsung TV](../../docs/samsung-tv.md) tells how to
install and use it. Every release carries it, next to the
[package for LG TVs](../webos).

| TV | What has been tried |
|---|---|
| QE65S95B (2022), Tizen 6.5 | The app installs with the test certificates, and over an older version it keeps token and torrents. The server runs from the app's folder with 9 to 50 MB of memory, finds names and peers, and starts and stops in a row. Lampa connects at the network address; films play and seek in both of its players. The release's package installs with Apps2Samsung on a Mac and runs, and an update with it keeps the library. A film goes on after a pause of more than 5 minutes. Not yet tried: a full-length film, standby, a night off |

The app has one main screen: it starts the server when opened, shows how it is, the
address for Lampa and for the web console, and answers Lampa's request for
access. A QR code opens the web console on a phone and signs it in. The library
and the player are the web console's and Lampa's. **Support Seedpipe** opens a
second screen with the ways to donate, the same as in the Android TV app.

## Which TVs

| Tizen | TVs | |
|---|---|---|
| 6.0 and newer | 2021 and newer | What the package is for. Other apps start a server of their own there |
| 5.5 and older | up to 2020 | Not supported: Samsung blocks an app's own programs and libraries |

This is what other projects report. Only the table above is tested.

## Build

```bash
make licenses                         # THIRD-PARTY-LICENSES.txt
packaging/webos/servers.sh            # the two servers, the same as for LG
packaging/tizen/build.sh              # target/tizen/seedpipe-X.Y.Z-samsung-tizen.tpk
```

A release does this in CI (`.github/actions/build-tv-packages`). With
`--developer` the name ends in `-developer.tpk`, and the service answers a
computer on the home network that sends the key in `target/tizen/key`: such a
package is only for your own TV.

## Install

On the TV open Apps, type `12345`, turn Developer Mode on, enter the computer's
address as Host PC IP and restart the TV. Then, on that computer:

```bash
packaging/tizen/tv.py TV_ADDRESS install seedpipe-X.Y.Z-samsung-tizen-developer.tpk
packaging/tizen/tv.py TV_ADDRESS launch io.seedpipe.tizen
curl -H "X-Seedpipe-Key: $(cat target/tizen/key)" http://TV_ADDRESS:7374/report
```

The package is signed with the test certificates of Tizen's .NET SDK, which hold
no secret. A TV from 2023 on is reported to refuse them and to need certificates
that Samsung makes for that one TV. Apps2Samsung and TizenBrew Installer get
those and sign the package again; `build.sh` takes them from its environment.
Both tools write a new archive without the files' permissions. That does no
harm: the TV makes the files in `bin/` executable itself (seen on Tizen 6.5), and
where one does not, the service runs copies from its data folder. An app signed
by another author installs only once the old one is removed, and its data goes
with it.

Both test certificates have ended already: the author's in 2019, the
distributor's in 2022. "Tizen Developers CA", which issued the author's, ends on
1 January 2027. By Tizen's published code (`SignatureValidator.cpp` in cert-svc)
that does no harm: when a signer's certificate has ended, the TV checks the chain
at the middle of that certificate's life, when the CA was still valid. An
`openssl` check at those dates agrees; an install after that day is still to be
tried. Keep these certificates: a new one from the same CA with a later end date
would be checked at today's date, when the CA has ended, and fail.

## How it works

| Part | What it does |
|---|---|
| `app/` | The app on the screen, .NET with Tizen's NUI |
| `service/Program.cs` | The background app that the first one starts, a process of its own |
| `service/Engine.cs` | Finds a place the binary may run from, starts it, asks it over HTTP, stops it, and writes the report |
| `service/Spawn.cs` | Starts the server apart from the service |
| `service/Qr.cs` | QR codes: the service makes the one for a phone, the app those of the ways to donate |
| `service/Control.cs` | HTTP on port 7374, for the screen's app and a developer's computer |
| `tv.py` | Installs and starts the package, in place of Tizen Studio |

- A TV takes web and .NET apps only, so a .NET service starts the server as a
  child process: from the app's folder, else from a copy in the data folder, the
  cache folder or `/tmp`.
- The TV ends an app together with its process group, so the server gets a session
  of its own (`service/Spawn.cs`) and can go on without the service. A shell waits
  for it and logs how it ended: `ended: 137` is a kill, as when the TV needs
  memory. A TV that keeps the shell from the app leaves that line to the service,
  and it is missing when the service ended first ("started without a shell").
- The app's main loop on the TV waits for every child of the process and takes
  their exit codes. .NET's `Process` then waits in vain or ends the whole
  service, so nothing here uses it. "Exit codes" in the report counts them.
- Lampa on the same TV needs the TV's network address, not 127.0.0.1: the TV
  labels connections there by app ("Network labels" in the report), and lets an
  app reach only itself.
- The QR code has the console's address with a one-time code, never the token, as
  in the Android TV app. The server forgets a code after 5 minutes and once a
  phone has used it, and does not tell which. So the app asks for a new one when
  it is opened or shown again, after 4.5 minutes on the screen, and when somebody
  selects New code. The token is on the screen only when the server makes no code:
  people post photos of it.
- The service also notes when the TV has paused it.
- `lib/libseedpipe-probe.so` does nothing: the report says whether the TV loads
  it, which would be the other way to run the server.
- The settings and the two servers are those of the LG package. So are the
  addresses of the ways to donate, which `packaging/webos/test/support.js`
  compares with the READMEs.

## Test without a TV

```bash
unzip target/tizen/seedpipe-X.Y.Z-samsung-tizen.tpk -d unpacked
dotnet run --project packaging/tizen/test -- unpacked
packaging/tizen/test/fake_tv.py
```

The first takes exit codes away as a TV does. It needs an ARM machine or qemu's
binfmt handler, an ARM C library (`libc6-armel-cross` and
`QEMU_LD_PREFIX=/usr/arm-linux-gnueabi` on Ubuntu) and the free ports 7373 and
7374. Nothing here runs the screen's app: Samsung has no emulator for Tizen 6.0
and 6.5.

## Limits

- Nothing starts at power-on: open the app once after the TV was off.
- The TV does not end the server with the app it removes. The server's launcher
  does, about 30 seconds later, and an app installed before that stops it first.
  On a TV that keeps `/bin/sh` from apps there is no launcher: the server then
  goes on until the TV is switched off or the app is installed again.
- The app speaks English and Russian only so far.
