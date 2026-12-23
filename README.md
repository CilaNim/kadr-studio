# Kadr Studio

[![Скачать для Android (.apk)](https://img.shields.io/badge/Android-Скачать_.apk-3DDC84?style=for-the-badge&logo=android&logoColor=white)](https://github.com/CilaNim/kadr-studio/releases/latest)
[![Скачать для iOS (.ipa)](https://img.shields.io/badge/iOS-Скачать_.ipa-000000?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/CilaNim/kadr-studio/releases/latest)

**Download:** [Android (.apk)](https://github.com/CilaNim/kadr-studio/releases/latest) | [iOS (.ipa)](https://github.com/CilaNim/kadr-studio/releases/latest)

> Замените `<OWNER>` в ссылках на имя пользователя или организации GitHub, где размещён репозиторий. / Replace `<OWNER>` in the links with your GitHub username or organization name.

Мобильный нелинейный видеоредактор с ядром на Rust (`wgpu` + DSP) и интерфейсом на Flutter. Все функции работают локально на устройстве, без подписок и водяных знаков.

Mobile non-linear video editor built on a Rust (`wgpu` + DSP) engine with a Flutter UI. Everything runs locally on your device, with no subscriptions or watermarks.

---

## Русский

### Установка на Android

1. Откройте [последний релиз](https://github.com/CilaNim/kadr-studio/releases/latest) и скачайте `KadrStudio-<version>-android-universal.apk`.
2. Откройте файл на телефоне и при запросе разрешите установку из этого источника (браузер или файловый менеджер).
3. Установите и запустите **Kadr Studio**. Для работы с медиа и микрофоном приложение запросит стандартные системные разрешения.

### Установка на iOS

Файл `KadrStudio-<version>-ios.ipa` собирается без подписи Apple Developer, поэтому устанавливается через инструмент sideloading:

1. Скачайте `KadrStudio-<version>-ios.ipa` со страницы [последнего релиза](https://github.com/CilaNim/kadr-studio/releases/latest).
2. Подпишите и установите `.ipa` через **AltStore**, **SideStore** или **Sideloadly** с помощью вашего Apple ID (с бесплатным Apple ID подпись действует 7 дней, затем приложение переподписывается).
3. Откройте *Настройки → Основные → VPN и управление устройством*, доверьте профиль разработчика и запустите **Kadr Studio**.

Для постоянной установки или раздачи тестерам можно переподписать проект в Xcode с платным аккаунтом Apple Developer и загрузить сборку в TestFlight (подробности в [`docs/SIGNING.md`](docs/SIGNING.md)).

### Что входит

Все перечисленные ниже возможности доступны сразу после установки:

| Раздел | Возможности |
| --- | --- |
| Таймлайн | Магнитная основная дорожка (ripple), неограниченные слои наложения (видео, фото, GIF, стикеры, текст) и аудио, pinch-to-zoom от 10 минут до покадровой точности, перестановка клипов долгим нажатием, ручки обрезки с точным таймкодом, slip, extract, duplicate, replace, freeze frame (3 с), reverse, Undo/Redo от 100 шагов |
| Скорость и кейфреймы | Обычная скорость `0.1x–8.0x` (шаг `0.05x`, сохранение тона через WSOLA), кривые Безье (до 12 точек, 6 пресетов), кейфреймы `+◆`/`-◆` для позиции, масштаба, поворота, прозрачности и громкости |
| Цвет | 13 параметров коррекции, режим «до/после» удержанием, применение ко всем клипам, кривые RGB (Master/R/G/B, до 16 точек, монотонная интерполяция Fritsch-Carlson) с живой гистограммой, 8-канальный HSL, встроенные фильтры и импорт `.cube` LUT (`17³`/`33³`/`65³`) |
| Композитинг и эффекты | 6 масок (Linear, Mirror, Radial, Rect, Heart, Star) с инверсией, растушёвкой и отдельной изоляцией жестов от трансформации клипа, Chroma Key с удалением рефлекса, 11 режимов наложения, 13 GPU-переходов (включая «Применить ко всем»), 12 видеоэффектов |
| Аудио | Громкость `0–200%` с мягким лимитером, Fade In/Out, извлечение звука из видео, ручные и автоматические маркеры ритма (FFT, 3 плотности) с прилипанием, шумоподавление, 5 пресетов изменения голоса, диктофон с отсчётом `3-2-1`, аудио-кейфреймы, мипмапы волны, 8 встроенных процедурных SFX |
| Текст и ИИ-инструменты | 5 категорий шрифтов (7 стартовых SIL OFL с кириллицей и латиницей), пакетный импорт `.ttf`/`.otf`/`.zip`, 15 анимированных шаблонов титров, 12 SVG-стикеров, импорт/экспорт `.srt`; загрузка моделей Whisper (`Tiny`/`Base`/`Small`) и Auto Cutout (`RVM`, `Selfie Segmentation`) по запросу с докачкой, проверкой SHA-256 и удалением в один тап |
| Проекты и экспорт | Пропорции `9:16`, `16:9`, `1:1`, `4:5`, `3:4`, `2.35:1`, Original и Custom; автосохранение каждые 5 с и восстановление после сбоя; шаблоны с заменяемыми слотами; прокси для плавного монтажа источников выше 1080p (экспорт всегда идёт из оригинала); экспорт `720p`/`1080p`/`2K`/`4K`, `24–60 FPS`, H.264/H.265, ручной битрейт с оценкой размера файла и безопасной отменой |

### Модели ИИ по запросу

Веса нейросетей не вшиваются в `.apk` или `.ipa`, чтобы базовый установщик оставался лёгким (сборка в CI проверяет отсутствие `*.bin`, `*.onnx`, `*.ggml`, `*.gguf`, `*.tflite`). В менеджере моделей можно скачать нужную модель в кэш приложения и в любой момент удалить её:

- Автосубтитры: `whisper-tiny` (~75 МБ), `whisper-base` (~142 МБ), `whisper-small` (~466 МБ), языки RU / EN / Auto.
- Вырезание объекта (Auto Cutout): `rvm-mobilenetv3` (~15 МБ) и `selfie-segmentation` (~4 МБ) с настройками растушёвки, расширения/сужения края, инверсии и дисковым кэшем альфа-масок.

Загрузка идёт по HTTPS с докачкой (`Range`), проверкой контрольной суммы SHA-256 перед переименованием и отображением занятого места на диске.

### Шрифты, контент и `assets_manifest.json`

Шрифты сгруппированы в 5 категорий (Базовые, Жирные, Кириллица, Рукописные, Моноширинные). Релизная сборка подгружает 7 открытых шрифтов SIL OFL с поддержкой кириллицы и латиницы скриптом `scripts/fetch_starter_fonts.sh`: Inter, Montserrat, Oswald, Bebas Neue, Playfair Display, Caveat и JetBrains Mono. Свои файлы `.ttf`, `.otf` и целые `.zip`-архивы можно добавить пакетным импортом (с проверкой путей и лимитом размера).

В стартовую библиотеку также входят 15 параметрических шаблонов титров, 13 GPU-переходов, 12 эффектов, 12 SVG-стикеров и 8 процедурных SFX WAV (`Whoosh`, `Pop`, `Click`, `CameraShutter`, `BassDrop`, `Riser`, `Ding`, `GlitchZap`). Дополнительные паки шрифтов, LUT, стикеров и SFX описываются в `assets_manifest.json` и обновляются без пересборки приложения.

### Архитектура

- `crates/engine_timeline` — модель проекта, магнитная логика таймлайна, интегральное вычисление кривых скорости (квадратура Гаусса-Лежандра), кейфреймы, настройки Auto Cutout, стек компактных команд Undo/Redo, атомарное автосохранение и шаблоны.
- `crates/engine_render` — граф рендера на `wgpu` (`Rgba16Float`), встроенные WGSL-шейдеры (`include_str!`), RGB-кривые, 8-канальный HSL, парсер `.cube`, 13 переходов, 12 эффектов, растеризатор текста и программный эталонный рендерер для CI без GPU.
- `crates/engine_audio` — неблокирующий ring buffer, микшер с лимитером, WSOLA, мипмапы волны, FFT-детектор битов, спектральное шумоподавление, эффекты голоса, запись WAV и процедурный синтез 8 SFX.
- `crates/engine_media` — интерфейсы аппаратных кодеков (`MediaCodec` / `VideoToolbox`), декодер `symphonia`, LRU-кэш кадров с реакцией на нехватку памяти, прокси и обратные сегменты, парсер `.srt`, каталог шрифтов, пакетный импорт `.ttf`/`.otf`/`.zip`, шаблоны титров, загрузчик `assets_manifest.json` и пайплайн экспорта.
- `crates/engine_ml` — менеджер моделей с докачкой по HTTP `Range` и проверкой SHA-256, движок Whisper (опциональный `whisper-native`), движок Auto Cutout (опциональный `ort-native` для NNAPI/CoreML) с дисковым кэшем альфа-масок и морфологической постобработкой.
- `crates/kadr_ffi` — потокобезопасный фасад `EditorSession` для Flutter (`cdylib` для Android, `staticlib` для iOS, опциональный флаг `frb`).
- `app/` — интерфейс на Flutter (адаптивная портретная и альбомная компоновка, `flutter_riverpod`), плюс мосты на Kotlin (`MediaCodec`, `Oboe`, `onTrimMemory`) и Swift (`VideoToolbox`, `AVAudioEngine`, предупреждения о памяти).

Пайплайн рендера передаёт кадры через GPU-текстуры без лишнего копирования в оперативную память; превью и экспорт используют один и тот же граф шейдеров.

### Системные требования

- **Android:** Android 8.0+ (API 26), ARM64 (`arm64-v8a`) или ARMv7 (`armeabi-v7a`), поддержка Vulkan или OpenGL ES 3.0+.
- **iOS:** iOS 15.0+, ARM64, поддержка Metal.

### Сборка и релизы

Проверка кода и тесты описаны в [`.github/workflows/ci.yml`](.github/workflows/ci.yml):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd app
flutter pub get
flutter analyze
flutter test
```

Чтобы выпустить новые `.apk`, `.aab` и `.ipa`, запушьте тег вида `v1.0.0` или запустите workflow `Release` вручную в разделе GitHub Actions. Релизный пайплайн скачивает стартовые шрифты через `scripts/fetch_starter_fonts.sh` и падает, если в бандл попали веса моделей. Для сборки с нативными привязками Whisper и ONNX Runtime задайте переменную репозитория `ENABLE_NATIVE_ML=true` (флаги `--features engine_ml/whisper-native,engine_ml/ort-native`). Настройка подписи Android и публикации iOS описана в [`docs/SIGNING.md`](docs/SIGNING.md).

---

## English

### Install on Android

1. Open the [latest release](https://github.com/CilaNim/kadr-studio/releases/latest) and download `KadrStudio-<version>-android-universal.apk`.
2. Tap the file on your device and allow installs from your browser or file manager when prompted.
3. Install and launch **Kadr Studio**. Grant media and microphone permissions when asked.

### Install on iOS

`KadrStudio-<version>-ios.ipa` is built unsigned, so you install it with a sideloading tool:

1. Download `KadrStudio-<version>-ios.ipa` from the [latest release](https://github.com/CilaNim/kadr-studio/releases/latest).
2. Sign and install the `.ipa` with **AltStore**, **SideStore**, or **Sideloadly** using your Apple ID (free Apple IDs expire after 7 days and need a refresh).
3. Go to *Settings → General → VPN & Device Management*, trust your developer profile, and open **Kadr Studio**.

For long-term installs or external testers, re-sign the app in Xcode with a paid Apple Developer account and upload to TestFlight. See [`docs/SIGNING.md`](docs/SIGNING.md).

### Feature matrix

All features below are enabled out of the box, with no subscriptions or watermarks:

| Area | Features |
| --- | --- |
| Timeline | Magnetic main track (ripple edit), unlimited overlay tracks (video, photo, GIF, stickers, text) and audio tracks, pinch-to-zoom from 10 minutes down to frame level, long-press clip reorder, trim handles with live timecodes, slip, extract, duplicate, replace, freeze frame (3 s), reverse, 100+ step Undo/Redo |
| Speed & keyframes | Regular speed `0.1x–8.0x` (`0.05x` step, pitch preservation via WSOLA), Bezier speed curves (up to 12 points, 6 presets), `+◆`/`-◆` keyframes for position, scale, rotation, opacity, and volume |
| Color | 13 adjustment controls, press-and-hold before/after comparison, apply to all clips, RGB curves (Master/R/G/B, up to 16 points, monotone Fritsch-Carlson spline) with live histogram, 8-channel HSL, built-in film presets, and `.cube` LUT import (`17³`/`33³`/`65³`) |
| Compositing & FX | 6 masks (Linear, Mirror, Radial, Rect, Heart, Star) with invert, feather, and gesture isolation from clip transform, Chroma Key with spill suppression, 11 blend modes, 13 GPU transitions (including Apply to All), 12 video effects |
| Audio | Volume `0–200%` with soft-clip limiter, Fade In/Out, extract audio from video, manual and FFT auto-beat detection (3 density levels) with beat snapping, spectral denoise, 5 voice changer presets, `3-2-1` voiceover recorder, audio keyframes, waveform mipmaps, 8 procedural SFX |
| Text & AI models | 5 font categories (7 starter SIL OFL Cyrillic+Latin fonts), batch `.ttf`/`.otf`/`.zip` import, 15 animated title templates, 12 SVG stickers, `.srt` import/export; on-demand Whisper (`Tiny`/`Base`/`Small`) and Auto Cutout (`RVM`, `Selfie Segmentation`) model downloads with resume, SHA-256 verification, and one-tap deletion |
| Projects & export | Aspect ratios `9:16`, `16:9`, `1:1`, `4:5`, `3:4`, `2.35:1`, Original, and Custom; 5 s atomic autosave with crash recovery; templates with replaceable slots; proxies for editing sources above 1080p (export always reads originals); `720p`/`1080p`/`2K`/`4K`, `24–60 FPS`, H.264/H.265 export with bitrate slider, file size estimate, and safe cancellation |

### On-demand ML models

Model weights are never shipped inside `.apk` or `.ipa` files, so the base installer stays small (CI fails the build if any `*.bin`, `*.onnx`, `*.ggml`, `*.gguf`, or `*.tflite` file ends up in the bundle). Download what you need into app cache and delete it in one tap when you want the space back:

- Auto-subtitles: `whisper-tiny` (~75 MB), `whisper-base` (~142 MB), `whisper-small` (~466 MB), languages RU / EN / Auto.
- Auto Cutout: `rvm-mobilenetv3` (~15 MB) and `selfie-segmentation` (~4 MB) with feather, expand/contract, invert, and a disk alpha-mask cache.

Downloads support HTTPS `Range` resume, verify SHA-256 before moving files into place, and show per-model and total disk usage.

### Fonts, starter content, and `assets_manifest.json`

Fonts are organized into 5 categories (Basic, Bold Headline, Cyrillic Display, Handwritten, Monospace). Release builds fetch 7 SIL OFL Cyrillic+Latin starter fonts via `scripts/fetch_starter_fonts.sh`: Inter, Montserrat, Oswald, Bebas Neue, Playfair Display, Caveat, and JetBrains Mono. You can also batch-import `.ttf`, `.otf`, or `.zip` archives with path-traversal and size checks.

The starter content library includes 15 parametric title templates, 13 GPU transitions, 12 video FX, 12 SVG stickers, and 8 procedural SFX WAVs (`Whoosh`, `Pop`, `Click`, `CameraShutter`, `BassDrop`, `Riser`, `Ding`, `GlitchZap`). Additional font, LUT, sticker, and SFX packs are listed in `assets_manifest.json` and update without rebuilding the app.

### Architecture

- `crates/engine_timeline` — non-destructive project model, magnetic timeline commands, Gauss-Legendre speed curve integration, keyframes, Auto Cutout config, compact Undo/Redo diff stack, atomic autosave, and template slots.
- `crates/engine_render` — `wgpu` (`Rgba16Float`) render graph, embedded WGSL shaders (`include_str!`), RGB curves, 8-channel HSL, `.cube` parser, 13 transitions, 12 FX, text rasterizer, and a software reference renderer for headless CI.
- `crates/engine_audio` — lock-free ring buffer, stereo mixer with soft limiter, WSOLA time-stretch, waveform mipmaps, FFT beat detector, STFT denoise, voice effects, WAV recording, and 8 procedural SFX generators.
- `crates/engine_media` — hardware codec bridge traits (`MediaCodec` / `VideoToolbox`), `symphonia` audio decoder, byte-budgeted LRU frame cache with memory-pressure trimming, proxy/reverse managers, `.srt` parser, font catalog, batch `.ttf`/`.otf`/`.zip` importer, title templates, `assets_manifest.json` loader, and export runner.
- `crates/engine_ml` — model manager with HTTP `Range` resume and SHA-256 verification, Whisper engine (optional `whisper-native`), and Auto Cutout engine (optional `ort-native` for NNAPI/CoreML) with disk alpha-mask caching and morphological post-processing.
- `crates/kadr_ffi` — thread-safe `EditorSession` facade exposing the Rust engine to Flutter (`cdylib` on Android, `staticlib` on iOS, optional `frb` feature).
- `app/` — Flutter mobile UI (adaptive portrait and landscape layouts, `flutter_riverpod`) with Kotlin (`MediaCodec`, `Oboe`, `onTrimMemory`) and Swift (`VideoToolbox`, `AVAudioEngine`, memory warning observer) bridges.

Preview and export run through the same shader graph using GPU textures to avoid copying full video frames through main memory.

### Minimum requirements

- **Android:** Android 8.0+ (API 26), ARM64 (`arm64-v8a`) or ARMv7 (`armeabi-v7a`), Vulkan or OpenGL ES 3.0+.
- **iOS:** iOS 15.0+, ARM64, Metal.

### Local checks and releases

Local checks mirror [`.github/workflows/ci.yml`](.github/workflows/ci.yml):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd app
flutter pub get
flutter analyze
flutter test
```

Push a `v*` tag (for example `v1.0.0`) or run the `Release` workflow manually in GitHub Actions to build and attach `.apk`, `.aab`, `.ipa`, and `SHA256SUMS.txt` to a GitHub Release. The release workflow fetches starter fonts via `scripts/fetch_starter_fonts.sh` and fails if any ML weight file slips into the app bundle. Set repository variable `ENABLE_NATIVE_ML=true` to enable `--features engine_ml/whisper-native,engine_ml/ort-native`. See [`docs/SIGNING.md`](docs/SIGNING.md) for Android keystore setup and iOS signing options.
