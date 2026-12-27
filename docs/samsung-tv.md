# Samsung TV

**English** · [Русский](samsung-tv.ru.md)

Seedpipe for Samsung TVs runs the server on the TV itself: no box, computer or root is needed to watch. The app only starts the server and shows its addresses. You manage the library in the web console on a phone and watch in Lampa on the TV.

**This is the first release for Samsung TVs.** It has been tried on one TV, a 2022 QE65S95B with Tizen 6.5, where it installs, plays films and seeks. If you try it on another one, [tell us how it went](#report-a-problem), also when it works.

| TV | |
|---|---|
| 2021 and 2022 (Tizen 6.0 and 6.5) | Should work |
| 2023 and newer (Tizen 7 and later) | Not tried yet. The installer needs a Samsung account to sign the app for your TV |
| 2020 and older | Not supported: Samsung blocks an app's own programs there |

Samsung's store does not have it. You install it through the TV's Developer Mode, with a computer or an Android phone on the same network. That takes about 20 minutes.

## Install

1. On the computer or phone, install [Apps2Samsung](https://github.com/Apps2Samsung/Apps2Samsung#get-it). It is a free tool by other developers that signs an app for your TV and installs it.
2. On the TV open **Apps** and type `12345` with the remote's number keys. On 2026 TVs, scroll down to **App Settings** first and type it there. Turn **Developer Mode** on and enter the address of the computer or phone as **Host PC IP**. Apps2Samsung shows that address.
3. Restart the TV: hold the remote's power button until the Samsung logo appears. Standby is not enough.
4. Download `seedpipe-X.Y.Z-samsung-tizen.tpk` from the [latest release](https://github.com/lieranderl/seedpipe/releases/latest).
5. In Apps2Samsung pick the TV, choose **Install a file…** and the `.tpk`. If it asks you to sign in to Samsung, do: it makes a certificate for your TV.
6. Open **Seedpipe** on the TV. After a few seconds it says **Running** and shows the addresses, a one-time code and a QR code.

Instead of downloading each file, you can add `lieranderl/seedpipe` in Apps2Samsung under **Settings > Installing > Your sources**. Seedpipe then appears in its catalog, with updates.

## Watch

1. Point a phone's camera at the QR code on the TV's screen. The web console opens, already signed in; add a torrent there. The code is for one phone or computer and lasts up to 5 minutes, and **New code** makes another: select it if the phone says that the code was rejected. On a computer, open the **Web console** address and type the code under **Or a pairing code**. Start with a film of up to 10–15 GB: a TV has little memory.
2. Install **Media Station X** from the TV's app store. In it, open **Settings > Start Parameter > Setup** and enter `lampa.mx`. Lampa opens.
3. In Lampa open **Settings > Extensions > Add plugin**, enter the **Lampa** address from Seedpipe's screen (it ends in `/seedpipe.js`), and restart Lampa. `127.0.0.1` does not work on a Samsung TV.
4. In Lampa open **Settings > Seedpipe > Connect**, then open Seedpipe on the TV or the web console, compare the number and allow it.

The torrents are now in Lampa. [Lampa plugin](lampa.md) has the rest.

## Good to know

- After the TV was switched off, open Seedpipe once. It does not start by itself.
- Install every update from the same computer or phone, over the old version: the library and the token stay. A different certificate gives "Author certificate not match". Then the old app must be removed first, and its library and token go with it. Apps2Samsung can export its certificate to another device.
- Certificates that Samsung issues last a year. Whether an installed app still opens after that is not known yet.
- Seedpipe uploads while you watch, as BitTorrent does. To turn that off, use **Settings > Network & cache > Disable uploading** in the web console.

## Report a problem

Open an [issue](https://github.com/lieranderl/seedpipe/issues) with:

- the TV's model and its Tizen version, which Apps2Samsung shows;
- what you did and what happened;
- a photo of Seedpipe's screen, when it shows an error;
- if the web console opens, what **Settings > About > Recent warnings** shows. It can name your torrents: remove the names before you post it.
