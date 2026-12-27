# VeloSonic for Windows

The Windows version of VeloSonic, a music player for your own [Navidrome](https://www.navidrome.org) or Subsonic server. Native WinUI 3 controls, written in Rust. No web page dressed up as a desktop app.

> "Because if your UI isn't transparent and glowing, do you even really like music?" – now with a taskbar.

![Home page with recently played and recently added albums](docs/images/home.png)

| Album | Player | Lyrics |
|---|---|---|
| ![Album page with its songs](docs/images/album.png) | ![Large player with song info and similar songs](docs/images/player.png) | ![Word-by-word lyrics](docs/images/lyrics.png) |

---

## 📦 Install

1. Download `VeloSonic-<version>.exe` from the [latest release](https://github.com/iLazlow/VeloSonic-Windows/releases/latest).
2. Run it. No administrator rights needed.
3. Enter the address of your server, your username and your password.

**Requirements:** Windows 10 (1809 or later) or Windows 11, 64-bit x64.

The installer is not signed, so Windows SmartScreen may warn you. "More info" → "Run anyway" continues.

After that the app looks for new versions by itself and installs them when you say so. You can switch the check off at the bottom of the settings.

---

## 🚀 Features

### 📚 Your Library
- **Multiple servers:** Combine several servers into one library, each with its own login.
- **Fast sync:** After the first full sync, only new and changed albums are fetched.
- **Search:** Your local library first, then your servers. It also works offline.
- **Artist and album pages:** Top songs, biography, similar artists, "Appears on" and more.

### 🛠 Playlists
- **Manage:** Create, rename, sort, pin, share, set a cover, or delete them without regret.
- **Smart playlists:** Define rules, let Navidrome do the thinking.
- **Import:** From an [Exportify](https://exportify.net) CSV file, or from a Spotify link with your own Spotify API credentials.
- **Share links:** For songs, albums, artists and playlists, with a page to manage all the ones you forgot about.

### 📶 Offline
- **Downloads:** Songs, albums, playlists, or all your liked songs. Downloaded albums and playlists fetch new songs on their own.
- **Offline mode:** Browse and play without a server. Scrobbles and playlist additions are sent later.
- **Cache:** Adjustable size, and upcoming songs can be loaded ahead of time.

### 🎧 Audio
- **Formats:** FLAC, MP3, AAC, M4A, Ogg Vorbis and WAV play directly. The server converts the rest, Opus included.
- **Transcoding:** Separate format and bit rate for streaming and downloads.
- **Gapless, crossfade, ReplayGain** and a 10-band equalizer with presets.
- **Continuous playback:** When the queue runs out, similar songs keep the music going.
- **Audio analysis:** Tempo, key, energy and more, computed on your PC.
- **Web radio** with station logos and live titles.

### 🎤 Lyrics
- **Synced lyrics** from your server or [LRCLIB](https://lrclib.net). Click a line to jump there.
- **Radiant Lyrics:** Optional word-by-word karaoke with romanization, by [meowarex](https://github.com/meowarex).

### 🪟 At Home on Windows
- **Media keys, Windows media controls and taskbar buttons.**
- **`velosonic://` links** open songs, albums, artists and playlists in the app.
- **Animated covers**, light and dark mode, and a full-window player.
- **SFW mode:** Grays out explicit songs and won't play them. For offices and other places where your taste is inadmissible.
- **Backup and restore** of your library, servers and settings.

---

## 🌍 23 Languages

English · Deutsch · Русский · 简体中文 · 日本語 · Français · Tiếng Việt · Română · العربية · Nederlands · Español · Italiano · Polski · Čeština · Magyar · Türkçe · Hrvatski · Српски · 한국어 · Português (Brasil) · Português (Portugal) · Ελληνικά · ייִדיש

---

## 🔐 Privacy

No accounts, no analytics, no tracking. Passwords are kept in the Windows Credential Manager, everything else in `%LOCALAPPDATA%\VeloSonicRust`. Uninstalling the app leaves both in place.

Besides your own servers, the app can contact these services:

| Service | What for | What it is sent | Default |
|---|---|---|---|
| GitHub | New versions of the app | Nothing about you or your music | On |
| Artwork API (`ama.trainswift.net`) | Animated covers | Artist, album, title, ISRC | On |
| LRCLIB | Lyrics your server doesn't have | Title, artist, album, length | On |
| Radiant Lyrics | Word-by-word lyrics | Title, artist, ISRC | Off |
| Spotify | Playlist import | The playlist link and your API credentials | Only when you use it |

The full [privacy policy](docs/PRIVACY.md) has the details. Radio stations, their logos and covers linked by your server are loaded from wherever they are hosted. As with any request, each service sees your IP address. All of the above except radio can be switched off in the settings or simply not used.

---

## 🧱 Build It Yourself

You need [Rust](https://rustup.rs) with the MSVC toolchain, the Visual Studio Build Tools and the Windows SDK. The first build downloads the Windows App Runtime.

```sh
cargo run --release
```

Radiant Lyrics needs API credentials of your own in a `secrets.env` file next to this README. You can ask [meowarex](https://github.com/meowarex) for some, he is a really nice guy. Without them everything else works.

```
RL_API_ID=...
RL_API_KEY=...
```

To build the installer:

```powershell
winget install --id JRSoftware.InnoSetup -e --scope user
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

How things work inside, and what is known not to, is described in [docs/ENTWICKLUNG.md](docs/ENTWICKLUNG.md) (in German).

Found a bug? Please [open an issue](https://github.com/iLazlow/VeloSonic-Windows/issues). A log helps: Settings → Debug. The server address and login are blacked out by default, song titles are not.

---

## 🙏 Credits

- **[meowarex](https://github.com/meowarex)** for Radiant Lyrics.
- **[windows-reactor](https://crates.io/crates/windows-reactor)** for WinUI 3 in Rust, and **[Symphonia](https://github.com/pdeljanov/Symphonia)** for decoding.

## 📄 License

[GNU General Public License v3.0](LICENSE). The copy of `windows-reactor` in `vendor/` keeps its own license (MIT or Apache 2.0). The installer includes the licenses of all other libraries as `THIRD-PARTY-LICENSES.txt`.
