# Browser extension

**English** · [Русский](browser-extension.ru.md)

The Seedpipe extension for Chrome sends magnet links and `.torrent` files from any page to your seedpipe server and plays them. It needs Chrome 140 or newer; other Chromium browsers have not been tested.

## Install

1. Download `seedpipe-browser-X.Y.Z.zip` from the [latest release](https://github.com/lieranderl/seedpipe/releases/latest) and unpack it into a folder you will keep. Releases up to 1.3.0 do not have it; take the folder `integrations/browser/extension` of the repository instead.
2. Open `chrome://extensions` and turn on **Developer mode**.
3. Choose **Load unpacked** and pick the folder with `manifest.json` in it.

**To update,** replace the files in that same folder with a newer ZIP's, then press **Reload** on the extension's card in `chrome://extensions`. Chrome does not update it by itself. Your settings belong to the folder: from another folder the extension starts with none.

## Set up

The server needs a token: without one, seedpipe takes no changes from a browser.

```bash
SEEDPIPE_TOKEN=XXXX-XXXX seedpipe serve --web-ui
```

- **Another computer or a NAS:** also pass `--lan-control --listen 0.0.0.0:7373`.
- **The Android TV app:** turn on **Settings > Phone and service > Control from network**. The **Phone** screen shows the address and the token.

`--cors-origin` and **Web apps** are not needed. Enter the address and the token in the extension's settings, press **Save and check** and allow access to the server. Over plain HTTP the token travels unencrypted, so use it only on a network you trust.

## Use

Right-click a magnet link, a link to a `.torrent` file, or a selected magnet link or info hash:

| Command | What happens |
|---|---|
| **Add to Seedpipe** | The torrent goes to the library. |
| **Add and play** | It is added and opens where you stopped, else at the first unwatched episode or the main video. In the system player, VLC continues from the saved time; other players may start that file from the beginning. |
| **Play without keeping** | It plays, and seedpipe removes it 5 minutes after nothing streams it. Servers up to 1.3 keep it. |

- **Magnet clicks.** In the settings, choose what a click on a magnet link does. Chrome then asks for access to all sites. Hold Ctrl or Cmd to skip it for one click. With it off in every profile, the extension gives that access back.
- **The browser or your player.** Playing opens the web console (`--web-ui`; sign in there once), or downloads a playlist for your media player. For the player, choose **Always open files of this type** for the first `seedpipe.m3u` in Chrome's downloads.
- **Files that need a sign-in.** `.torrent` files are downloaded with your session on that site. If the file is on another address, the popup offers to allow that site and try again.
- **Titles and posters** come from the page when it is about one torrent. On a list of torrents, seedpipe uses the torrent's own name.
- **The popup** shows whether the server answers, adds a pasted link, and lists the page's magnet and `.torrent` links so you can add several at once.
- **Profiles** hold separate servers, tokens, categories and choices. With more than one, each command has a submenu, and the icon shows the active profile's colour.

## New releases

**Check for new releases** in the popup opens the page each torrent was added from and compares its magnet link. This works when the page has exactly one magnet link. **Update** adds the new release, carries over watched marks and positions by file name, and only then removes the old torrent. If some progress has no file to go to, it asks before removing anything. The new torrent takes the page's title.

## When something fails

| Message | What to do |
|---|---|
| Nothing answers | Check the address and that seedpipe is running. |
| The server refused the token | Copy the token again. |
| This server runs without a token | Start it with `SEEDPIPE_TOKEN`. |
| This server has no web console | Start it with `--web-ui`, or choose the system player. |

What the extension stores and sends is in the [privacy policy](../PRIVACY.md#the-browser-extension).
