# Samsung TV

**English** · [Русский](samsung-tv.ru.md)

Seedpipe for Samsung TVs runs the server on the TV itself: no box, computer or root is needed to watch. The app only starts the server and shows its addresses. You add films in the web console on a phone and watch them in Lampa on the TV.

Samsung's store does not have the app. You install it through the TV's Developer Mode, which lets the TV take an app from your own computer or phone. This page is for people who have never used it. Plan half an hour for the first time.

**This is the first release for Samsung TVs.** It works on the one TV that we tried, from 2022. [What has been tried](#what-has-been-tried) says which steps nobody has done yet. If you install it, [tell us how it went](#report-a-problem), also when it works.

1. [Before you start](#before-you-start)
2. [Install](#install)
3. [Check that it works](#check-that-it-works)
4. [Keep the TV's address](#keep-the-tvs-address)
5. [Watch in Lampa](#watch-in-lampa)
6. [Every day](#every-day)
7. [Update](#update) and [remove](#remove)
8. [If something goes wrong](#if-something-goes-wrong)

## Before you start

**Which TV do you have?** The year decides, and the model code tells it. You find the code on the TV under **Settings > All Settings > Support > About This TV** (2021: **Settings > Support > About This TV**) and on the sticker on its back. One letter in it is the year:

![Samsung model codes taken apart: in QE55S95BATXXU and UE55BU8000KXXU the letter B is the year, 2022](images/samsung-model.svg)

| Letter | Year | Seedpipe |
|---|---|---|
| T and older | 2020 and older | Does not work: Samsung does not let an app start its own programs there |
| A | 2021 | Should work, not tried |
| **B** | 2022 | **Works** on a QE65S95B |
| C, D, F, H | 2023, 2024, 2025, 2026 | Should work, not tried. You need a Samsung account to install |

From 2025 on, Crystal UHD models have the letter at the end, as in U8000**F**. Go by the letter, not by the Tizen version on the screen or by the year you bought the TV: Samsung updates Tizen on TVs from 2023 on.

**You also need:**

- a computer with Windows, macOS or Linux, or an Android phone. For a TV from 2021 or 2022 a computer is easier: it needs no Samsung account, and an Android phone always does. Use the same computer or phone for every update later;
- the TV and that computer or phone on the same home network. Guest Wi-Fi often keeps devices apart. Switch a VPN off.

> [!WARNING]
> Where this page says **restart**, it means the power button or the wall plug. Never choose **Reset** in the TV's menus (**Factory Data Reset**, **Reset Smart Hub**). A factory reset deletes all your apps and accounts and can make you pair the remote again.

## Install

### 1. Install Apps2Samsung on the computer or phone

[Apps2Samsung](https://github.com/Apps2Samsung/Apps2Samsung) is a free tool by other developers. It signs an app for your TV and sends it there. Open its [latest release](https://github.com/Apps2Samsung/Apps2Samsung/releases/latest) and take one file under **Assets**:

| Yours | File ends with | The first start |
|---|---|---|
| Windows 10 or 11 | `win-x64.msi` | If Windows says "Windows protected your PC", choose **More info > Run anyway**. If Smart App Control blocks it and shows no such button, use another computer or a phone: that protection often cannot be turned on again |
| Mac with an Apple chip | `macos-arm64.dmg` | Drag the app to **Applications** and open it. If macOS refuses, open **System Settings > Privacy & Security**, scroll down and choose **Open Anyway**. Then allow it to find devices on the local network. It needs macOS 15 or newer |
| Mac with an Intel chip | `macos-x64.dmg` | The same |
| Linux | `linux-x64.deb`, `.rpm` or `.AppImage` | Make the AppImage executable |
| Android phone | `android.apk` | Allow the browser to install apps when Android asks |

### 2. Find the address for the TV

The TV accepts apps from one device only, and you tell it which one by its network address. **It is the address of the computer or phone with Apps2Samsung, not the TV's.** It looks like `192.168.1.20`.

1. Switch the TV on and start Apps2Samsung. After a while it shows your TV and says that it is not ready. That is right: Developer Mode is still off.
2. Choose **Fix Developer Mode**. The guide that opens shows the address under **Enter this IP address**. Leave it open.

If your TV does not appear, or to check the address yourself:

- **Windows:** **Settings > Network & internet**, then your Wi-Fi's properties or **Ethernet**: the line **IPv4 address**.
- **Mac:** **System Settings > Network**, your connection, **Details > TCP/IP**.
- **Linux:** `hostname -I` in a terminal.
- **Android:** the details of your Wi-Fi network in the phone's settings.

### 3. Open the Developer mode window on the TV

1. Press **Home** on the remote, go to **Apps** and press **OK**, so that you are inside Apps and not only on its name. On some TVs from 2022 and 2023, Apps is under **Media**.
2. Type `12345`. If your remote has no number keys, press its **123** button first: a number pad appears on the TV's screen. Choose each digit there with the ring and press **OK**. The button can also show four coloured dots.
3. A window named **Developer mode** opens. If nothing happens, go down to the very end of the Apps screen, open **App Settings** and type `12345` there. TVs from 2022 on, and older ones after an update, often want it there.

![A Samsung remote without number keys: the 123 button opens a number pad on the TV's screen](images/samsung-remote.svg)

The picture is a drawing: the buttons are elsewhere on some remotes. If the number pad does not come, use the remote in Samsung's **SmartThings** app on a phone, or plug a USB keyboard into the TV.

### 4. Enter the address

1. Switch **Developer mode** to **On**.
2. In **Host PC IP** enter the address from step 2.
3. Choose **OK**.

If the TV's language is Arabic or Hebrew, the TV stores the address back to front: enter `20.1.168.192` for `192.168.1.20`.

### 5. Restart the TV

1. Hold the power button on the remote. The screen goes dark: **keep holding** until the Samsung logo appears. It takes about 5 seconds. A short press is only standby and does not count.
2. In Apps2Samsung choose **I restarted it** or **Check again**. It should say **Developer Mode is ready**.

If it still asks for a restart, pull the TV's plug out of the wall, wait a full minute and plug it in again. This deletes nothing.

### 6. Install Seedpipe

1. On the same computer or phone, open Seedpipe's [latest release](https://github.com/lieranderl/seedpipe/releases/latest) and download `seedpipe-X.Y.Z-samsung-tizen.tpk`. Releases have it from 1.7.0 on. The files named `seedpipe-tv` are for Android TV.
2. Hand it to Apps2Samsung:
   - on a computer, choose **Install a file…** at the top right and pick the `.tpk`. The installation starts at once;
   - on an Android phone, go down to **Your own package**, tap **WGT / TPK** and pick the file.
3. If it asks you to **Sign in with Samsung**, do. A TV from 2023 or newer takes only apps that are signed for it with a Samsung account, and Apps2Samsung makes that signature. The account needs an e-mail address, and on a phone **Sign in with Google** does not work.
4. Wait for the message that the app was installed.

### 7. Open Seedpipe

On the TV open **Apps** and choose **Seedpipe** among the installed apps. The first start can take up to a minute. Then the screen says **Running** and shows two addresses, a QR code and a one-time code.

The installation is done. Leave Developer Mode on: you need it again for updates.

## Check that it works

1. Point the camera of a phone on the same Wi-Fi at the QR code and open the link. The web console opens and is already signed in. The browser may call the page not secure, because it is plain HTTP inside your home.
2. Choose **Add torrent**, paste a magnet link and choose **Add torrent** again. [WebTorrent's free torrents](https://webtorrent.io/free-torrents) has films that anyone may share.
3. Within a minute the film's name and size appear. This shows that the TV reaches other people's computers, so it can download.

**Idle** with 0 seeders is normal for a film that nobody is watching.

## Keep the TV's address

Lampa and your phone find Seedpipe by the TV's address in your network, for example `192.168.1.50`. The router can give the TV another one some day, and then both lose it. To prevent that, reserve the address in the router:

1. Read the TV's address on Seedpipe's screen: the numbers between `http://` and `:7373`.
2. Open the router's settings page and look for **Address reservation**, **DHCP reservation** or **Static lease**.
3. Choose the TV in the list, or enter its MAC address from **About This TV**. Wi-Fi and cable have different ones: take the one in use.

If the address has changed already, see [Lampa's errors](#in-lampa).

## Watch in Lampa

Lampa is a free app by other developers that shows your films as posters and plays them. It opens inside Media Station X, an app from Samsung's store. Lampa needs no account.

**Prepare:** on the phone, open the web console at **Library** and leave it open. On the TV, open Seedpipe and take a photo of **Plugin address for Lampa on this TV**. It looks like `http://192.168.1.50:7373/seedpipe.js`. You need exactly this address: `127.0.0.1` does not work on a Samsung TV, because there an app can reach only itself under it.

**Open Lampa:**

1. On the TV open **Apps**, search for **Media Station X** and install it.
2. In it open **Settings > Start Parameter > Setup** and type only `lampa.mx`, without `http://`. Leave the security lock (HTTPS) off and confirm.
3. If Lampa does not open, close Media Station X and open it again. If a **Link Validation** window appears, choose **Continue**.
4. Lampa's first screen is in Russian: choose your language there.

**Add Seedpipe:**

1. In Lampa open **Settings > Extensions > Add Plugin**. The first time, Lampa warns about plugins by others: choose **Install Plugin**.
2. Type the address from your photo, this time with `http://`. One key types `http://` at once.
3. Finish with the **Ready** key. The remote's **Back** button throws away what you typed.
4. Lampa says **Plugin connected successfully**. Its entry may be called **Untitled** at first.
5. Open **Settings > Seedpipe > Connect**. If there is no **Seedpipe** section, close Lampa and open it again. Lampa shows a two-digit number.
6. The web console on the phone asks whether to allow Lampa. If it shows the same number, choose **Allow**. You can ignore the words about `seedpipe access`: they are for computers.

**Watch:** open **Torrents** in Lampa's left menu, choose the film, then its file.

If the picture stays black or there is no sound, open **Settings > Player > Player type** in Lampa and choose the other player. Both work on the TV that we tried. If a film still has no sound, its sound format may be one that your TV does not play, often DTS: take a release with AAC or AC3 sound. [Lampa plugin](lampa.md) has the rest.

## Every day

- **After the TV was switched off, open Seedpipe first** and wait for **Running**, then open Lampa. Seedpipe does not start by itself.
- You can leave Seedpipe while you watch: the server goes on.
- **Another phone:** choose **New code** on the TV and scan the QR code. A code works once and for up to 5 minutes.
- **A computer:** open the **Web console** address from the TV and type the one-time code into the second field, **Or a pairing code**.
- **Large films:** a TV has little memory. Start with films of up to 10–15 GB.
- **Uploading:** Seedpipe uploads while you watch, as BitTorrent does. To turn that off, switch on **Settings > Network & cache > Disable uploading** in the web console and choose **Save for next start**. It works at once.

## Update

Seedpipe does not update itself on a Samsung TV.

1. Download the new `.tpk` and install it as in [step 6](#6-install-seedpipe), over the old version. **Do not delete the old app**: your films, settings and Lampa's access stay only if you install over it.
2. Open Seedpipe once, so that the new version starts.

Use the computer or phone that you used the first time. The TV refuses an update from another one, because the signature is different ("Author certificate not match"). If you installed with a Samsung account, you can move the signature: in Apps2Samsung, **Settings > Backup and diagnostics > Export certificate…**, then **Import certificate…** on the other device.

If the address of that computer or phone has changed since, do steps 3 to 5 again.

## Remove

1. Open Seedpipe and choose **Stop**.
2. On the TV open **Apps > App Settings**, choose **Seedpipe** and then **Delete**. On a 2026 TV, hold **OK** on the app instead.

This deletes the library and the settings too. **Remove** on the Home screen only takes the tile away.

## If something goes wrong

### While installing

| What you see | What to do |
|---|---|
| Nothing happens after `12345` | Go to the end of the Apps screen, open **App Settings** and type it there. Without number keys, open the number pad with the **123** button first |
| The TV is not in Apps2Samsung | Switch the TV on, not only standby. Use the same network, not guest Wi-Fi, and switch the VPN off. On a Mac, allow the local network for it under **Privacy & Security > Local Network**. Then choose **⋯ > Rescan for TVs**, or **⋯ > Add TV by IP…** with the TV's address |
| **No devices found** after **Install a file…** | The TV is not ready yet: do what its card in Apps2Samsung asks |
| "Developer Mode is on, but for …, not for this device" | The TV has another address in **Host PC IP**. Do steps 3 to 5 again with the address that Apps2Samsung shows |
| It asks for a restart again and again | Pull the plug for a full minute |
| "Access Denied" on Samsung's sign-in page | Choose **Copy sign-in link** and open it in another browser |
| "Author certificate not match", or a different signing certificate | The Seedpipe on the TV came from another computer or phone. Install from that one, or [remove](#remove) the app first: that deletes its library |
| Insufficient space | Delete apps that you do not need |

### On Seedpipe's screen

| What you see | What to do |
|---|---|
| **The server went away by itself** | The TV may have needed the memory. Choose **Start**. If it comes back often, try a smaller film and [report it](#report-a-problem) |
| **Another program uses port 7373** | An older Seedpipe is still running. Pull the plug for 10 seconds and open the app again |
| **The server does not answer** | **Stop**, then **Start**. If that does not help, pull the plug for 10 seconds |
| **The server did not start** | Read the last lines. "No space left" means that the TV is full: delete apps. Otherwise restart the TV and try again, then [report it](#report-a-problem) with a photo |
| **no network** instead of an address | Connect the TV to your network. The address and the QR code then appear by themselves |

### On the phone

| What you see | What to do |
|---|---|
| The page does not open | The phone must be on the same Wi-Fi as the TV, with VPN off. Open `http://192.168.1.50:7373/healthz` with your TV's address: `ok` means that the phone reaches Seedpipe |
| The pairing code was rejected | It is used or too old. Choose **New code** on the TV and scan again |
| The management token was rejected | You typed the code into the first field. It belongs in the second, **Or a pairing code** |
| "Could not get its details from peers" | Nobody shares this torrent now. Try another one. If every torrent does this, [report it](#report-a-problem) |

### In Lampa

| What you see | What to do |
|---|---|
| The plugin shows **404**, or Lampa "failed to test" it | Seedpipe is not running, or the address has a typing mistake. Open Seedpipe, compare every character, then choose the plugin and **Change link** |
| "Seedpipe is not running" or "cannot be reached" | Open Seedpipe on the TV and try again. If it says **Running**, compare the TV's address with the plugin's: it may have changed |
| The TV has a new address | **Settings > Extensions**, choose the Seedpipe plugin, then **Change link**. Enter the new address, close Lampa and open it again. Do not add the plugin a second time. Then [reserve the address](#keep-the-tvs-address) |
| Access was not allowed | Wait half a minute, choose **Connect** again and allow it on the phone within 5 minutes |
| The key says `https://`, not `http://` | Lampa was opened over HTTPS and cannot reach Seedpipe. Set `lampa.mx` in Media Station X again, with the security lock off |
| The film stops and loads | Too few people share it, or it is too large for your connection. Try another release |

## Report a problem

Open an [issue](https://github.com/lieranderl/seedpipe/issues/new/choose) in English or Russian. You need a free GitHub account. Choose **Bug report**, and **Samsung TV app** as the platform. Tell us:

- the TV's model code and its Tizen version: Apps2Samsung shows both under **⋯ > TV information**;
- Seedpipe's version, from the title on its screen;
- what you did and what happened;
- if there is an error, a photo of Seedpipe's screen;
- if the web console opens, the lines from **Settings > About > Recent warnings**, at the very bottom of the page. If there were no warnings, it is not there.

**Before you post:** cover the QR code and the codes in a photo, and take the names of your films out of the lines.

## What has been tried

On a QE65S95B from 2022 with Tizen 6.5: installing, updating over the old version, the QR code, adding films, and playing and seeking in Lampa with both players.

Nobody has done these yet. We wrote those steps from the tools' own instructions and program code:

- any other TV, and so installing with a Samsung account on a TV from 2023 or newer;
- installing this package with Apps2Samsung. On our TV we used a script of our own;
- watching a long film to its end, and a night in standby.
