# Privacy Policy of VeloSonic for Windows

Last updated: December 27, 2026

VeloSonic is a music player for servers you choose yourself. Its developer, iLazlow, runs no server for it and receives no data from it. There are no accounts, no analytics, no advertising and no tracking.

## What stays on your PC

- Your library, playlists, settings, downloads, covers and lyrics are stored in the data folder of the app.
- Passwords and Spotify API credentials are stored in the Windows Credential Manager.
- Log files are only written if you turn them on under Settings → Debug. They are never sent anywhere by the app.

## What is sent to your own servers

The app signs in to the Navidrome or Subsonic servers you enter, with the user name and password you enter. It loads your library and music from there and sends what you do in the app: for example songs you played, favorites, ratings, playlists, shared links and, if you turn it on, your play queue. What happens with this data is up to whoever runs the server. Use an `https://` address so that the connection is encrypted.

## What is sent to other services

| Service | Purpose | Data | How to turn it off |
|---|---|---|---|
| Artwork API (`ama.trainswift.net` by default) | Animated covers | Artist, album, title and ISRC of songs you play or download | Settings → Appearance. On by default. |
| [LRCLIB](https://lrclib.net) | Lyrics your server does not have | Title, artist, album and length of the song | Settings → Lyrics, choose your server as the source. On by default. |
| Radiant Lyrics (`api.radiant-lyrics.org`) | Word-by-word lyrics | Title, artist and ISRC of the song | Off by default. Settings → Lyrics. |
| Spotify | Playlist import | The playlist link and your own Spotify API credentials | Only used when you import a playlist from Spotify. |
| GitHub | Looking for new versions | Nothing about you or your music | At the bottom of the settings. Not part of the version from the Microsoft Store. |

If you also turn on "AI Synthesize" in the lyrics settings (off by default), Radiant Lyrics may use an AI model on its server to work out when each word is sung.

Web radio stations and their logos are loaded from the addresses entered on your server. Covers and artist pictures may also come from addresses your server names. Links to Last.fm and Spotify only open your browser when you click them.

As with any connection, each of these services sees your IP address and the name of the app (`VeloSonic-Windows`). Their own privacy policies apply. In offline mode the app contacts none of them.

## Deleting your data

Removing a server in the settings deletes its library and password from this PC. Uninstalling the version from the Microsoft Store deletes the data folder. The version from GitHub leaves it at `%LOCALAPPDATA%\VeloSonicRust`, where you can delete it. Passwords of servers you did not remove before stay in the Windows Credential Manager until you delete them there.

## Contact

Questions? Please open an issue at <https://github.com/iLazlow/VeloSonic-Windows/issues>.
