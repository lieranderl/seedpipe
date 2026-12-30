# Установка

[English](install.md) · **Русский**

Здесь собраны все способы установить seedpipe. Краткая версия есть в [README](../README.ru.md#установка); после установки переходите к разделу [Быстрый старт](../README.ru.md#быстрый-старт).

| Что у вас есть | Что использовать |
|---|---|
| macOS или Linux с Homebrew | [Homebrew](#homebrew-macos-и-linux) |
| Windows | [Scoop](#scoop-windows) или [архив для Windows](#архив-для-windows) |
| Сервер или NAS | [Docker](#docker) или [архив релиза](#архивы-релизов) |
| Роутер с OpenWrt | [OpenWrt](#openwrt) |
| Роутер Keenetic, Netcraze или другой с Entware | [Entware](#entware-keenetic-netcraze) |
| Телевизор или приставка с Android TV | [Android TV](#android-tv) |
| Телевизор Samsung 2021 года и новее или LG с webOS 4.0 и новее | [Samsung](samsung-tv.ru.md), [LG](lg-tv.ru.md) |
| Termux или adb на Android | [Командная строка Android](#командная-строка-android-termux-adb) |
| Браузер на компьютере, в котором нужно воспроизводить MKV | [Воспроизведение в браузере на компьютере через HLS](#воспроизведение-в-браузере-на-компьютере-через-hls) |
| Другая платформа или нужны необязательные возможности | [Сборка из исходников](#сборка-из-исходников) и [Возможности сборки](#возможности-сборки) |

## Homebrew (macOS и Linux)

```bash
brew install lieranderl/seedpipe/seedpipe
brew upgrade seedpipe             # позже, чтобы обновить
```

Формула подходит для macOS (универсальная сборка) и Linux на x86_64 и aarch64. `brew services start seedpipe` запускает службу в фоне без ключей: только API, только для этого компьютера и без веб-консоли (чтобы её включить, задайте `"web_ui": true` в [файле конфигурации](guide.ru.md#настройка-и-жизненный-цикл)). `seedpipe service install -- --web-ui` вместо этого запускает службу с теми ключами, которые вы укажете; см. [Запуск в фоне](#запуск-в-фоне).

## Scoop (Windows)

```powershell
scoop bucket add seedpipe https://github.com/lieranderl/scoop-seedpipe
scoop install seedpipe
scoop update seedpipe             # позже, чтобы обновить
```

Манифест подходит для x86_64 и ARM64. Чтобы служба работала в Windows в фоне, используйте программу-обёртку для системных служб, например NSSM; см. [Запуск в фоне](guide.ru.md#запуск-в-фоне).

## Воспроизведение в браузере на компьютере через HLS

MP4 и WebM веб-консоль воспроизводит напрямую. Поддерживаемые файлы MKV она тоже воспроизводит в браузере на компьютере, если установлен GStreamer и включён ключ `--web-hls`. Всё остальное уже есть в seedpipe: в его пакеты и архивы для macOS, Windows и Linux на x86_64 и aarch64 входит обработчик `seedpipe-hls-worker`, который перепаковывает MKV для браузера. GStreamer ставится отдельно, потому что он большой, а больше ни для чего в seedpipe не нужен.

1. Установите [seedpipe](#установка), затем GStreamer.

   macOS или Linux, через Homebrew:

   ```bash
   brew install gstreamer
   ```

   Windows, через Scoop (после установки откройте новое окно терминала):

   ```powershell
   scoop bucket add extras
   scoop install extras/gstreamer
   ```

   GStreamer нужна ещё и среда выполнения Microsoft Visual C++, которую Scoop вместе с ним не ставит. На большинстве компьютеров она уже есть; если на вашем нет, установите её для [x64](https://aka.ms/vc14/vc_redist.x64.exe) или [ARM64](https://aka.ms/vc14/vc_redist.arm64.exe).

   Если вы используете [архив релиза](#архивы-релизов), установите GStreamer с плагинами base, good, bad и libav: [руководство по обработчику HLS](../packaging/hls/README.ru.md) описывает, как это сделать на каждой платформе. Держите `seedpipe` и `seedpipe-hls-worker` в одном каталоге: служба ищет обработчик рядом с собой, а затем в `PATH`.

2. Запустите службу с веб-консолью и HLS:

   ```bash
   seedpipe serve --web-ui --web-hls
   ```

   Сначала она проверяет GStreamer. Если чего-то не хватает, она останавливается и сообщает, что установить. При первом запуске после установки или обновления GStreamer просматривает все плагины: это может занять минуту и больше.

3. Откройте [http://127.0.0.1:7373/ui](http://127.0.0.1:7373/ui) (входить с токеном нужно, только если вы его задали), откройте торрент, выберите файл MKV и нажмите **Смотреть в браузере**.

Чтобы служба работала в фоне, установите её как службу своего пользователя (агент launchd в macOS, пользовательский юнит systemd в Linux) с нужными ключами. `brew services` запускает службу без ключей, поэтому сначала остановите её (`brew services stop seedpipe`):

```bash
seedpipe service install -- --web-ui --web-hls
```

Готовой сборке обработчика для Linux нужна glibc 2.39 или новее. Всё остальное в seedpipe работает и без неё.

**Если у вас установлен `seedpipe-hls`.** До версии 1.5.2 включительно для HLS был отдельный пакет. `seedpipe-hls` пока работает: в нём те же файлы вместе с GStreamer, но в одном из следующих релизов его не станет. Библиотека и настройки сохранятся. Чтобы перейти на обычный пакет в Homebrew:

```bash
brew install gstreamer lieranderl/seedpipe/seedpipe
brew uninstall seedpipe-hls
```

Если он работает как служба, перед удалением выполните команду `seedpipe service install`, приведённую выше, и добавьте в неё все остальные ключи, с которыми вы устанавливали `seedpipe-hls`: она заменяет старую службу вместе с её ключами. В Scoop выполните `scoop install extras/gstreamer seedpipe/seedpipe`, затем `scoop uninstall seedpipe-hls`.

Видео H.264 и HEVC остаётся в исходном качестве; для HEVC ещё нужна поддержка декодера в браузере и системе (в Safari на Mac она есть). Звук AAC передаётся без изменений, а AC-3, E-AC-3 и поддерживаемые варианты DTS преобразуются в стерео AAC. Встроенные субтитры SRT и ASS/SSA показываются как обычный текст. Подробности — в [руководстве по обработчику HLS](../packaging/hls/README.ru.md).

**Веб-приложения.** То же преобразование доступно через API, поэтому веб-приложение может воспроизводить MKV с вашей службы так же, как ссылки `/stream`: оно читает список звуковых дорожек файла, запускает сеанс, опрашивает его и передаёт подписанный URL манифеста в hls.js (токена в URL медиаданных нет). Когда преобразование включено, `GET /api/v1/status` сообщает `"hls": true`; ключ `--web-ui` для этого не обязателен. Для веб-приложения с другого источника (origin), например `https://app.example`, службу нужно запустить с указанием этого источника:

```bash
seedpipe serve --web-hls --cors-origin https://app.example
```

См. [HLS на компьютере](http-api.ru.md#hls-на-компьютере) в справочнике по HTTP API.

## Docker

```bash
export SEEDPIPE_TOKEN="$(openssl rand -hex 16)"; echo "$SEEDPIPE_TOKEN"   # сохраните его: консоль его спросит
docker run -d --name seedpipe --restart unless-stopped \
  -e SEEDPIPE_TOKEN -v seedpipe:/data \
  -p 7373:7373 -p 6881:6881 -p 6881:6881/udp \
  ghcr.io/lieranderl/seedpipe:latest serve --no-upnp --web-ui
```

Затем откройте `http://<host>:7373/ui` и войдите с этим токеном. Чтобы остаться на одном релизе, укажите вместо `latest` его тег (например, `:1.10.1`) и добавьте `--no-update-check`, если консоль не должна сообщать о выходе новой версии.

Для Docker Compose скопируйте [`packaging/docker/compose.yaml`](../packaging/docker/compose.yaml) в отдельный каталог, запишите `SEEDPIPE_TOKEN=...` в файл `.env` рядом с ним и выполните `docker compose up -d`. Образу нужен токен, потому что запросы извне контейнера считаются управлением из сети. MKV в браузере образ не воспроизводит: в нём нет [обработчика HLS](#воспроизведение-в-браузере-на-компьютере-через-hls). Порты, хранение состояния, память, обновление и `make image` описаны в разделе [Docker](guide.ru.md#docker).

## Android TV

Скачайте `seedpipe-tv-X.Y.Z.apk` из последнего релиза и установите его вручную: скопируйте на телевизор и откройте файловым менеджером либо, включив отладку по сети, выполните на компьютере в той же сети `adb connect <tv-ip>` и `adb install -r seedpipe-tv-X.Y.Z.apk`. Следующие релизы ставятся из самого приложения (**Настройки > О приложении > Проверить обновления**). На Станцию Яндекса ставится `seedpipe-tv-X.Y.Z-yaos.apk` через Я.Диалоги, и обновления к ней ставятся так же ([Станции Яндекса](android-tv.ru.md#станции-яндекса)). Подробности, настройки приложения и самостоятельная сборка APK описаны в руководстве [Android TV](android-tv.ru.md#установка).

## Командная строка Android (Termux, adb)

В архивах для Android лежит отдельный исполняемый файл `seedpipe`, собранный для собственной libc Android. Выберите архив, который соответствует ABI пользовательского пространства устройства (`adb shell getprop ro.product.cpu.abilist`), и запустите файл из Termux или из `adb shell`; см. [Отдельный исполняемый файл](android-tv.ru.md#отдельный-исполняемый-файл).

## Архивы релизов

Готовые сборки доступны начиная с версии 0.1.0. К каждому релизу на [странице релизов](https://github.com/lieranderl/seedpipe/releases) приложены перечисленные ниже файлы, а также `SHA256SUMS` и `THIRD-PARTY-LICENSES.txt`. `X.Y.Z` обозначает версию релиза, например 1.0.0.

| Платформа | Архитектуры | Что скачать |
|---|---|---|
| Linux | x86_64, aarch64, armv7, i686, riscv64 | `seedpipe-X.Y.Z-linux-ARCH.tar.gz`: статический исполняемый файл на musl, без зависимостей |
| macOS | Apple silicon и Intel | `seedpipe-X.Y.Z-macos-universal.tar.gz`: универсальный исполняемый файл |
| Windows | x86_64, ARM64 | `seedpipe-X.Y.Z-windows-x86_64.zip`, `-windows-arm64.zip`: `seedpipe.exe` со встроенной библиотекой времени выполнения C |
| FreeBSD | x86_64 | `seedpipe-X.Y.Z-freebsd-x86_64.tar.gz` |
| Android TV | arm64-v8a, armeabi-v7a | `seedpipe-tv-X.Y.Z.apk`: приложение для ТВ со встроенным движком, для обоих ABI; `seedpipe-tv-X.Y.Z-armeabi-v7a.apk`, `-arm64-v8a.apk`: меньше размером, для одного ABI; `seedpipe-tv-X.Y.Z-yaos.apk`: то же для Станций Яндекса |
| Android (командная строка) | arm64-v8a, armeabi-v7a | `seedpipe-X.Y.Z-android-arm64-v8a.tar.gz`, `-android-armeabi-v7a.tar.gz`: отдельный исполняемый файл для Termux или adb |
| OpenWrt | ARM64, x86_64 | `seedpipe-X.Y.Z-openwrt-ARCH.ipk` (24.10 и более старые) и `.apk` (25.12, не приложение для Android): [пакеты для роутеров](#openwrt); начиная с 1.5.2 |
| Телевизор Samsung | Tizen 6.0 и новее | `seedpipe-X.Y.Z-samsung-tizen.tpk`: [телевизор Samsung](samsung-tv.ru.md); с версии 1.7.0 |
| Телевизор LG | webOS 4.0 и новее | `seedpipe-X.Y.Z-lg-webos.ipk`: [телевизор LG](lg-tv.ru.md); с версии 1.7.0 |
| Расширение для браузера | Chrome 140 или новее | `seedpipe-browser-X.Y.Z.zip`: [расширение для Chrome](browser-extension.ru.md), распаковать и загрузить; проще установить из [Интернет-магазина Chrome](https://chromewebstore.google.com/detail/seedpipe/kikdmfmeeegmmfedbanadhomnlnfbgfk); начиная с 1.4.0 |
| Docker | amd64, arm64, arm/v7 | `ghcr.io/lieranderl/seedpipe:X.Y.Z` и `latest` для самого нового стабильного релиза |

В каждом архиве один каталог, `seedpipe-X.Y.Z-NAME/`, с исполняемым файлом, README, LICENSE, NOTICE и THIRD-PARTY-LICENSES.txt. В архивах для macOS, Windows и Linux на x86_64 и aarch64 есть ещё `seedpipe-hls-worker` и HLS.md для [воспроизведения MKV в браузере](#воспроизведение-в-браузере-на-компьютере-через-hls) с GStreamer. [Процесс выпуска релизов](release.md) собирает каждый файл, проверяет его размер, считает контрольную сумму и подписывает его там, где настроены ключи; все файлы описаны в разделе [Artefacts](release.md#artefacts) (на английском).

### Архивы для Linux, FreeBSD и macOS

```bash
v=1.10.1   # укажите нужную версию со страницы релизов
base=https://github.com/lieranderl/seedpipe/releases/download/v$v
curl -LO "$base/seedpipe-$v-linux-x86_64.tar.gz" -LO "$base/SHA256SUMS"
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf "seedpipe-$v-linux-x86_64.tar.gz"
sudo install "seedpipe-$v-linux-x86_64/seedpipe" /usr/local/bin/
seedpipe --version
```

Чтобы [воспроизводить MKV в браузере](#воспроизведение-в-браузере-на-компьютере-через-hls), установите рядом обработчик из того же каталога (macOS, а также Linux на x86_64 и aarch64):

```bash
sudo install "seedpipe-$v-linux-x86_64/seedpipe-hls-worker" /usr/local/bin/
```

Задайте в `v` последнюю версию и замените `linux-x86_64` на имя своей платформы из таблицы. В macOS, где `sha256sum` может не быть, сравните вывод `shasum -a 256 FILE` со строкой этого файла в `SHA256SUMS`. `gh attestation verify FILE --repo lieranderl/seedpipe` (GitHub CLI 2.49 или новее) проверяет ещё и то, что файл собран процессом выпуска релизов этого репозитория; см. [Checking a download](release.md#checking-a-download) (на английском).

### OpenWrt

Начиная с версии 1.5.2 в релизах есть пакеты для роутеров с процессором ARM64 (`aarch64`) или x86-64. На роутере с OpenWrt 24.10 или новее, от имени root:

```bash
wget -O- https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/openwrt/install.sh | sh
```

Команда установит seedpipe как службу и выведет адрес консоли и токен. Чтобы обновить seedpipe, выполните её ещё раз. При обновлении прошивки настройки и библиотека сохраняются, а сам пакет — нет: после него снова выполните эту команду. Настройки, память, библиотека на USB-накопителе и установка без скрипта описаны в [руководстве по пакету](../packaging/openwrt/README.md) (на английском). Для [Lampa](lampa.ru.md) нужна ещё одна настройка. Приложение для Android TV может [показывать и воспроизводить библиотеку роутера](android-tv.ru.md#другой-seedpipe-в-сети).

Пакеты проверены на OpenWrt 24.10 и 25.12 в виртуальных машинах. На настоящем роутере один пользователь тестового пакета с ImmortalWrt 24.10 сообщил, что консоль и сопряжение с Lampa работают; если попробуете, [расскажите, что получилось](https://github.com/lieranderl/seedpipe/discussions).

#### OpenWrt без пакета

Для другого процессора возьмите статический исполняемый файл для Linux. Эти шаги проверены с версией 1.5.1 на OpenWrt 25.12 (aarch64) в виртуальной машине с 256 МБ памяти.

| `uname -m` на роутере | Архив |
|---|---|
| `aarch64` | `linux-aarch64` |
| `armv7l` | `linux-armv7`; нужен процессор с аппаратным FPU (VFP), который есть не во всех роутерах |
| `x86_64` | `linux-x86_64` |
| `i686` | `linux-i686` |
| `riscv64` | `linux-riscv64` |
| `mips`, `mips64` | нет: сборки для MIPS не выпускаются |

Исполняемый файл занимает около 13 МБ. При этой проверке процесс с параметрами ниже использовал 10 МБ памяти в покое и до 52 МБ во время потока. Торрент с очень большими частями занимает [больше](../packaging/openwrt/README.md#memory) (на английском).

Распакуйте архив на компьютере и скопируйте исполняемый файл на роутер (подставьте его адрес и имя своего архива):

```bash
ssh root@192.168.1.1 'cat > /usr/bin/seedpipe && chmod +x /usr/bin/seedpipe' < seedpipe-X.Y.Z-linux-aarch64/seedpipe
```

Команде `seedpipe service install` нужен systemd, которого в OpenWrt нет. Вместо неё создайте на роутере файл `/etc/init.d/seedpipe` со своим длинным токеном:

```sh
#!/bin/sh /etc/rc.common
USE_PROCD=1
START=95
STOP=10

start_service() {
    procd_open_instance
    procd_set_param command /usr/bin/seedpipe serve --web-ui \
        --profile tv --cache-burst off \
        --listen 0.0.0.0:7373 --lan-control \
        --state-dir /etc/seedpipe
    procd_set_param env SEEDPIPE_TOKEN="ваш-токен" SEEDPIPE_EVENTS_DIR=/tmp/log/seedpipe SEEDPIPE_SYSLOG=1
    procd_set_param respawn
    procd_set_param stdout 1
    procd_set_param stderr 1
    procd_close_instance
}
```

`STOP=10` даёт seedpipe закрыть библиотеку перед перезагрузкой. Затем запустите службу, сразу и при каждой загрузке:

```bash
chmod 700 /etc/init.d/seedpipe
/etc/init.d/seedpipe enable
/etc/init.d/seedpipe start
logread -e seedpipe
```

Консоль откроется по адресу `http://192.168.1.1:7373/ui`. Она работает по обычному HTTP, поэтому не открывайте порт 7373 в WAN; стандартный межсетевой экран OpenWrt держит его закрытым.

При обновлении прошивки сохраняются только указанные файлы. Чтобы сохранить seedpipe, его токен и библиотеку:

```bash
printf '/etc/init.d/seedpipe\n/etc/rc.d/S95seedpipe\n/etc/rc.d/K10seedpipe\n/etc/seedpipe/\n/usr/bin/seedpipe\n' >> /etc/sysupgrade.conf
```

Перед обновлением выполните `/etc/init.d/seedpipe stop`: библиотека копируется, пока seedpipe ещё работает, и последние места просмотра в копию не попадут.

Библиотека записывается во флеш-память роутера, но во время просмотра редко; `SEEDPIPE_EVENTS_DIR` держит журнал предупреждений в оперативной памяти. Если подключён USB-накопитель, укажите в `--state-dir` каталог на нём. При обновлении прошивки накопитель сохраняет его сам, поэтому не вписывайте этот путь в `sysupgrade.conf`: иначе библиотека скопируется во флеш-память. Чтобы обновить seedpipe, выполните `/etc/init.d/seedpipe stop`, скопируйте новый исполняемый файл, как описано выше, и запустите службу снова.

### Entware (Keenetic, Netcraze)

Для роутеров с процессором ARM64 (`aarch64`) или x86-64, на которых в `/opt` установлен [Entware](https://github.com/Entware/Entware/wiki). Для MIPS, который стоит во многих моделях Keenetic, сборки нет; процессор покажет `uname -m`. В консоли Entware, от имени root:

```bash
opkg update && opkg install curl ca-bundle && curl -fsSL https://raw.githubusercontent.com/lieranderl/seedpipe/main/packaging/entware/install.sh | sh
```

Команда установит seedpipe, включит запуск при каждой загрузке и выведет адрес консоли и токен. Чтобы обновить seedpipe, выполните её ещё раз. Настройки, память, переход с ручной установки и удаление описаны в [руководстве для Entware](../packaging/entware/README.md) (на английском). Для [Lampa](lampa.ru.md) нужна ещё одна настройка.

Установщик проверен с набором Entware для Keenetic в виртуальной машине ARM64, но пока не на настоящем роутере; если попробуете, [расскажите, что получилось](https://github.com/lieranderl/seedpipe/discussions).

### Архив для Windows

Распакуйте zip-архив для Windows и поместите `seedpipe.exe` в каталог из `PATH`, а если хотите [воспроизводить MKV в браузере](#воспроизведение-в-браузере-на-компьютере-через-hls), положите туда же `seedpipe-hls-worker.exe`; `Get-FileHash seedpipe-X.Y.Z-windows-x86_64.zip` выводит SHA-256, который нужно сравнить с `SHA256SUMS`.

## Сборка из исходников

| Что нужно | Примечания |
|---|---|
| Rust 1.95 или новее | [rustup.rs](https://rustup.rs) |
| Компилятор C | Любой, который находит `cc`; CMake не нужен |
| NASM | Только для Windows x86_64 (или задайте `AWS_LC_SYS_PREBUILT_NASM=1`) |

```bash
git clone https://github.com/lieranderl/seedpipe.git && cd seedpipe
cargo build --locked --release -p seedpipe
# исполняемый файл: target/release/seedpipe (seedpipe.exe в Windows)
```

seedpipe написан на чистом Rust, не считая двух криптографических библиотек на C (ring и aws-lc), поэтому собирается везде, где у Rust есть стандартная библиотека. В [`Makefile`](../Makefile) есть команды для основных видов сборки, включая кросс-сборку для Linux и Android: выполните `make`, чтобы увидеть список целей.

## Возможности сборки

Все сборки релизов содержат возможности по умолчанию: архивы для всех платформ, Homebrew, Scoop, образ Docker и движок в APK для ТВ. Для остальных нужна сборка из исходников.

| Возможность Cargo | По умолчанию | Что добавляет |
|---|---|---|
| `persist` | вкл. | Библиотека, места остановки и настройки сохраняются после перезапуска |
| `web-ui` | вкл. | Веб-консоль по адресу `/ui` и подключение телефона по QR-коду |
| `api-docs` | вкл. | Интерактивный справочник API по адресу `/api/docs` |
| `lampa` | вкл. | Плагин для Lampa по адресу `/seedpipe.js` |
| `dlna` | вкл. | `serve --dlna`: медиасервер DLNA только для чтения для смарт-телевизоров, Kodi и VLC в локальной сети (без этого ключа не работает) |
| `proxy` | выкл. | `--proxy socks5://…`, `--bind-interface`, `--bind-address` |
| `mse` | вкл. | Шифрование протокола BitTorrent, `--encryption` |
| `blocklist` | выкл. | Список блокировки IP для пиров, `--blocklist` |
| `mdns` | выкл. | `serve --mdns` объявляет службу в сети как `HOST.local` (только Unix) |

Кое-что зависит не от сборки, а от платформы:

- **HLS на компьютере** (`--web-hls`) недоступен на Android и в образе Docker. Для него нужен GStreamer, а готовый обработчик (worker) есть только для macOS, Linux на x86_64 и aarch64 и Windows; на других платформах [соберите его сами](../packaging/hls/README.ru.md).
- **`seedpipe service`** поддерживает Linux (systemd) и macOS (launchd).
- **Запрет перехода компьютера в сон** во время стриминга работает в macOS и Windows.

```bash
cargo build --locked --release -p seedpipe --features proxy,blocklist
cargo build --locked --release -p seedpipe --no-default-features --features persist   # самая компактная сборка службы
```

## Запуск в фоне

`seedpipe service install` создаёт пользовательский юнит systemd в Linux или агент launchd в macOS, а также может вывести общесистемный юнит с изоляцией (sandbox). В Windows запускайте seedpipe через NSSM. См. [Запуск в фоне](guide.ru.md#запуск-в-фоне).

```bash
seedpipe service install -- --web-ui
```
