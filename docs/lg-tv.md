# LG TV

**English** · [Русский](lg-tv.ru.md)

Seedpipe for LG TVs runs the server on the TV itself: no box, computer or root is needed to watch. The app only starts the server and shows its addresses. You manage the library in the web console on a phone and watch in Lampa on the TV.

**This is the first release for LG TVs, and it has not played a torrent on a real TV yet.** An earlier build started on an LG G5 with webOS 26 but found no trackers and no peers. This one should fix that, and works in our tests on a computer. If you try it, [tell us how it went](#report-a-problem), also when it works.

It is meant for webOS 4.0 and newer, about 2018 and later, but has started only on that one version, which the TV's settings may call 11.x. LG's store does not have it. You install it through LG's Developer Mode, with a computer on the same network. That takes 20 to 30 minutes.

## Install

1. Create a free developer account on [webostv.developer.lge.com](https://webostv.developer.lge.com), with an e-mail address and a password: signing in through Google or a social network does not work on the TV. One account works on one TV at a time.
2. On the TV install **Developer Mode** from LG's app store, sign in to it and turn **Dev Mode Status** on. The TV restarts.
3. Open **Developer Mode** again and turn **Key Server** on. Leave that screen open: it shows the TV's address and a **Passphrase**.
4. On the computer install [webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop/releases/latest). webOS 26 needs version 1.99.20 or newer. Choose **Add Device > Developer Mode** and enter the TV's address, port `9922` and the passphrase.
5. Download `seedpipe-X.Y.Z-lg-webos.ipk` from the [latest release](https://github.com/lieranderl/seedpipe/releases/latest). The files with `openwrt` in their name are for routers.
6. In Dev Manager open **Apps > Install** and choose the `.ipk`.
7. Open **Seedpipe** on the TV. After a few seconds it says **Running** and shows the addresses, a one-time code and a QR code.

## Watch

1. Point a phone's camera at the QR code on the TV's screen. The web console opens, already signed in; add a torrent there. The code is for one phone or computer and lasts up to 5 minutes, and **New code** makes another: select it if the phone says that the code was rejected. On a computer, open the **Web console** address and type the code under **Or a pairing code**. Start with a film of up to 10–15 GB with AC3 or AAC sound: a TV has little memory, and many LG TVs do not play DTS.
2. Install **Media Station X** from LG's app store. In it, open **Settings > Start Parameter > Setup** and enter `lampa.mx`. Lampa opens.
3. In Lampa open **Settings > Extensions > Add plugin**, enter `http://127.0.0.1:7373/seedpipe.js` and restart Lampa. If no **Seedpipe** section appears in its settings, use the web console's address with `/seedpipe.js` instead of `/ui`.
4. In Lampa open **Settings > Seedpipe > Connect**, compare the number with the one in the web console and allow it there.

The torrents are now in Lampa. [Lampa plugin](lampa.md) has the rest.

## Good to know

- **Developer Mode lasts about 41 days (1000 hours).** Once a month open **Developer Mode** and press **EXTEND**. It also ends after about ten starts in a row without a network, or when you sign in with the same account on another TV. When it ends, the TV removes Seedpipe and every other app installed this way, and the library may go too.
- After the TV was switched off, open Seedpipe once. It does not start by itself.
- Install updates over the old version: the library and the token stay.
- The TV may stop the server when it needs memory. The app says so when you open it, and starts the server again.
- Seedpipe uploads while you watch, as BitTorrent does. To turn that off, use **Settings > Network & cache > Disable uploading** in the web console.

## Report a problem

1. In Seedpipe press **Report**, right after watching or after the error, and wait up to a minute.
2. Take a photo of every screen of it. The report leaves out the token, the torrents' names and other people's addresses, but look through it before you post it.
3. Open an [issue](https://github.com/lieranderl/seedpipe/issues) with the photos, the TV's model, its webOS version and what happened.
