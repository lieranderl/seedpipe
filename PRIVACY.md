# Privacy policy

Effective date: 2027-01-01

This policy covers seedpipe: the `seedpipe` command line and daemon, its web console, the Seedpipe Android TV app ("the TV app" below), the apps for [Samsung and LG TVs](#samsung-and-lg-tvs), the Lampa plugin it serves and the Seedpipe browser extension.

## Summary

The seedpipe developers collect no data about you. There are no accounts, analytics, telemetry, advertising or crash reports, and nothing is sent to the developers. A few minutes after it starts and then once a day, the daemon (and the engine in the TV app) asks GitHub which seedpipe release is the latest, so it can tell you when a newer one is out; GitHub sees your IP address and the seedpipe version, and you can turn this off (see [Third parties contacted](#third-parties-contacted-and-when)). What seedpipe stores stays on your own device.

seedpipe is a BitTorrent client, so it does talk to other computers: peers, trackers, the DHT, your router and, when a torrent has a poster, image hosts. That traffic goes straight from your device to those third parties, never through the developers. It is listed below so you know who can see what.

## What stays on your device

seedpipe keeps the following locally and never uploads it:

- **The torrent list:** each torrent's metadata, tracker addresses and file list, and the title, original title, category, poster address and description link, as set by you, by a client such as Lampa or, on Android, by the app that handed over the torrent. A torrent played without being kept is never saved: it stays in memory only, while it is used and for up to 12 hours after it was dropped as idle.
- **Viewing history:** where each file stopped, the times players reported, and which files were watched and when. These drive **Continue watching**.
- **Settings**, the management token (the sign-in code), the secret used to sign playback links and, if you add one, your TMDB key.
- **Network state:** DHT nodes learned last time, and up to 50 recent peer addresses per torrent, removed with the torrent.
- **Video data**, in a memory cache with a fixed size limit. Media is not written to disk as files.

Where it is kept:

| | State (`seedpipe.redb`) | Config (`config.json`) | Log (`seedpipe.log`) |
|---|---|---|---|
| Linux | `$XDG_STATE_HOME/seedpipe`, else `~/.local/state/seedpipe` | `$XDG_CONFIG_HOME/seedpipe`, else `~/.config/seedpipe` | the state directory |
| macOS | `~/Library/Application Support/seedpipe` | `~/Library/Application Support/seedpipe` | `~/Library/Logs/seedpipe` |
| Windows | `%LOCALAPPDATA%\seedpipe` | `%APPDATA%\seedpipe` | the state directory |
| Android TV app | the app's private storage | the app's private settings | none; the last warnings in `events.log` (see [Logs](#logs)) |
| Samsung and LG TVs | the app's folder on the TV (see [Samsung and LG TVs](#samsung-and-lg-tvs)) | the same folder | the same folder |

`--state-dir` or `SEEDPIPE_STATE_DIR` moves the state, and `--config` or `SEEDPIPE_CONFIG` the config. The Docker image keeps its state on the `/data` volume. The config file can hold the management token and a TMDB key in plain text, so keep it readable by you only. The TV app also keeps up to 8 MiB of poster images in its cache directory. Its data is excluded from Android backup (`allowBackup="false"`), so none of it goes to a cloud backup.

## The browser extension

The Seedpipe extension for Chrome talks to the seedpipe server you enter and to the sites you use it on, and to nobody else. It sends the developers nothing. The extension asks your server for error messages in the selected language using the `Accept-Language` header.

- **Stored in the browser:** your extension language preference, your server profiles, with their addresses and management tokens, and the result of the last command until the browser closes. They are not synced to your Google account. Removing the extension deletes them.
- **Read from a page:** when you use a command or open the popup, the page's title, poster address, own address and torrent links. With magnet clicks on, which needs your permission for all sites, the extension notices clicks on magnet links and reads nothing else until you click one.
- **Sent to your server:** the link or `.torrent` file you chose, with that title, poster address and page address, and the token.
- **Requested from sites:** the `.torrent` file you chose, and the pages of your torrents when you check for new releases. These requests carry your session on that site, as opening the page would.

The use of this data follows the [Chrome Web Store User Data Policy](https://developer.chrome.com/docs/webstore/program-policies/limited-use), including the Limited Use requirements: it serves only the features above, is never sold, and is not used for advertising.

## What others see when you use BitTorrent

BitTorrent is a public, peer-to-peer protocol. When seedpipe downloads or streams a torrent, it also uploads pieces of it to other peers, unless you turn on [**Disable uploading**](docs/guide.md#uploading) (`--no-upload`), which changes nothing below except that no pieces are shared. As a result:

- **Peers** in the swarm see your IP address and port, which torrent you are fetching and sharing, and your client name and version (`seedpipe` followed by the version number, and a peer ID that starts with `-SE` and the version digits, such as `-SE0100-` for 0.1.0).
- **Trackers** named in the torrent, and a built-in list of public ones unless the torrent is known to be private (a magnet link does not say until its metadata has arrived), receive its info hash, your IP address and port, and how much you have transferred. HTTP trackers also see a User-Agent of `seedpipe/` and the version.
- **The DHT**, a public network of other BitTorrent clients, learns the info hashes you look up and your address.
- **Peer exchange (PEX)** passes your address on to other peers, for public torrents only.

If you do not want your IP address visible to the swarm, use a VPN. Builds with the `proxy` feature can send peer and tracker traffic, and the update check, through a SOCKS5 proxy (`--proxy`) or a chosen interface or address. Peer connections are encrypted where the peer supports it (`--encryption`; builds with the `mse` feature, which the releases and the TV app have), which hides the content of the traffic from your network provider but not your address or the torrents from the peers. The TV app is built without the `proxy` feature.

## Third parties contacted, and when

| Who | When | What they receive | How to turn it off |
|---|---|---|---|
| DHT bootstrap routers `dht.transmissionbt.com` and `dht.libtorrent.org` | At startup, with DHT on (the default) | Your IP address | `--no-dht`, or **DHT peer discovery** in the console's engine settings |
| Trackers listed in a torrent | While the torrent is active | See above | Use torrents without trackers |
| A [built-in list](docs/guide.md#public-trackers) of 24 public trackers | While a torrent that is not private is active, and while a magnet link's metadata is fetched, with DHT on (the default) | The same as a torrent's own trackers | `--no-public-trackers`, or **Public trackers** in the console or the TV app's settings |
| Your router, by UPnP | At startup and while running, by default everywhere | A request to forward the BitTorrent port from the internet | `--no-upnp`, or **UPnP port mapping** in the console |
| Your router, by NAT-PMP and PCP | At startup and about once an hour, by default everywhere | The same request | `--no-natpmp`, or **NAT-PMP and PCP port mapping** in the console |
| Your local network, by Local Service Discovery (LSD) | While a torrent is active, by default | Multicast announcements with the info hash of each active torrent, visible to every device on the same network, including public Wi-Fi | `--no-lsd` (the TV app has no switch) |
| Your local network, by DLNA (SSDP) | Only with `serve --dlna`, or in the TV app with **DLNA for smart TVs** | Multicast announcements of the name `seedpipe on <hostname>` (`seedpipe on <device name or model>` in the TV app), the address and HTTP port, a fixed device ID (UUID), and the operating system family and seedpipe version (for example `linux/1.0 UPnP/1.0 seedpipe/0.1.0`; `android/…` in the TV app, `macos/…` on a Mac); then, to any device on the network that asks, the library's titles and file names, **Continue watching** (the files in progress, most recent first, which is viewing history), and its media | Off unless you turn it on |
| Your local network, by mDNS | Only in builds with the `mdns` feature, with `serve --mdns` | The name `seedpipe on <hostname>`, its address and port | Off unless you turn it on |
| The site of a `.torrent` link | When you or a client such as Lampa add an `http`/`https` link; only public addresses, plus the hosts and subnets you list with `--fetch-allow`, unless the daemon runs with `--fetch-private` (`"fetch_allow"` and `"fetch_private"` in its config file; the TV app has neither) | Your IP address, and a User-Agent of `seedpipe/` and the version | Add magnets or files instead |
| Poster image hosts (often TMDB or Lampa's image servers) | When a torrent has a poster address and the TV app, your browser or the TV's home screen shows it | The viewing device's IP address | Clear the torrent's poster address |
| TMDB (`api.themoviedb.org`) | Only with a TMDB key you added, and only when you select **Find poster and title** in the web console's Add or Edit dialog or the TV app's **Edit**; your browser or the TV app then loads the posters found from TMDB's image host, as in the row above | The seedpipe host's IP address (or its `--proxy`'s), your key, the title from the dialog, the torrent's details or its name, the year and the console's or app's language | Do not add a key, or select **Remove key** in the console's **Posters** settings |
| `imagetmdb.com`, a third-party mirror of TMDB's images that Lampa uses too | When a TMDB poster does not load from TMDB (where it is blocked), in the TV app, the web console or the TV's home screen; TMDB is tried again about once an hour | The viewing device's IP address and which poster it asks for | Clear the torrent's poster address |
| GitHub (`api.github.com`) | The update check, on by default: `seedpipe serve` and the engine in the TV app ask `GET /repos/lieranderl/seedpipe/releases/latest` 3 minutes after start and then once a day (sooner, from an hour, after a failure). Only the latest version number is read; the daemon downloads and installs nothing | Your IP address and a User-Agent of `seedpipe/` and the version; GitHub's own [privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement) applies | `--no-update-check`, `"no_update_check": true` in the config file, **Check for updates** in the console's **Network & cache** settings, `PUT /api/v1/settings` with `"update_check": false`, or **Settings > About > Check automatically** in the TV app |
| GitHub (`api.github.com`, `github.com` and its download host), from the TV app | When you select **Settings > About > Check for updates**; when the update check found a newer release, to look up its APK before offering it; once a day while the app is open and uses another server (**Settings > Server**), as its own engine is stopped then; the download only when you select **Update** | The TV's IP address and a User-Agent of `seedpipe-tv/` and the installed version | Turn **Check automatically** off and do not select **Check for updates** |
| `tracker.opentrackr.org`; for a report also `router.bittorrent.com` and the DHT routers above | Only on Samsung and LG TVs: when the server is started, to see whether it finds host names on this TV, and on LG when you make a report | Your IP address, and the tracker also the seedpipe version. No torrent and no token | No switch |
| Android (the system and the launcher) | In the TV app | See [Android TV app](#android-tv-app) | |

seedpipe does not proxy poster images, so they are fetched directly by whatever shows them, outside any `--proxy` setting. The web console asks the browser not to send a referrer with them. Lampa can add its account's email address to the poster addresses it gives; seedpipe removes it when a torrent is added, and from torrents saved earlier when it starts. On the plugin's own page in Lampa, TMDB posters load the way Lampa loads its own.

## Local network access

The desktop daemon (`seedpipe serve`) listens on `127.0.0.1` only by default: nothing else on the network can reach it until you choose `--listen` on another address with `--lan-control`, the web console, HTTPS or a reverse proxy. There are three exceptions. The Docker image listens on all of the container's addresses with LAN control on, and refuses to start without a management token. The OpenWrt and Entware packages listen on the router's addresses with LAN control on, with a management token that the installation makes. The apps for Samsung and LG TVs listen on your home network from the first start, so that a phone can reach them, with a management token that the app makes on the TV.

With `serve --dlna`, or **DLNA for smart TVs** in the TV app, the library is shared on the local network the way DLNA servers share it: without a password, every device there (TVs, phones, computers, a guest's laptop) can list the torrents' titles and file names and play them, and see **Continue watching**: which files you are in the middle of, most recent first. That is part of your viewing history. It is off unless you turn it on, and it answers only devices on the local network (not loopback nor the machine's own advertised address, so not through a reverse proxy or tunnel on the same machine). Its SSDP announcements carry the name `seedpipe on <hostname>` (`seedpipe on <device name or model>` in the TV app), the address and HTTP port, a fixed device ID (UUID), and the operating system family and seedpipe version (for example `linux/1.0 UPnP/1.0 seedpipe/0.1.0`; `android/…` in the TV app, `macos/…` on a Mac), to every device on the network.

In the TV app, **Web console** is on by default, so the app listens on the local network for phones and browsers. Every request needs the management token or a one-time pairing code, which is valid for five minutes and burned after five wrong guesses. The one exception is an app asking for access, such as Lampa: it gets nothing until you allow it, and its name and address are kept in memory for at most five minutes, to show you who asks. **Control from network**, **Web apps** and HTTPS under **Network access** are off by default; a certificate's private key you import there stays in the app's private storage. Turn **Web console** off (and HTTPS, if you turned it on) under **Settings > Phone and service** to keep the app on the TV itself.

The TV app can use another seedpipe on your network instead of its own engine (**Settings > Server**, off until you enter an address). It sends that server a request for access with the device's model name, and once allowed, everything you do in the app: the torrents you add, what you play and your position in each file. The library and viewing history are then kept on that server, for everyone who uses it, and peers and trackers see that server's IP address. The app keeps the server's address and its token in its private storage until you select **Remove…**. Unless the address starts with `https://`, the token and the video cross your network unencrypted.

The web console sets three cookies, all strictly functional: `seedpipe_ui` keeps you signed in, `seedpipe_lang` remembers your language, and `__Secure-seedpipe_network_saved`, over HTTPS only and for at most 30 seconds, lets the settings page confirm that network settings were saved. There are no tracking cookies.

## Logs

By default seedpipe logs warnings and errors only, to the terminal. A warning about a stream gives its number, how far into which file of the torrent it was, the speeds and how many peers there were, but no names and no peer addresses. A few rare ones do say which torrent they are about: a problem with adding, saving, changing or removing it gives its info hash. A problem with a file or folder of seedpipe's own gives its path, which can contain your user name. With `-v` (or `--log-level info`) the log also records the names of the torrents you stream, and with `-vv` (`debug`) the IP addresses of peers and of devices the HTTP server turns away. A log file (`--log-file`, or `seedpipe.log` while `seedpipe stream` shows its live status) starts one level higher, so it records torrent names by default, and IP addresses already with `-v`; `--log-level warn` keeps both out of it. Of a tracker only its host name is written, at every level, as a private tracker's full address usually contains your personal passkey. Tokens are not written to the log. With a size limit (`--log-max`) the log before the current one is kept beside it as `seedpipe.log.old`. `seedpipe serve` also keeps its last warnings and errors, with the reason it could not start or stopped, in `events.log`, in the state directory or the one `--events-dir` names. The router packages keep these logs in RAM, so a reboot clears them. Logs stay on your device; remove torrent names, IP addresses, tokens and tracker addresses before you share one in a bug report.

The TV app's engine is built without messages below warnings. It writes warnings to the Android system log and keeps the last ones in `events.log` in the app's private storage. **Settings > About > Recent stops** and the web console show them, for this run and the one before. Removing a torrent does not remove them; clearing the app's storage does.

`/metrics` reports counters and timings to whoever you let scrape it, such as your own Prometheus server; it contains no info hashes, peer addresses or titles. seedpipe itself sends it nowhere.

## Android TV app

**Settings > About > Privacy** in the app gives a short version of this policy.

Permissions, and why the app asks for them:

| Permission | Why |
|---|---|
| `INTERNET` | To talk to peers, trackers and the DHT, to serve the video to players and the web console, and to ask GitHub for the latest release. |
| `CHANGE_WIFI_MULTICAST_STATE` | To hear Local Service Discovery announcements from other clients on Wi-Fi, and, with **DLNA for smart TVs** on (off by default), TVs searching for media servers. That switch shows the library and **Continue watching** to every device on the network; see [Local network access](#local-network-access). |
| `ACCESS_LOCAL_NETWORK` | On Android 17 and later (Android shows it as **Nearby devices**), to let the phone console, the API, DLNA and other devices on your network reach the app, to hear Local Service Discovery and reach peers on your network, and to use another seedpipe there (**Settings > Server**). The app asks at launch; refused, playback of the TV's own library and peers on the internet still work. Older Android versions grant this with `INTERNET`. |
| `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_SPECIAL_USE` | To keep the streaming engine running while a player shows the video, and for the phone console, until you choose **Settings > Phone and service > Stop Seedpipe**. |
| `RECEIVE_BOOT_COMPLETED` | To start when the TV boots, unless you turn off **Start with the device** (on by default). |
| `WRITE_EPG_DATA` | To put up to 10 **Continue watching** items in the home screen's Watch Next row. |
| `REQUEST_INSTALL_PACKAGES` | To install an update you chose with **Update**. Android also asks you to allow it once, and to confirm each install. |
| `POST_NOTIFICATIONS` | To show a notification, once per version, when a newer release is out. On Android 13 and later the app asks for it once, only when there is first an update to tell of; you can refuse it and still get the offer in the app. |

The Watch Next row holds the titles, posters and positions of the files you are watching. Android and the launcher (for example Google TV) show it, and handle it under their own privacy policies. **Forget where it stopped** in the app removes an item; uninstalling the app removes all of them.

Voice search uses the system's speech recognizer (usually Google's). seedpipe receives only the recognized text, and the audio is handled under the provider's own policy.

When you choose an external player, the app hands it a link to the video on the TV itself (`127.0.0.1`) or, while another server is in use (**Settings > Server**), on that server, which the player then connects to directly. That player may keep the link and the title in its own history. Just+ also gets the address of the torrent's poster and loads the picture itself, from the same host as the app.

## Samsung and LG TVs

The apps for Samsung and LG TVs start the same daemon on the TV, so everything above about the daemon applies. The differences:

- **On your home network from the first start.** The web console, LAN control and web apps are on, and every request needs the management token or a one-time pairing code. The QR code on the TV's screen holds such a code, never the token. An app asking for access, such as Lampa, gets nothing until you allow it.
- **Off:** DLNA. Up to version 1.7.0, UPnP and NAT-PMP were off as well. Later versions have them on, also after an update, as in the [table above](#third-parties-contacted-and-when).
- **Where the data is.** Samsung: the app's own data folder. LG: the first of these that the TV allows: `/media/developer/seedpipe`, `/media/internal/.seedpipe`, `/media/developer/temp/seedpipe`, `/tmp/seedpipe` (lost when the TV is switched off); the report shows which. The list, history, settings, token and logs are all there.
- **The report** of the LG app is made only when you select **Report**, shown on the TV's screen and kept in the data folder. The app sends it to nobody. It leaves out the token, the torrents' names and other people's addresses.
- **Samsung only:** the app's service answers the app's screen on port 7374, inside the TV.

## Lampa plugin

The plugin talks only to the seedpipe address you enter in Lampa. It requests error messages in Lampa’s language when available. Once you allow it in Seedpipe, it keeps the management token in Lampa's storage. Its request for access is kept there too until it is answered, and is of no use after five minutes. Before playback it writes seedpipe's address into Lampa's **Other torrent server** setting, on the same device, so Lampa counts the video as a torrent. It sends seedpipe the torrents you choose with their title and poster, and your playback position. For a series, it asks Lampa for the episodes' names and pictures, which Lampa loads from the catalog it uses for its own pages, and gives the pictures' addresses to the player, which loads them itself. In Lampa's Android app, opening a film or series from Seedpipe's page also makes Lampa load its full card, from the catalog and services that its own page of it uses. Lampa itself, its indexers and image hosts work under their own policies.

## Deleting your data

- **One torrent:** remove it in the TV app, the web console or with `seedpipe rm`. This also deletes its resume marks and its saved peer addresses.
- **One resume mark:** **Forget where it stopped** in the TV app or console, or `seedpipe resume clear TORRENT FILE`. With `--save-every 0` the saved copy goes when the daemon stops.
- **Everything, desktop:** stop the daemon and delete the state directory, `config.json` and the log files listed above.
- **Everything, TV:** **Settings > Apps > Seedpipe > Clear storage** on the TV, or uninstall the app. The system then also removes its Watch Next items. What you added or played while the app used another server (**Settings > Server**) stays on that server; delete it there, as above.
- **Everything, Samsung TV:** remove the app from the TV. A server that is still running stops by itself within a minute.
- **Everything, LG TV:** remove the torrents in the web console, then remove the app. LG leaves the app's data folder on the TV, with the settings, the token, the last report and the logs in it.

## Children

seedpipe is a general-purpose tool and is not directed at children.

## Changes

Changes to this policy are recorded in [CHANGELOG.md](CHANGELOG.md) and in this file's history, with a new effective date at the top.

## Contact

Ask questions about this policy in a GitHub issue on this repository. Report a privacy or security problem privately as described in [SECURITY.md](SECURITY.md).
