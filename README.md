# VeloSonic für Windows

Rust-Port der VeloSonic-iOS-App (Navidrome/Subsonic-Player) mit nativen WinUI-3-Controls.

## Bauen

Benötigt Rust (MSVC-Toolchain), die Visual-Studio-Build-Tools und das Windows SDK; die
Visual-Studio-IDE ist nicht nötig. Der erste Build lädt die Windows App Runtime herunter.

```sh
cargo run --release     # starten
cargo test              # Tests des Kerns
```

`crates/core/tests/engine.rs` prüft die Audio-Engine mit echten Dateien und ist standardmäßig
abgeschaltet; die Voraussetzungen stehen im Kopf der Datei. Ebenso `live.rs`, das gegen einen
echten Server testet (`VELOSONIC_TEST_LOGIN` zeigt auf eine `.claude-login`). Achtung: der Test
`live_play_queue` überschreibt und leert die gespeicherte Warteschlange dieses Kontos.

Zum Weitergeben reicht die `.exe` allein **nicht**: die DLLs und Ordner neben
`target/release/velosonic.exe` gehören dazu.

## Aufbau

| Pfad | Inhalt |
|---|---|
| `crates/core` | API-Client, lokale Bibliothek (SQLite), Einstellungen, Übersetzungen, Audio-Engine |
| `crates/app` | Oberfläche (`windows-reactor`, Preview, deshalb fest auf 0.101.0) |
| `crates/core/assets/l10n` | die iOS-`Localizable.strings`, plus `windows.*`-Schlüssel |

Daten liegen in `%LOCALAPPDATA%\VeloSonicRust` (getrennt von der alten C#-Version),
Passwörter in der Windows-Anmeldeinformationsverwaltung.
Aus der C#-Version wird **nichts übernommen** (Server, Downloads, Einstellungen): bitte neu
anmelden.
Umgebungsvariablen zum Testen: `VELOSONIC_DATA_DIR`, `VELOSONIC_LANG` (z. B. `de`).

## Stand der Portierung

**Vorhanden:** Login, mehrere Server, Synchronisierung, Start, Künstler, Alben, Songs, Genres,
Radio, Favoriten, Downloads, Playlists (anzeigen, anlegen, löschen, Titel hinzufügen/entfernen),
lokale Suche, Warteschlange, einzeln anklickbare Künstler, Stream-Cache mit einstellbarer Größe
(250 MB bis 10 GB, Vorgabe 500 MB), Vorab-Caching, Anzeige für zwischengespeicherte und
heruntergeladene Titel, Queue-Sync, „Zuletzt abgespielte Playlists“, Laufschrift bei langen Titeln,
Einstellungen nach Kategorien (Server, Wiedergabe, Songtexte, Speicher), Radio mit Senderlogo und Live-Titel,
Taskleisten-Knöpfe in der Fenstervorschau, Shuffle/Repeat, Gapless, ReplayGain, 10-Band-EQ mit Presets,
Lyrics vom Server, Scrobbling, Windows-Medientasten, Offline-Modus, 23 Sprachen (siehe unten).

**Aussehen:** an die C#-Version angelehnt (Suche in der Titelleiste, Banner und großer Player
mit unscharfem Cover).

**Systemeinträge:** Die App legt beim Start `VeloSonic.lnk` im Startmenü und den Registry-Schlüssel
`HKCU\Software\Classes\AppUserModelId\VeloSonic.Rust` an, damit Windows sie in der
Mediensteuerung beim Namen nennt.

**Queue-Sync:** Ist er eingeschaltet, sichert die App die Warteschlange beim Pausieren und höchstens
einmal pro Minute auf dem Server des laufenden Titels. „Synchronisierte Warteschlange neu laden“ auf
der Startseite holt die neueste zurück (pausiert). Von sehr langen Warteschlangen werden 5.000 Titel
rund um den aktuellen gespeichert, weil der Server die Zahl der Parameter begrenzt.

**Offline:** Bibliothek, Downloads, zwischengespeicherte Titel, zuletzt geladene Startseite/Favoriten und schon einmal
geöffnete Playlists sind sichtbar; Änderungen am Server sind gesperrt.

**Gegen einen echten Server geprüft** (Navidrome 0.64.2, ca. 38.000 Titel): Anmelden, Sync
(rund 20 s), Bibliotheksseiten samt Album- und Künstleransicht, Suche, Download, Wiedergabe (FLAC, MP3, M4A, WAV, WMA), Radio, Lyrics,
Windows-Mediensteuerung, Stream-Cache, Vorab-Caching, Queue-Sync, Taskleisten-Knöpfe (über die Fensternachricht); Favorit und eigene Playlist anlegen/ändern/löschen über die API.

**Noch nicht geprüft:** die Rechtsklick-Menüs an Titeln,
Wechsel des Ausgabegeräts, die physischen Medientasten (geprüft ist die Windows-Schnittstelle
dahinter).

**Fehlt noch:**

- Smart Playlists und Playlist-Import (Spotify/CSV)
- Playlists umbenennen, sortieren, Cover hochladen
- Radiant Lyrics (wortgenau) und LRCLIB
- Kontinuierliche Wiedergabe (ähnliche Titel, Mixe), Crossfade, Queue-Verlauf
- Teilen/Share-Links, Server-Scan, mehrere Adressen je Server
- Audio-Analyse (BPM/Tonart), animierte Cover, Server-Badges, SFW-Modus, Sterne-Bewertung
- Datenbank-Backup, Debug-Ansicht, Erscheinungsbild-Einstellungen
- Eigene EQ-Presets, Download-Qualität, Aufräumen verwaister Dateien
- Scrobbles im Offline-Modus zwischenspeichern
- RTL-Spiegelung für Arabisch und Jiddisch, lokalisierte Namen der EQ-Presets
- Installer

**Nicht relevant unter Windows:** Apple Watch, Widgets, Live Activities, SharePlay, Haptik.

**Bekannte Grenzen:** Opus und andere nicht dekodierbare Formate lässt der Server nach MP3
wandeln, auch bei Downloads.
Weites Vorspulen wartet, bis der Download die Stelle erreicht hat (keine HTTP-Range-Anfragen);
bei einem 78-Minuten-MP3 waren das etwa 15 s für den Sprung auf 70 %.
Der erste Sync und das Laden der Bibliotheksansichten sind nicht inkrementell.
