# Подпись и публикация / Signing and Release Setup

Краткая инструкция по настройке подписи Android для GitHub Actions и установке или публикации iOS-сборки.

Guide for configuring Android release signing in GitHub Actions and signing or sideloading the iOS build.

---

## Android: создание релизного keystore

> Никогда не коммитьте `.jks` или `.keystore` файлы в git. Они уже добавлены в `.gitignore`.
> Храните резервную копию ключа и паролей отдельно: если потерять ключ, вы не сможете выпускать обновления приложения с тем же package ID.

Сгенерируйте ключ командой `keytool` (входит в JDK 17):

```bash
keytool -genkeypair \
  -v \
  -storetype JKS \
  -keystore kadr-studio-release.jks \
  -alias kadr-studio \
  -keyalg RSA \
  -keysize 4096 \
  -validity 10000
```

`keytool` запросит пароль хранилища (`keystore password`), данные сертификата и пароль ключа (`key password`). Запишите оба пароля и значение `alias`.

### Кодирование keystore в Base64

**Linux:**

```bash
base64 -w 0 kadr-studio-release.jks > keystore.b64
```

**macOS:**

```bash
base64 -i kadr-studio-release.jks | tr -d '\n' > keystore.b64
```

**Windows (PowerShell):**

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("kadr-studio-release.jks")) | Set-Content -NoNewline keystore.b64
```

Скопируйте содержимое `keystore.b64` в буфер обмена и удалите временный текстовый файл `keystore.b64`.

### GitHub Secrets

Откройте *Settings → Secrets and variables → Actions → New repository secret* и создайте 4 секрета:

| Secret | Значение / Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | Строка Base64 из файла `keystore.b64` (в одну строку, без пробелов) |
| `ANDROID_KEYSTORE_PASSWORD` | Пароль хранилища (`-storepass`) |
| `ANDROID_KEY_ALIAS` | Имя ключа (`kadr-studio` из примера выше) |
| `ANDROID_KEY_PASSWORD` | Пароль ключа (`-keypass`) |

Во время сборки workflow `.github/workflows/release.yml` декодирует ключ во временный каталог `$RUNNER_TEMP/release-keystore.jks` с правами `600`, передаёт в Gradle переменные окружения `KEYSTORE_PATH`, `KEYSTORE_PASSWORD`, `KEY_ALIAS`, `KEY_PASSWORD` и удаляет файл на шаге `if: always()`.

### Поведение без секретов

Если `ANDROID_KEYSTORE_BASE64` не задан, workflow всё равно соберёт универсальный `.apk` и `.aab` с отладочной подписью и выведет предупреждение в лог и в описание релиза. Это удобно для первого тестового прогона CI.

Если же `ANDROID_KEYSTORE_BASE64` задан, а любой из трёх остальных секретов отсутствует, сборка остановится с понятной ошибкой.

**Важно:** Android не даст установить релизную сборку поверх отладочной. После перехода на свой релизный ключ удалите тестовую версию с телефона перед установкой новой.

---

## iOS: установка `.ipa` и TestFlight

Workflow `build-ios` собирает `KadrStudio-<version>-ios.ipa` с флагом `--no-codesign`, так как для автоматической подписи нужен платный сертификат Apple Developer.

### Sideloading (без платного аккаунта)

1. Скачайте `KadrStudio-<version>-ios.ipa` из [GitHub Releases](https://github.com/<OWNER>/kadr-studio/releases/latest).
2. Выберите один из инструментов:
   - **AltStore** — установка по Wi-Fi или кабелю через AltServer на macOS/Windows.
   - **SideStore** — похож на AltStore, но обновляет подпись прямо на iPhone через локальный VPN без постоянного компьютера.
   - **Sideloadly** — простой десктопный загрузчик `.ipa` для macOS и Windows.
3. Авторизуйтесь своим Apple ID, установите `.ipa`, затем откройте *Настройки → Основные → VPN и управление устройством* и подтвердите доверие сертификату.

С бесплатным Apple ID подпись истекает через 7 дней. AltStore и SideStore умеют обновлять её автоматически; в Sideloadly нужно повторно подписать `.ipa`.

### Xcode и TestFlight (платный Apple Developer Program)

Для постоянной установки и распространения через TestFlight:

1. Откройте `app/ios/Runner.xcworkspace` в Xcode на Mac.
2. Убедитесь, что `libkadr_ffi.a` лежит в `app/ios/Runner/Frameworks/` (собирается командой `cargo build --release --target aarch64-apple-ios -p kadr_ffi`).
3. В разделе *Signing & Capabilities* выберите свою команду Apple Developer и уникальный Bundle Identifier.
4. Выполните *Product → Archive*, затем *Distribute App → TestFlight & App Store* (или загрузите через `xcrun altool` / App Store Connect API).

При необходимости можно добавить автоматическую подпись iOS в `release.yml`, сохранив `.p12` сертификат и provisioning profile в GitHub Secrets и установив их в связку ключей macOS-раннера перед сборкой.

---

## Quick English Summary

1. **Android keystore:** Run `keytool -genkeypair` shown above (RSA 4096, validity 10000 days). Never commit `.jks` or `.keystore` files.
2. **Encode:** Base64-encode the `.jks` into a single line using the Linux, macOS, or PowerShell snippet above.
3. **Secrets:** Add `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD` under *Settings → Secrets and variables → Actions*.
4. **Fallback:** Without `ANDROID_KEYSTORE_BASE64`, CI builds debug-signed `.apk`/`.aab` files and logs a warning so test runs succeed. When switching from debug-signed to release-signed builds, uninstall the old app on the device first.
5. **Partial config:** Setting `ANDROID_KEYSTORE_BASE64` without the other three secrets fails the job explicitly.
6. **iOS:** CI outputs an unsigned `KadrStudio-<version>-ios.ipa` ready for AltStore, SideStore, or Sideloadly (7-day refresh with a free Apple ID). For TestFlight or long-term installs, open `app/ios/Runner.xcworkspace` in Xcode, link `libkadr_ffi.a`, sign with a paid Apple Developer account, and archive/upload.
