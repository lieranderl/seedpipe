# Security policy

## Supported versions

seedpipe 1.0.0 is the first stable release (0.1.0 was the first release). Security fixes go into the latest release and the `main` branch only.

| Version | Supported |
|---|---|
| 1.x, latest release | Yes |
| `main` | Yes |
| Older releases (earlier 1.x, all 0.x) | No; upgrade to the latest release |

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub's **Report a vulnerability** button on this repository's **Security** tab, not in a public issue. Include the version (`seedpipe --version`, or **Settings > About** in the TV app), the platform, how the daemon was started (flags and config, with the token removed) and the steps to reproduce.

You can expect an acknowledgement within a week. Once a fix is released, the advisory is published with credit to the reporter unless you ask otherwise.

Privacy problems, such as data sent somewhere [PRIVACY.md](PRIVACY.md) does not mention, are reported the same way.

## Scope

In scope: the `seedpipe` binary and daemon (HTTP API, web console, playback links, pairing, TLS, egress control, `.torrent` link fetching, the update check, the DLNA server), the Android TV app (its updater included), the apps for Samsung and LG TVs, the Lampa plugin served by seedpipe, and the release artefacts: archives, the TV APK, the OCI image and [`packaging/docker/compose.yaml`](packaging/docker/compose.yaml).

Out of scope: content shared over BitTorrent, and what peers, trackers and the DHT learn by design (see [PRIVACY.md](PRIVACY.md#what-others-see-when-you-use-bittorrent)).

## Security model

The user guide describes it in [TLS and token auth](docs/guide.md#tls-and-token-auth) and [Remote access](docs/guide.md#remote-access), and for the TV app [Android TV](docs/android-tv.md). In short:

- Management is loopback-only by default. The packages that listen on the network from the first start are named below.
- With a token set (`SEEDPIPE_TOKEN`), players get signed links, and other devices need the token over HTTPS or with `--lan-control`. The links expire (after 4 hours by default, 12 at most) unless **Settings > Playback links** in the web console is set to **Permanent** (off by default). Then whoever has a link can play that file, or the whole torrent when the link is a playlist or comes from one, as with **Play all**, whenever the setting is on. Turning it off stops these links, turning it on again brings the same ones back, and only a new token ends them for good. A link never allows anything but playing.
- Without a token, playback (`/stream`, `/playlist`) answers only this machine, like management, with a Host check against DNS rebinding. Other devices get `401`. A reverse proxy or tunnel on this machine connects from it, so through one anyone who reaches the proxy can play, and may be able to manage the server too: set a token before you add one. Adding a torrent with `GET /stream?temporary=true` is management, not playback: without a token it is answered only on this machine, through a loopback address, and not to another site's page unless its origin is listed with `--cors-origin`.
- A single management token grants full control; scoped tokens are not implemented yet.
- Plain-HTTP LAN access (`--lan-control`, the TV app's web console) sends the token or pairing code in cleartext; use it only on a network you trust.
- The TV app can use another seedpipe on the network (**Settings > Server**). It gets that server's token through the same request and number as below, keeps it in the app's private storage without showing it, and sends it with every request, in cleartext unless the address starts with `https://`. Nothing proves a plain-HTTP server's identity: whoever takes over its address on the network receives the token. For this the app's network configuration allows cleartext in general, as Android cannot limit it to local addresses; it stays refused for GitHub, where updates come from.
- Wrong token guesses are limited to about one a second per client: from other devices by address, and from browser pages on the same machine (cross-site requests) by page origin. A pairing code is valid for five minutes, works once and is burned after five wrong guesses.
- Anyone who can reach the server may ask for access (`POST /api/v1/access/ask`) and so put a question with a name of their choice in front of you; on the TV app that is any device on the network and any web page open there. Asking gives nothing: the token goes only to the request you allow, so check that the app shows the same number. At most eight requests from other devices wait, two per device, for five minutes each.
- Any app on the device can hand the TV app a magnet link or `.torrent` file, and it asks before adding one. **Links from other apps > Play at once** (off by default) drops that question, so any installed app can start a torrent there. Links a browser marks as opened from a web page still ask; that mark is the sender's, so it guards against web pages in a browser, not against a hostile app. A title, a category and a poster's address sent with it are only shown: the server checks them as in any add, and the app loads the poster over HTTPS only, once the torrent is added.
- Web pages on other origins can call the API only when `--cors-origin` lists them; `--cors-origin '*'` requires a token. The web console never allows other origins.
- The Docker image listens on all of the container's addresses with LAN control on, so it refuses to start without a token. The OpenWrt and Entware packages and the apps for Samsung and LG TVs also listen on the network with LAN control on, always with a token, which is made on the device.
- The apps for Samsung and LG TVs accept pages of every origin (`cors_origins: ["*"]`), because Lampa on the TV is such a page. A page still needs the token. The QR code on the TV's screen holds a pairing code, not the token, and the app shows who asks for access and lets you allow or refuse it.
- `.torrent` links added over the API are fetched only from public addresses, so a client cannot make the server reach its own loopback services, the LAN or a cloud metadata endpoint. `--fetch-private` (or `"fetch_private": true` in the config file) lifts this, for example for a Jackett or Prowlarr on the LAN; through `--proxy` the proxy resolves host names, so only addresses written in links (and `localhost`) are refused. The TV app has no such switch.
- The daemon's update check (on by default; `--no-update-check` or the `update_check` setting turns it off) reads only a version number from GitHub's latest-release answer, from `api.github.com` over HTTPS with no redirects followed, and builds the release link itself, so the answer cannot point the console or the TV at another site. The daemon downloads and installs nothing. The TV app installs an update only after you select **Update**, and only an APK whose SHA-256 matches the release's `SHA256SUMS` and that is signed with the installed app's key; Android asks you to confirm.
- The DLNA server (`serve --dlna`, in every release build, off unless turned on) has no authentication, like every DLNA server: it shows the library's titles and file names, and **Continue watching** (what is in progress, most recent first: viewing history), to every device on the LAN and lets any of them play it, whatever the token says. The same holds for the TV app's **DLNA for smart TVs** switch (off by default; the server is compiled into every TV app build). It is read-only (no add, remove or change), answers only private and link-local addresses, never loopback nor the address it advertises (a reverse proxy or tunnel on the same host connects from one of those on behalf of anyone, so putting one in front of seedpipe does not expose DLNA; a proxy that connects from another of the host's private addresses, such as a Docker bridge gateway, is not caught, so do not forward the HTTP port to the internet through one), and only requests whose `Host` is the IP address and port it advertises (against DNS rebinding), and hands out media links signed with a DLNA-only key that name one file and expire within two days, never the management token. SSDP discovery answers only LAN senders and at most 64 replies a second; its announcements carry the name `seedpipe on <hostname>` (`seedpipe on <device name or model>` in the TV app), the address and HTTP port, a fixed device ID (UUID), and the operating system family and seedpipe version (for example `linux/1.0 UPnP/1.0 seedpipe/0.1.0`; `android/…` in the TV app, `macos/…` on a Mac). A Browse returns at most 200 entries and runs off the request threads, two at a time. Without `--dlna` (or `"dlna": true` in the config file) the daemon serves no `/dlna/` route and neither announces a media server nor listens on UDP port 1900; a build without the `dlna` feature leaves the server out altogether. See [DLNA for smart TVs](docs/guide.md#dlna-for-smart-tvs).
