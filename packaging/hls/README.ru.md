# Обработчик HLS для seedpipe на компьютере

[English](README.md) · **Русский**

Этот обработчик входит в пакеты seedpipe для Homebrew и Scoop и в архивы релизов для macOS, Windows и Linux на x86_64 и aarch64. Ему нужен GStreamer, который вы устанавливаете сами. Если seedpipe установлен из пакета, достаточно выполнить `brew install gstreamer` либо `scoop bucket add extras` и `scoop install extras/gstreamer`, а шаги ниже нужны только для архивов релизов и локальной сборки. См. [Воспроизведение в браузере на компьютере через HLS](https://github.com/lieranderl/seedpipe/blob/main/docs/install.ru.md#воспроизведение-в-браузере-на-компьютере-через-hls).

В архиве рядом лежат `seedpipe` и `seedpipe-hls-worker`. Держите оба исполняемых файла в одном каталоге и установите [среду выполнения GStreamer](https://gstreamer.freedesktop.org/download/) с плагинами base, good, bad и libav.

- **macOS:** используйте официальный универсальный установщик фреймворка GStreamer.
- **Windows:** используйте официальный установщик MSVC для своего процессора. Добавьте каталог `bin` установленного GStreamer в PATH, чтобы seedpipe мог загрузить библиотеки DLL обработчика. Нужна и среда выполнения Microsoft Visual C++ ([x64](https://aka.ms/vc14/vc_redist.x64.exe), [ARM64](https://aka.ms/vc14/vc_redist.arm64.exe)).
- **Linux:** установите пакеты своего дистрибутива: `gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good`, `gstreamer1.0-plugins-bad` и `gstreamer1.0-libav` (названия для Debian и Ubuntu). Готовые сборки обработчика рассчитаны на glibc 2.39 или новее. В более старых дистрибутивах с GStreamer 1.22 или новее обработчик можно собрать локально.

Проверьте среду выполнения командой `seedpipe-hls-worker --check` и запустите `seedpipe serve --web-ui --web-hls`. Добавляйте к именам расширение исполняемых файлов, принятое на вашей платформе, а если каталога из архива нет в PATH, указывайте относительный путь. seedpipe ищет обработчик рядом со своим исполняемым файлом, затем в PATH. Чтобы явно указать исполняемый файл, используйте `--web-hls=/path/to/seedpipe-hls-worker`.

Для локальной сборки установите заголовочные файлы для разработки и pkg-config. На macOS и Linux выполните `make hls-worker`. Другой вариант — CMake:

```sh
cmake -S packaging/hls -B target/hls -DCMAKE_BUILD_TYPE=Release
cmake --build target/hls --config Release
cmake --install target/hls --config Release --prefix worker-install
```

С официальным MSVC SDK передайте CMake ключ `-DSEEDPIPE_GSTREAMER_ROOT=<installation>` и выберите целевую архитектуру, которая соответствует SDK.

В веб-консоли откройте MKV из библиотеки и выберите **Смотреть в браузере**. Обработчик передаёт видео H.264 и HEVC без изменений, в исходном качестве. Для воспроизведения HEVC нужна поддержка декодера в браузере и системе. Звуковую дорожку выберите в плеере. AAC передаётся без изменений. AC-3, E-AC-3 и поддерживаемые варианты DTS преобразуются в стерео AAC. При смене звуковой дорожки обработчик запускается заново с текущего места фильма. Встроенные текстовые субтитры SRT и ASS/SSA отдаются в формате WebVTT. Браузер показывает субтитры по временной шкале фильма. Если нужны субтитры ASS с оформлением или графические субтитры, используйте исходный поток. Перемотка лучше всего работает, когда у файла есть индекс, а нужные части торрента доступны.
