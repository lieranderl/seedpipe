# LG TV

**English** · [Русский](lg-tv.ru.md)

Seedpipe for LG TVs runs the server on the TV itself: no box, computer or root is needed to watch. The app only starts the server and shows its addresses. You add films in the web console on a phone and watch them in Lampa on the TV.

LG's store does not have the app. You install it through LG's Developer Mode, which lets the TV take an app from your own computer. This page is for people who have never used it. Plan 45 minutes for the first time.

**This is the first release for LG TVs, and it has not played a film on a real TV yet.** An earlier build started on an LG G5 with webOS 26 but found nobody to download from. This one should fix that, and works in our tests on a computer. [What has been tried](#what-has-been-tried) has the details. If you install it, [tell us how it went](#report-a-problem), also when it works.

1. [Before you start](#before-you-start)
2. [Install](#install)
3. [Check that it works](#check-that-it-works)
4. [Watch in Lampa](#watch-in-lampa)
5. [Once a month: extend Developer Mode](#once-a-month-extend-developer-mode)
6. [Every day](#every-day)
7. [Update](#update) and [remove](#remove)
8. [If something goes wrong](#if-something-goes-wrong)

## Before you start

**Which TV do you have?** Seedpipe is meant for webOS 4.0 and newer, so for TVs from 2018 on. Press **Mute** on the remote three times: many LG TVs then show their model. The webOS version is in the settings under **TV Information**. LG counts in two ways:

| Year | webOS | The TV may call it |
|---|---|---|
| 2018 and 2019 | 4 | 4.x |
| 2020 | 5 | 5.x |
| 2021 | 6 | 6.x |
| 2022 | 22 | 7.x |
| 2023 | 23 | 8.x |
| 2024 | 24 | 9.x |
| 2025 | 25 | 10.x |
| 2026 | 26 | 11.x |

LG updates many TVs from 2022 on to webOS 26, so yours can be newer than its year.

**You also need:**

- a computer with Windows, macOS or Linux on the same home network as the TV. Guest Wi-Fi often keeps devices apart. Switch a VPN off;
- an e-mail address for a free LG account.

**Know this first:** LG made Developer Mode for testing apps. It runs out after about 41 days unless you [extend it](#once-a-month-extend-developer-mode), and then the TV deletes Seedpipe. An update of webOS can delete it too.

> [!WARNING]
> Where this page says **restart**, it means the TV's own restart or the wall plug. Never choose **Reset to Initial Settings**: it deletes all your apps and accounts.

## Install

### 1. Create an LG account

1. On the TV, look up **LG Services Country** in the settings, under **Location**. The account must have the same country, or the TV refuses it, and you cannot change the country later.
2. On a computer or phone open [webostv.developer.lge.com](https://webostv.developer.lge.com), choose **Sign In** and create an account. **Check the country before you go on**: the page guesses it.
3. Use an e-mail address and a password. An account made with Google, a social network or only a phone number does not work on the TV. You type the password with the remote later, so avoid rare characters.
4. Confirm the e-mail that LG sends you, and sign in once on that website.

An LG account with e-mail and password that you have already works too. One account serves one TV: for a second TV, make a second account.

### 2. Sign in to Developer Mode on the TV

1. Open LG's store on the TV (**LG Content Store**, **LG Apps** or **Apps**), search for **Developer Mode** and install it. Its icon is red, with a crossed wrench and pencil.
2. Open it and sign in with the whole e-mail address and the password.

**Go on only when this works.** In December 2026 several people with webOS 26 could not sign in here, and we found no fix that helps everyone. See ["requestLogin error"](#while-installing).

### 3. Turn Developer Mode on

1. In **Developer Mode** select **Dev Mode Status**. The TV restarts.
2. Open **Developer Mode** again. **Dev Mode Status** must be **ON**.
3. Turn **Key Server** on and leave this screen open. Leave **Clear Cache Data** off.

The screen now shows two things that you need in step 5:

- **IP Address**: the TV's address, such as `192.168.1.50`. There are two lines, for Wi-Fi (wireless) and cable (wired). Take the one with numbers.
- **Passphrase**: 6 characters. Capital and small letters matter.

### 4. Install webOS Dev Manager on the computer

[webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop) is a free tool by other developers. It sends the app to the TV. It is in English only. Open its [latest release](https://github.com/webosbrew/dev-manager-desktop/releases/latest) and take one file under **Assets**. Always take the newest version: older ones fail with webOS 26 and with new versions of macOS.

| Yours | File ends with | The first start |
|---|---|---|
| Windows 10 or 11 | `x64_en-US.msi` | If Windows says "Windows protected your PC", choose **More info > Run anyway**. Accept the licence and go through the pages. If Smart App Control blocks it and shows no such button, use another computer: that protection often cannot be turned on again |
| Mac | `universal.dmg` | Choose **Agree**, drag the app to **Applications** and open it. If macOS refuses, open **System Settings > Privacy & Security**, scroll down and choose **Open Anyway**. Then allow it to find devices on the local network |
| Ubuntu 24.04, Debian 13 or newer | `amd64.deb` | |
| Other Linux | `amd64.AppImage` | Make it executable |

### 5. Connect the computer to the TV

Dev Manager opens a guide by itself at its first start. Later you find it under the gear at the bottom left: **Devices > Add new device…**.

1. **Connection Mode:** leave **Use Developer Mode** and choose **Next**.
2. **Setup Developer Mode** is only a checklist. Choose **Skip**.
3. **Setup Device:** fill in two fields and leave the others as they are:
   - **Address:** the TV's address from step 3, without `http://`;
   - the field with the hint **Dev Mode passphrase**: the passphrase from step 3.
4. Choose **Finish**.

There is no message when it works: the guide closes and the page **Apps** appears. Its list can be empty.

### 6. Install Seedpipe

1. Open Seedpipe's [latest release](https://github.com/lieranderl/seedpipe/releases/latest) and download `seedpipe-X.Y.Z-lg-webos.ipk`. Releases have it from 1.7.0 on. The `.ipk` files with `openwrt` in their name are for routers.
2. In Dev Manager open **Apps**, the four squares on the left, and choose the blue **Install** button at the top right. Pick the file.
3. Wait. The text **Sending IPK to device…** can stay the same for minutes. When the window closes, Seedpipe is in the list **Installed**. There is no other message.

### 7. Open Seedpipe

On the TV press **Home** and open **Seedpipe**, usually at the end of the row of apps. The first start can take up to a minute. Then you see this:

![Seedpipe on an LG TV: Running, the address for Lampa, the web console's address, a QR code with a one-time code, and the buttons Stop, New code and Report](images/lg-app.png)

The installation is done. Dev Manager has saved the TV, so you do not need **Key Server** and the passphrase again. The TV turns Key Server off at every restart, and that is normal.

## Check that it works

1. Point the camera of a phone on the same Wi-Fi at the QR code and open the link. The web console opens and is already signed in. The browser may call the page not secure, because it is plain HTTP inside your home.
2. Choose **Add torrent**, paste a magnet link and choose **Add torrent** again. [WebTorrent's free torrents](https://webtorrent.io/free-torrents) has films that anyone may share.
3. Within a minute the film's name and size appear. This shows that the TV reaches other people's computers, so it can download. **On LG this is the step that failed before**: please [tell us](#report-a-problem) whether it works for you.

**Idle** with 0 seeders is normal for a film that nobody is watching.

## Watch in Lampa

Lampa is a free app by other developers that shows your films as posters and plays them. It opens inside Media Station X, an app from the TV's store. Lampa needs no account.

**Prepare:** on the phone, open the web console at **Library** and leave it open. On the TV, open Seedpipe once and wait for **Running**.

**Open Lampa:**

1. In LG's store search for **Media Station X** and install it. We could not check whether every country has it. If yours does not, search for **Lampa** itself and go on with **Add Seedpipe**.
2. In Media Station X open **Settings > Start Parameter > Setup** and type only `lampa.mx`, without `http://`. Leave the security lock (HTTPS) off and confirm.
3. If Lampa does not open, close Media Station X and open it again. If a **Link Validation** window appears, choose **Continue**.
4. Lampa's first screen is in Russian: choose your language there.

**Add Seedpipe:**

1. In Lampa open **Settings > Extensions > Add Plugin**. The first time, Lampa warns about plugins by others: choose **Install Plugin**.
2. Type `http://127.0.0.1:7373/seedpipe.js`, this time with `http://`. One key types `http://` at once. The address is the same on every LG TV and never changes.
3. Finish with the **Ready** key. The remote's **Back** button throws away what you typed.
4. Lampa says **Plugin connected successfully**. Its entry may be called **Untitled** at first.
5. Open **Settings > Seedpipe > Connect**. If there is no **Seedpipe** section, close Lampa and open it again. Lampa shows a two-digit number.
6. The web console on the phone asks whether to allow Lampa. If it shows the same number, choose **Allow**. You can ignore the words about `seedpipe access`: they are for computers.

If you answer on the TV instead, in the Seedpipe app: **Allow** is to the left of **Don't allow**. To the right is **Stop**, which ends the server.

**Watch:** open **Torrents** in Lampa's left menu, choose the film, then its file.

If the picture stays black, open **Settings > Player** in Lampa and choose the other player under **Player type for torrents**. If there is no sound, the film's sound format may be one that your TV does not play: many LG TVs do not play DTS. Take a release with AC3 or AAC sound. [Lampa plugin](lampa.md) has the rest.

## Once a month: extend Developer Mode

Developer Mode lasts 1000 hours, about 41 days. Put a monthly reminder in your calendar.

- **On the TV:** open **Developer Mode** and choose **EXTEND** (**Extend Session Time** in newer versions). The TV needs the internet for it.
- **Or on the computer:** in Dev Manager open **Info**, the letter i on the left, and choose **Renew session**. **Remaining duration** must go up. The TV shows the new time only after a restart.

This works only while time is left. Developer Mode also ends when the TV starts ten times without a network, or when you sign in with the same account on another TV.

When it has ended, the TV deletes Seedpipe and every other app that you installed this way. Then do steps 2, 3, 5 and 6 again. Your library may be gone too.

## Every day

- **After the TV was switched off, open Seedpipe first** and wait for **Running**, then open Lampa. Seedpipe does not start by itself.
- You can leave Seedpipe while you watch: the server goes on.
- **Another phone:** choose **New code** on the TV and scan the QR code. A code works once and for up to 5 minutes.
- **A computer:** open the **Web console** address from the TV and type the one-time code into the second field, **Or a pairing code**.
- **If the phone loses the web console,** the router has given the TV another address: scan the QR code again. You prevent that with an address reservation (DHCP reservation) for the TV in the router. Lampa is not affected.
- **Large films:** a TV has little memory. Start with films of up to 10–15 GB.
- **Uploading:** Seedpipe uploads while you watch, as BitTorrent does. To turn that off, switch on **Settings > Network & cache > Disable uploading** in the web console and choose **Save for next start**. It works at once.

## Update

Seedpipe does not update itself on an LG TV.

1. Download the new `.ipk` and install it as in [step 6](#6-install-seedpipe), over the old version. Do not delete the old app: your films, settings and Lampa's access stay.
2. Open Seedpipe once, so that the new version starts.

If Dev Manager cannot reach the TV, its address has changed. Turn **Key Server** on in Developer Mode, and in Dev Manager open the gear, **Devices**, your TV, change **Address** and choose **Save**. Then close Dev Manager and open it again.

## Remove

1. In the web console remove your torrents: LG leaves the app's folder on the TV.
2. Open Seedpipe and choose **Stop**.
3. Press **Home**, point at Seedpipe and hold **OK** until the apps can be edited. Choose the trash can and confirm.

Dev Manager 1.99.22 has no button to remove Seedpipe.

## If something goes wrong

### While installing

| What you see | What to do |
|---|---|
| "This email cannot be used as it differs from the service country setting" | The account's country is not the TV's. Make a second account with another e-mail address and the TV's country |
| "Try again. To proceed, visit LG developer site (developer.lge.com) and sign in first" | Sign in at [developer.lge.com](https://developer.lge.com/apptest/retrieveApptestList.dev) on a computer, enter the password again if it asks, then try on the TV |
| "requestLogin error" | Use the whole e-mail address and the account's own password, not Google. Do the same as in the line above. If it stays, only LG can help: write to LG at developer@lge.com with the TV's model, software and webOS version, your country and the time |
| **Failed to fetch private key** | The computer does not reach the TV. Check that **Key Server** is on, the address is right, both are on the same network and the VPN is off |
| **Failed to verify private key** | The passphrase is wrong. Mind capital and small letters |
| "No route to host" on a Mac | Allow the local network for Dev Manager under **System Settings > Privacy & Security > Local Network** |
| The computer still cannot connect | Unplug the TV for 30 seconds: the remote often only puts it to sleep. Then turn **Key Server** on again |
| "Can't install because of insufficient space" | Take the newest Dev Manager, and delete apps on the TV that you do not need |
| "Permission denied" while installing | Take the newest Dev Manager. If it stays after an update to webOS 26, we know no fix yet: [tell us](#report-a-problem) |
| Seedpipe is gone from the TV | Developer Mode has ended, or webOS was updated. See [Once a month](#once-a-month-extend-developer-mode) |

### On Seedpipe's screen

| What you see | What to do |
|---|---|
| **The server went away by itself** | The TV may have needed the memory. Choose **Start**. If it comes back often, try a smaller film and make a [report](#report-a-problem) |
| **Another program uses port 7373** | An older Seedpipe is still running. Unplug the TV for 10 seconds and open the app again |
| **The server does not answer** | **Stop**, then **Start**. If that does not help, unplug the TV for 10 seconds |
| **The server did not start** | Read the lines below it. If the storage is full, delete apps. Otherwise unplug the TV for 30 seconds and try again, then make a [report](#report-a-problem) |
| **The app can not keep its data on this TV** | You can watch, but the library is gone after the TV was off. Delete apps that you do not need, switch the TV off and on, and make a [report](#report-a-problem) if it stays |
| **no network** instead of an address | Connect the TV to your network. The address and the QR code then appear by themselves |

### On the phone

| What you see | What to do |
|---|---|
| The page does not open | The phone must be on the same Wi-Fi as the TV, with VPN off. Open `http://192.168.1.50:7373/healthz` with your TV's address: `ok` means that the phone reaches Seedpipe |
| The pairing code was rejected | It is used or too old. Choose **New code** on the TV and scan again |
| The management token was rejected | You typed the code into the first field. It belongs in the second, **Or a pairing code** |
| "Could not get its details from peers" | Nobody shares this torrent now. Try another one. If every torrent does this, make a [report](#report-a-problem) |

### In Lampa

| What you see | What to do |
|---|---|
| The plugin shows **404**, or Lampa "failed to test" it | Seedpipe is not running, or the address has a typing mistake. Open Seedpipe, compare every character, then choose the plugin and **Change link** |
| "Seedpipe is not running" or "cannot be reached" | Open Seedpipe on the TV, wait for **Running** and try again |
| Access was not allowed | Wait half a minute, choose **Connect** again and allow it on the phone within 5 minutes |
| The key says `https://`, not `http://` | Lampa was opened over HTTPS. Set `lampa.mx` in Media Station X again, with the security lock off |
| The film stops and loads | Too few people share it, or it is too large for your connection. Try another release |

## Report a problem

The app makes a report for us. It works also when the server did not start.

1. In Seedpipe choose **Report**, right after watching or after the error, and wait up to a minute.
2. Take a photo of every screen of it. **Down** goes on, **Back** closes it. It names the TV's model and the versions. It leaves out the codes, your films' names and other people's addresses, but look through it before you post it.
3. Open an [issue](https://github.com/lieranderl/seedpipe/issues/new/choose) in English or Russian with the photos and what happened. You need a free GitHub account. Choose **Bug report**, and **LG TV app** as the platform. The version is in the first line of the report.

**Before you post** a photo of Seedpipe's main screen, cover the QR code and the code.

## What has been tried

- On a real TV, an LG G5 with webOS 26: an earlier build installed and started, and Lampa connected to it. It found no peers, so nothing played.
- In LG's TV simulator and in tests on a computer, with the present version: downloading, playing, seeking, updating over the old version and the QR code.

Nobody has done these yet. We wrote those steps from the tools' own instructions and program code, and from what other people report:

- playing a film on any real LG TV;
- every other webOS version, though the app is made for 4.0 and newer;
- extending Developer Mode with Seedpipe installed, and a night in standby.
