<p align="center">
  <img src="docs/hero.svg" alt="Untitled Reload: главный экран плеера с «Моей волной», обложкой и текстом песни" width="100%">
</p>

<h3 align="center">Яндекс Музыка, Spotify, SoundCloud и YouTube Music в одном окне</h3>

<p align="center">
  Нативный плеер на Rust для macOS и Windows. Без Electron.<br>
  Интерфейс на русском, английском и украинском.
</p>

<p align="center">
  <a href="#что-умеет">Что умеет</a> ·
  <a href="#сервисы">Сервисы</a> ·
  <a href="#установка">Установка</a> ·
  <a href="#ключи">Ключи</a> ·
  <a href="#клавиши">Клавиши</a>
</p>

<br>

## Одна медиатека на всё

Лайки и плейлисты со всех подключённых сервисов лежат рядом. Значок на обложке
показывает, откуда трек, и играет он только со своей площадки.

<p align="center">
  <img src="docs/playlist.webp" alt="Плейлист Spotify, слева общая медиатека, справа текст песни" width="100%">
</p>

## Артист целиком

Карточка собирает артиста сразу с нескольких сервисов: слушатели в месяц,
популярные треки и релизы. Площадка переключается одним нажатием.

<p align="center">
  <img src="docs/artist.webp" alt="Карточка артиста: слушатели на разных сервисах и популярные треки" width="100%">
</p>

## Что умеет

**Слушать**
- **Три бесконечных потока:** «Моя волна» Яндекса, AI DJ от Spotify без голоса ведущего и собственный «Вайб без названия», который учится на том, что вы слушаете.
- **Общий микс вместо AI DJ,** если Spotify не даёт его вашему аккаунту.
- **Рекомендации** по вашим самым частым трекам.
- **Эквалайзер** на 10 полос.
- **Мини-плеер** и полноэкранный режим.

**Читать и петь**
- **Синхронный текст** из LRCLIB: строки идут вместе с песней.
- **Режим автора:** вставьте текст, отметьте строки в такт и опубликуйте в LRCLIB.

**Сохранять**
- **Скачивание** в MP3, WAV, FLAC или OGG. Кроме Spotify: его треки защищены.
- **История года** в обычном текстовом файле: что играло, сколько раз и сколько секунд.
- **Статус в Discord** с обложкой и полосой прогресса.

## Сервисы

| | Сервис | Вход | Что даёт |
|:-:|---|---|---|
| <img src="assets/services/yandex.png" width="24" alt=""> | **Яндекс Музыка** | окно Яндекса, нужен Плюс | Моя волна, чарт, лайки, плейлисты |
| <img src="assets/services/spotify.png" width="24" alt=""> | **Spotify** | в браузере, Premium или Free | поиск, лайки, плейлисты, AI DJ |
| <img src="assets/services/soundcloud.png" width="24" alt=""> | **SoundCloud** | своё приложение SoundCloud | лайки, плейлисты; поиск и без входа |
| <img src="assets/services/youtube.png" width="24" alt=""> | **YouTube Music** | не нужен | поиск и миксы |

Для Spotify Free нужен установленный Firefox: звук идёт через веб-плеер.

## Установка

Готовых сборок пока нет, плеер собирается из исходников. Понадобится
[Rust](https://rustup.rs) 1.85 или новее. [Ключи](#ключи) лучше вписать до сборки.

### macOS

```bash
brew install mpv yt-dlp ffmpeg
./build-app.sh
```

Приложение появится в `~/Applications`.

### Windows

```powershell
cargo build --release
```

Положите `mpv.exe`, `yt-dlp.exe` и `ffmpeg.exe` в папку `tools` рядом с программой.

<details>
<summary>Собрать версию для Windows на Mac</summary>

```bash
brew install mingw-w64
rustup target add x86_64-pc-windows-gnu
./build-windows.sh
```

</details>

## Ключи

В репозитории нет ни одного ключа. Скопируйте пример и впишите свои:

```bash
cp keys.env.example keys.env
```

`keys.env` читается при сборке и не попадает в git. Без ключа плеер всё равно
собирается и работает, отключается только то, чему этот ключ нужен.

| Ключ | Для чего | Где взять |
|---|---|---|
| `SPOTIFY_CLIENT_ID` | вход в Spotify | [developer.spotify.com](https://developer.spotify.com/dashboard) |
| `SOUNDCLOUD_CLIENT_ID`<br>`SOUNDCLOUD_CLIENT_SECRET` | вход в SoundCloud | [soundcloud.com/you/apps](https://soundcloud.com/you/apps) |
| `YANDEX_CLIENT_ID`<br>`YANDEX_LINK_SALT` | вход в Яндекс и ссылки на треки | |
| `DISCORD_CLIENT_ID` | статус в Discord | [discord.com/developers](https://discord.com/developers/applications) |
| `SITE_URL` | кнопка в статусе Discord | любая ваша страница |

В настройках приложения Spotify укажите адрес возврата `http://127.0.0.1:8898/login`.

<details>
<summary>Свои ключи SoundCloud без пересборки</summary>

Положите в папку данных плеера файл `soundcloud_app.json`, он важнее ключей сборки:

```json
{"client_id": "…", "client_secret": "…"}
```

Папка данных: `~/Library/Application Support/Mono` на macOS, `%APPDATA%\Mono` на Windows.

</details>

## Клавиши

| Действие | Клавиши |
|---|---|
| Пауза | <kbd>Пробел</kbd> |
| Перемотка на 10 секунд | <kbd>←</kbd> <kbd>→</kbd> |
| Соседние треки | <kbd>⌘</kbd> <kbd>←</kbd> <kbd>→</kbd> |
| Поиск | <kbd>⌘</kbd> <kbd>F</kbd> |
| Боковая панель | <kbd>⌘</kbd> <kbd>B</kbd> |
| Масштаб | <kbd>⌘</kbd> <kbd>+</kbd> <kbd>−</kbd> <kbd>0</kbd> |
| Выйти из полного экрана | <kbd>Esc</kbd> |

На Windows вместо <kbd>⌘</kbd> работает <kbd>Ctrl</kbd>.

## Разработка

```bash
cargo test --release
```

`Cargo.lock` держит `vergen 9.0.6`: с более новой версией librespot 0.8 не собирается.

## Чужой код

- Шрифты [Unbounded](https://github.com/w3f/unbounded) и [Space Mono](https://github.com/googlefonts/spacemono), лицензия OFL, тексты в `assets/fonts`.
- `vendor/librespot-core`: изменённый [librespot](https://github.com/librespot-org/librespot), лицензия MIT.
- `vendor/zapret-tpws`: [tpws](https://github.com/bol-van/zapret), лицензия MIT.

Untitled Reload не связан с Яндексом, Spotify, SoundCloud и YouTube. Названия и
логотипы принадлежат их владельцам.
