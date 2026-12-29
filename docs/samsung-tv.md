# Samsung TV

**English** · [Русский](samsung-tv.ru.md)

Seedpipe for Samsung TVs runs the server on the TV itself: no box, computer or root is needed to watch. The app only starts the server and shows its addresses. You add films in the web console on a phone and watch them in Lampa on the TV.

Samsung's store does not have the app. You install it through the TV's Developer Mode, which lets the TV take an app from your own computer or phone. This page is for people who have never used it. Plan half an hour for the first time.

**The app for Samsung TVs is new: it first came out with version 1.7.0.** It works on the one TV that we tried, from 2022, installed with Apps2Samsung from a Mac. [What has been tried](#what-has-been-tried) says which steps nobody has done yet. If you install it, [tell us how it went](#report-a-problem), also when it works.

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

From 2025 on, Crystal UHD and Full HD models have the letter at the end, as in U8000**F** and F6000**F**. If the only letter is right after the size, only AU, BU, CU and DU mean 2021 to 2024, as in UE55**B**U8000. Others, such as UE46**F**6800, are from 2009 to 2014 and too old. Go by the letter, not by the Tizen version on the screen or by the year you bought the TV: Samsung updates Tizen on TVs from 2023 on.

**You also need:**

- to install: a computer with Windows, macOS or Linux, or an Android phone. For a TV from 2021 or 2022 a computer is easier: it can install without a Samsung account, and an Android phone never can. Use the same computer or phone for every update later;
- the TV and that computer or phone on the same home network. Guest Wi-Fi often keeps devices apart. Switch a VPN off;
- to add films later: any phone, an iPhone too, or a computer;
- to watch: a Samsung account on the TV, because Samsung's store wants one to install Lampa.

> [!WARNING]
> Where this page says **restart**, it means holding the power button or pulling the plug. Never choose **Reset** in the TV's menus (**Factory Data Reset**, **Reset Smart Hub**). A factory reset deletes all your apps and accounts and can make you pair the remote again.

## Install

### 1. Install Apps2Samsung on the computer or phone

[Apps2Samsung](https://github.com/Apps2Samsung/Apps2Samsung) is a free tool by other developers. It signs an app for your TV and sends it there. We installed Seedpipe with it from a Mac. Windows, Linux and Android should work too. Open its [latest release](https://github.com/Apps2Samsung/Apps2Samsung/releases/latest) and take one file under **Assets**:

| Yours | File ends with | The first start |
|---|---|---|
| Mac with an Apple chip | `macos-arm64.dmg` | Drag the app to **Applications** and open it. macOS blocks it the first time: see below. It needs macOS 15 or newer |
| Mac with an Intel chip | `macos-x64.dmg` | The same |
| Windows 10 or 11 | `win-x64.msi` | If Windows says "Windows protected your PC", choose **More info > Run anyway**. The installer can close without a message: open **Apps2Samsung** from the Start menu. If Smart App Control blocks it and shows no such button, use another computer or an Android phone. Do not turn that protection off: often it cannot be turned on again |
| Linux | `linux-x64.deb`, `.rpm` or `.AppImage` | Make the AppImage executable |
| Android phone | `android.apk` | Open the downloaded file. When Android asks, allow the browser to install apps |

**On a Mac,** macOS blocks the first start, because Apple has not checked this app. To allow it:

1. In the warning choose **Done**, not **Move to Trash**.
2. Within an hour open **System Settings > Privacy & Security**, scroll down to **Security** and choose **Open Anyway**. Confirm with your password.
3. When macOS asks, allow the app to find devices on the local network.

In place of points 1 and 2 you can run this command in Terminal and then open the app. We have not tried it ourselves:

```bash
xattr -dr com.apple.quarantine /Applications/Apps2Samsung.app
```

Both ways skip a safety check of macOS. Use them only for a file from the release page above.

### 2. Find the address of your computer or phone

The TV accepts apps from one device only. In step 4 you enter that device's network address on the TV. **It is the address of the computer or phone with Apps2Samsung, not the TV's.** It looks like `192.168.1.20`.

1. Switch the TV on and start Apps2Samsung. After a while it shows your TV and says that it is not ready. That is right: Developer Mode is still off.
2. Choose **Fix Developer Mode**. The guide that opens shows the address under **Enter this IP address**. The address at its top, beside the TV's name, is the TV's own: do not take that one. Leave the guide open.

If your TV does not appear, first look under [While installing](#while-installing). To check the address yourself:

- **Windows:** **Settings > Network & internet**, then your Wi-Fi's properties or **Ethernet**: the line **IPv4 address**.
- **Mac:** **System Settings > Network**, your connection, **Details > TCP/IP**.
- **Linux:** `hostname -I` in a terminal.
- **Android:** the details of your Wi-Fi network in the phone's settings.

### 3. Open the Developer mode window on the TV

1. Press **Home** on the remote, the button with a house, and find **Apps**. On a TV from 2021 it is in the bar at the bottom. On a TV from 2022 or 2023 it can be under **Media**. On newer TVs, and on some older ones after an update, it is a tab of its own. Press **OK** on it, so that you are inside Apps and not only on its name.
2. Type `12345`. If your remote has no number keys, press its **123** button first. On some remotes it has four coloured dots instead of 123. A number pad appears on the TV's screen: choose each digit with the ring and press **OK**. If you see settings or colours instead, press the button again.
3. After the last digit a window named **Developer mode** opens by itself. If nothing happens, go down to the very end of the Apps screen, open **App Settings** and type `12345` there in the same way. TVs from 2022 on often want it there. On a TV from 2021, App Settings is the gear at the top.

![A Samsung remote without number keys: the 123 button opens a number pad on the TV's screen](images/samsung-remote.svg)

The picture is a drawing: the buttons are elsewhere on some remotes. If the number pad does not come, use the remote in Samsung's **SmartThings** app on a phone, or plug a USB keyboard into the TV.

### 4. Enter that address on the TV

1. Switch **Developer mode** to **On**.
2. **Host PC** is your computer or phone with Apps2Samsung. In **Host PC IP** enter its address from step 2, with the number keys or the number pad as before. There are four boxes: go to the next one with **Right** on the remote or `>` on the number pad. Type `1`, not `001`.
3. Compare all four numbers, then choose **OK**. If the TV offers to restart, accept and go on with point 2 of step 5.

If the TV's language is Arabic or Hebrew, the TV stores the address back to front: enter `20.1.168.192` for `192.168.1.20`.

### 5. Restart the TV

1. Hold the power button on the remote. The screen goes dark: **keep holding** until the Samsung logo appears. It takes about 5 seconds. A short press is only standby (Art Mode on The Frame) and does not count.
2. In Apps2Samsung choose **I restarted it** or **Check again**. When it says **Developer Mode is ready**, close the guide.

If it still asks for a restart, pull the TV's plug out of the wall, wait one to two minutes and plug it in again. Neither way deletes anything. If that does not help, update the TV under **Settings > All Settings > Support > Software Update** (2021: without **All Settings**), check that Developer mode is still **On**, and pull the plug once more. Do not look for a restart in the TV's menus: **Reset** there deletes your apps.

### 6. Install Seedpipe

There are two ways. **On an Android phone take the second:** Apps2Samsung 3.3.1 gives a file from its list a wrong name there, and the TV may refuse it.

**From Apps2Samsung's list of apps, on a computer:**

1. Leave Apps2Samsung open, with your TV ready as in step 5. It must be version 3.3.1 or newer.
2. Open **[Seedpipe in Apps2Samsung](https://apps2samsung.com/install/?app=Seedpipe)** on the same computer and let the browser open the program. If nothing opens, go to **Install** in Apps2Samsung and type `Seedpipe` into **Search apps**.
3. Choose **Install on** with your TV's name. The program downloads our latest release itself. If the button is grey and says **Choose the TV first**, close Seedpipe's page, wait until the TV appears and open the link again. Leave **Install under a new package id** off: it does nothing for Seedpipe.

**With the file, on a computer or a phone:**

1. On the same computer or phone, open Seedpipe's [latest release](https://github.com/lieranderl/seedpipe/releases/latest) and scroll down to **Assets**. Show all files if the list is shortened. Download the one that ends with `samsung-tizen.tpk`. Releases have it from 1.7.0 on. The files named `seedpipe-tv` are for Android TV.
2. In Apps2Samsung choose **Install a file…** at the top right and pick the `.tpk`. The installation starts at once. On an Android phone, go down to **Your own package** instead, tap **WGT / TPK** and pick the file.

**Then, both ways:**

1. If Apps2Samsung asks you to **Sign in with Samsung**, do. A TV from 2023 or newer takes only apps that are signed for it with a Samsung account, and Apps2Samsung makes that signature. The account needs an e-mail address. On a phone **Sign in with Google** does not work: if you use it, first add a password to the account at [account.samsung.com](https://account.samsung.com) under **Security and privacy**, then sign in with the e-mail address and that password. On a computer you sign in in the browser and then go back to Apps2Samsung. Finish the sign-in within 5 minutes.
2. Wait for a window that says **has been successfully installed!** The QR code in it leads to a donation page for Apps2Samsung. Seedpipe's own QR code is on the TV.

![Apps2Samsung on a Mac: 1, the button Install a file at the top right; 2, the TV with the progress of the installation; 3, the message that Seedpipe has been successfully installed](images/samsung-install.png)

If Seedpipe was on the TV before and came from another computer, phone or tool, [remove](#remove) it first. This deletes its library.

### 7. Open Seedpipe

On the TV open **Apps** and choose **Seedpipe** among the installed apps. The first start can take up to a minute. Then the screen says **Running** and shows two addresses, a QR code and a one-time code.

The installation is done. Leave Developer Mode on: you need it again for updates. An update of the TV can switch it off, and a big one can delete Seedpipe with its library.

## Check that it works

1. Connect a phone to the same Wi-Fi, point its camera at the QR code and open the link. The web console opens and is already signed in. The browser may call the page not secure. That is normal: it is plain HTTP inside your home. On a computer it works too: see [Every day](#every-day).
2. Get a magnet link, a link that begins with `magnet:` and names a film. [WebTorrent's free torrents](https://webtorrent.io/free-torrents) has some that anyone may share: hold your finger on one and copy it.
3. In the web console choose **Add torrent**, paste the link and choose **Add torrent** again.
4. Within a minute the film's name and size appear. This shows that the TV reaches other people's computers, so it can download.

**Idle** with 0 seeders is normal for a film that nobody is watching.

## Keep the TV's address

Lampa and your phone find Seedpipe by the TV's address in your network, for example `192.168.1.50`. The router can give the TV another one some day, and then both lose it. To prevent that, reserve the address in the router:

1. Read the TV's address on Seedpipe's screen: the numbers between `http://` and `:7373`.
2. Open the router's settings page in a browser. Its address and password are often on a sticker on the router. Look for **Address reservation**, **DHCP reservation** or **Static lease**.
3. Choose the TV in the list, or enter its MAC address from the bottom of **About This TV**. Wi-Fi and cable have different ones: take the one in use.
4. Enter the TV's address from point 1 and save.

If the address has changed already, see [Lampa's errors](#in-lampa).

## Watch in Lampa

Lampa is a free app by other developers that shows your films as posters and plays them. Lampa needs no account. Samsung's store needs one: sign in on the TV with a Samsung account if it asks.

**Prepare:** on the phone, open the web console at **Library** and leave it open. On the TV, open Seedpipe and take a photo of **Plugin address for Lampa on this TV**. It looks like `http://192.168.1.50:7373/seedpipe.js`. You need the address from your own screen: `127.0.0.1` does not work on a Samsung TV, because there an app can reach only itself under it.

**Open Lampa:**

1. On the TV open **Apps**, search for **Lampa**, install it and open it.
2. Lampa's first screen is in Russian: choose your language there.

If your TV's store does not have Lampa, install **Media Station X** from it instead, which can open Lampa. In it open **Settings > Start Parameter > Setup** and type only `lampa.mx`, without `http://`. Leave the security lock (HTTPS) off and confirm. If Lampa does not open, close Media Station X and open it again. If a **Link Validation** window appears, choose **Continue**.

**Add Seedpipe:**

1. In Lampa open **Settings > Extensions > Add Plugin**. The first time, Lampa warns about plugins by others: choose **Install Plugin**.
2. Type the address from your photo, this time with `http://`. One key types `http://` at once.
3. Finish with the **Ready** key. The remote's **Back** button throws away what you typed.
4. Lampa says **Plugin connected successfully**. Its entry may be called **Untitled** at first.
5. Open **Settings > Seedpipe > Connect**. If there is no **Seedpipe** section, close Lampa and open it again. Lampa shows a two-digit number. You can ignore its words about `seedpipe access`: they are for computers.
6. The web console on the phone says that an app asks for access: open **Notices**. If it shows the same number, choose **Allow**.

**Watch:** open **Torrents** in Lampa's left menu, choose the film, then its file.

If the picture stays black or there is no sound, open **Settings > Player > Player type** in Lampa and choose the other player. Both work on the TV that we tried. If your Lampa has no **Player type**, it has only one player: take another release. If a film still has no sound, its sound format may be one that your TV does not play, often DTS: take a release with AAC or AC3 sound. [Lampa plugin](lampa.md) has the rest.

## Every day

- **After the TV was switched off, open Seedpipe first** and wait for **Running**. Then open Lampa. Seedpipe does not start by itself.
- **Your phone** stays signed in: save the web console as a bookmark.
- You can leave Seedpipe while you watch: the server goes on.
- **Another phone:** choose **New code** on the TV and scan the QR code. A code works once and for up to 5 minutes.
- **A computer:** open the **Web console** address from the TV and type the one-time code into the second field, **Or a pairing code**.
- **Large films:** a TV has little memory. Start with films of up to 10–15 GB.
- **Your router:** Seedpipe asks it to let other people's torrent programs connect to the TV (UPnP and NAT-PMP), which helps with films that few people share. It opens the BitTorrent port only, never the web console. To turn that off, switch off **UPnP port mapping** and **NAT-PMP and PCP port mapping** under **Settings > Network & cache** in the web console and choose **Save and restart**. Do this while no film is playing: the server restarts.
- **Uploading:** Seedpipe uploads while you watch, as BitTorrent does. To turn that off, switch on **Settings > Network & cache > Disable uploading** in the web console and choose **Save for next start**. It works at once.
- **To support the project:** choose **Support Seedpipe** on the TV. It shows a QR code for each way to donate: Ko-fi, ЮMoney and, for crypto, the page with the [addresses](../README.md#support-the-project). Up and Down change the code, **Back** closes it. The web console has links to the same pages under **Settings > Support Seedpipe**.

## Update

Seedpipe does not update itself on a Samsung TV. The web console tells you when a new version is out. Its words about **Settings > About > Check for updates** on the TV are for the Android TV app.

1. Install the new version as in [step 6](#6-install-seedpipe), over the old one. It can reach Apps2Samsung's list a few hours after our release. **Do not delete the old app**: your films, settings and Lampa's access stay only if you install over it.
2. Open Seedpipe once, so that the new version starts.

Use the computer or phone that you used the first time. From another one the TV can refuse the update, because the signature is different. On a TV from 2021 or 2022 another computer should work too, but do not change between a computer and a phone. If you installed with a Samsung account, you can move the signature: in Apps2Samsung, **Settings > Backup and diagnostics > Export certificate…**, then **Import certificate…** on the other device.

If the address of that computer or phone has changed since, do steps 3 to 5 again.

## Remove

On the TV open **Apps > App Settings** (2021: the gear at the top), choose **Seedpipe** and then **Delete**. On a 2026 TV, hold **OK** on the app instead.

This deletes the library and the settings too. If the server was running, it stops by itself within a minute. **Remove** on the Home screen only takes the tile away.

## If something goes wrong

### While installing

| What you see | What to do |
|---|---|
| Nothing happens after `12345` | Open **App Settings** at the end of the Apps screen (2021: the gear at the top) and type it there. Without number keys, open the number pad with the **123** button first |
| The TV is not in Apps2Samsung | Switch the TV on, not only standby. Use the same network, not guest Wi-Fi, and switch the VPN off. On a Mac, allow the local network for it under **Privacy & Security > Local Network**. Then choose **⋯ > Rescan for TVs**, or **⋯ > Add TV by IP…** with the TV's address. To see it on the TV, open its settings, then **Connection** or **General**, then **Network > Network Status > IP Settings**. Only read it there |
| **No devices found** after **Install a file…** | The TV is not ready yet: do what its card in Apps2Samsung asks |
| "Developer Mode is on, but for …, not for this device" | The TV has another address in **Host PC IP**. Do steps 3 to 5 again with the address that Apps2Samsung shows |
| It asks for a restart again and again, or "its debug port isn't responding" | Pull the plug for one to two minutes. If that does not help, update the TV, check that Developer mode is still **On** and pull the plug again. A big update can delete a Seedpipe that is already installed |
| Installing worked before and does not now | Look for **Develop Mode** at the top of the Apps screen. If it is not there, do steps 3 to 5 again |
| "Access Denied" on Samsung's sign-in page | Choose **Copy sign-in link** and open it in another browser |
| "Replace seedpipe?", "Author certificate not match" or a different signing certificate | Choose **Cancel**: **Remove and install** deletes your library. The Seedpipe on the TV came from another computer, phone or tool: install from that one, see [Update](#update). If you cannot, [remove](#remove) it on the TV and install again. That deletes the library too |
| The signing certificate has expired, or **The Tizen certificate has ended** | If Apps2Samsung offers **Try anyway**, choose it. If the TV refuses, check the date and time on the TV. Leave Apps2Samsung's setting for signing as it was. If a TV from 2021 or 2022 still refuses, install from an Android phone with a Samsung account, and [remove](#remove) an older Seedpipe first |
| Insufficient space | Delete apps that you do not need |

### On Seedpipe's screen

| What you see | What to do |
|---|---|
| **The server went away by itself** | The TV may have needed the memory. Choose **Start**. If it comes back often, try a smaller film and [report it](#report-a-problem) |
| **Another program uses port 7373** | Another app on the TV has taken the port that Seedpipe needs. Restart the TV as in [step 5](#5-restart-the-tv), then open Seedpipe before other apps |
| **The server does not answer** | **Stop**, then **Start**. If that does not help, pull the plug for 10 seconds |
| **The server did not start** | Read the last lines. "No space left" means that the TV is full: delete apps. Otherwise restart the TV and try again, then [report it](#report-a-problem) with a photo |
| **no network** instead of an address | Connect the TV to your network. The address and the QR code then appear by themselves |

### On the phone

| What you see | What to do |
|---|---|
| The page does not open | Open Seedpipe on the TV, wait for **Running** and scan the QR code again: the server was off, or the TV has a new address. The phone must be on the same Wi-Fi as the TV, with VPN off. To check, open `http://192.168.1.50:7373/healthz` with your TV's address: `ok` means that the phone reaches Seedpipe |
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
| The key says `https://`, not `http://` | Lampa was opened over HTTPS and cannot reach Seedpipe. If you use Media Station X, set `lampa.mx` there again, with the security lock off |
| The film stops and loads | Too few people share it, or it is too large for your connection. Try another release |

## Report a problem

Open an [issue](https://github.com/lieranderl/seedpipe/issues/new/choose) in English or Russian. You need a free GitHub account. Choose **Bug report**, and **Samsung TV app** as the platform. Tell us:

- the TV's model code and its Tizen version: Apps2Samsung shows both under **⋯ > TV information**;
- Seedpipe's version, from the title on its screen;
- what you did and what happened;
- if there is an error, a photo of Seedpipe's screen;
- if the web console opens, the lines from **Settings > About > Recent warnings** and **Previous run**, at the very bottom of the page. Tap each to open it. If the server went away by itself, **Previous run** is the important one.

**Before you post:** cover the QR code and the codes in a photo. The lines seldom say what you watch. If one has `torrent=` or `info_hash=`, take out what follows it.

## What has been tried

On a QE65S95B from 2022 with Tizen 6.5: installing with Apps2Samsung on a Mac and updating with it over the old version, the QR code, adding films, playing and seeking in Lampa with both players, going on with a film from where it stopped and after a pause of more than 5 minutes, and the switches for UPnP and NAT-PMP.

Nobody has done these yet. We wrote those steps from the tools' own instructions and program code:

- any other TV, and so installing with a Samsung account on a TV from 2023 or newer;
- installing or updating from Windows, Linux or an Android phone;
- installing or updating from Apps2Samsung's list of apps;
- watching a long film to its end, a night in standby and a night switched off;
- installing after 1 January 2027. One of the certificates for TVs from 2021 and 2022 ends that day. By Tizen's published code the TV should still accept the app, and we will try it.
