# VeloSonic für Windows — Entwicklung

Wie die App gebaut ist, wie sie sich im Einzelnen verhält und was geprüft ist. Für Nutzer gibt es die [README](../README.md).

Rust-Port der VeloSonic-iOS-App (Navidrome/Subsonic-Player) mit nativen WinUI-3-Controls.

## Bauen

Benötigt Rust (MSVC-Toolchain), die Visual-Studio-Build-Tools und das Windows SDK; die
Visual-Studio-IDE ist nicht nötig. Der erste Build lädt die Windows App Runtime herunter.

```sh
cargo run --release     # starten
cargo test              # Tests des Kerns
```

Für Radiant Lyrics braucht der Build eine `secrets.env` im Projektordner (nicht im Git), oder
dieselben Namen als Umgebungsvariablen:

```
RL_API_ID=...
RL_API_KEY=...
```

Ohne sie baut die App trotzdem, Radiant Lyrics liefert dann nichts.

`crates/core/tests/engine.rs` prüft die Audio-Engine mit echten Dateien und ist standardmäßig
abgeschaltet; die Voraussetzungen stehen im Kopf der Datei. Ebenso `live.rs`, das gegen einen
echten Server testet (`VELOSONIC_TEST_LOGIN` zeigt auf eine `.claude-login`). Achtung: der Test
`live_play_queue` überschreibt und leert die gespeicherte Warteschlange dieses Kontos.

Zum Weitergeben reicht die `.exe` allein **nicht**: die DLLs und Ordner daneben gehören dazu.
Dafür gibt es den Installer.

## Installer

```powershell
winget install --id JRSoftware.InnoSetup -e --scope user   # einmalig
powershell -ExecutionPolicy Bypass -File installer\build.ps1
```

Ergebnis: `target/installer/VeloSonic-<Version>.exe` (Version aus `crates/app/Cargo.toml`).

- Installiert ohne Admin-Rechte nach `%LOCALAPPDATA%\Programs\VeloSonic`, ab Windows 10 1809, nur x64.
- Eine neue Version einfach darüber installieren, oder aus der App heraus (siehe unten).
- Die Deinstallation entfernt Programm und Verknüpfung. Einstellungen, Downloads und Anmeldung
  bleiben erhalten.
- Der Installer ist **nicht signiert**: auf fremden PCs warnt SmartScreen wahrscheinlich.
- Der Radiant-API-Schlüssel aus `secrets.env` steckt in der `.exe` und lässt sich dort auslesen.
- `build.ps1 -Test` baut eine getrennte Testvariante, die eine vorhandene Installation nicht anfasst.
- Das Icon erzeugt `installer/make-icon.ps1` aus dem Logo der iOS-App.

## Updates

Beim Start und danach einmal am Tag fragt die App bei GitHub nach dem neuesten Release dieses Repos.
Gibt es eine neuere Version, erscheint oben ein Hinweis; auf Wunsch lädt sie den Installer, prüft dessen
SHA-256-Prüfsumme, installiert und startet neu. Abschalten und von Hand suchen: ganz unten in den
Einstellungen. Im Offline-Modus fragt sie nicht. Das funktioniert nur, solange das Repo öffentlich ist.
Wie ein Release entsteht, steht in der [CLAUDE.md](../CLAUDE.md).

Durchgespielt mit einem nachgestellten Server: Hinweis, falsche Prüfsumme (wird abgelehnt und gelöscht), Laden,
Installieren und Neustart samt gemerkter Stelle im Song. Noch nicht mit einem echten Release auf GitHub.

Zum Ausprobieren nimmt ein Debug-Build mit `VELOSONIC_UPDATE_URL` einen eigenen Server.

## Microsoft Store

```powershell
powershell -ExecutionPolicy Bypass -File installer\store\build.ps1          # target\store\VeloSonic-<Version>.msix
powershell -ExecutionPolicy Bypass -File installer\store\build.ps1 -Test    # eigene Identität, zum Ausprobieren
Add-AppxPackage -Register target\store\app\AppxManifest.xml                # installiert die Testvariante (Entwicklermodus)
Get-AppxPackage VeloSonicStoreTest | Remove-AppxPackage                     # und entfernt sie samt Daten
```

- Das Paket ist nicht signiert, das macht der Store. Es braucht das Windows SDK (`makeappx`, `makepri`).
- Name und Herausgeber stehen in `installer/store/identity.json` (aus dem Partner Center, nicht geheim).
- Der Store verlangt eine erste Zahl über 0, deshalb wird aus 0.22.0 die Paketversion 1.22.0.0 und aus 1.0.0 später 2.0.0.0. Die App zeigt weiter 0.22.0.
- Die App erkennt am Paket, dass sie aus dem Store kommt (`paths::package`): Updates macht dann der Store, die eigene Prüfung fehlt.
  Daten liegen in `%LOCALAPPDATA%\Packages\iLazlow.VeloSonic_acg4apdsd592t\LocalState` und verschwinden beim Deinstallieren, Passwörter getrennt von der anderen Version.
- Store- und Setup-Version stehen nebeneinander und teilen nichts. Der Umzug geht über ein Backup; Passwörter und Downloads kommen dabei nicht mit.
- Als Testpaket geprüft: Start, Anmelden, Sync, Wiedergabe, Name in der Mediensteuerung, `velosonic://`-Links (App läuft und App ist zu), Weiterhören, Speicherort.
  Noch nicht geprüft: das Windows App Certification Kit und eine Installation aus dem Store.

## Aufbau

| Pfad | Inhalt |
|---|---|
| `crates/core` | API-Client, lokale Bibliothek (SQLite), Einstellungen, Übersetzungen, Audio-Engine |
| `crates/app` | Oberfläche (`windows-reactor`, Preview, deshalb fest auf 0.101.0) |
| `vendor/windows-reactor` | `windows-reactor` 0.101.0 mit wenigen eigenen Zeilen für die Spiegelung (Aufruf von `set_right_to_left`) |
| `crates/core/assets/l10n` | die iOS-`Localizable.strings`, plus `windows.*`-Schlüssel |

Daten liegen in `%LOCALAPPDATA%\VeloSonicRust` (getrennt von der alten C#-Version),
Passwörter in der Windows-Anmeldeinformationsverwaltung.
Aus der C#-Version wird **nichts übernommen** (Server, Downloads, Einstellungen): bitte neu
anmelden.
Umgebungsvariablen zum Testen: `VELOSONIC_DATA_DIR`, `VELOSONIC_LANG` (z. B. `de`).

## Stand der Portierung

**Vorhanden:** Login, mehrere Server, Synchronisierung, Start, Künstler, Alben, Songs, Genres,
Radio, Favoriten, Downloads, Playlists (anzeigen, anlegen, löschen, Titel hinzufügen/entfernen),
Smart Playlists, Playlist-Import aus Exportify-CSV und Spotify, öffentliche Links zum Teilen,
Server bearbeiten und scannen,
Suche, Warteschlange, einzeln anklickbare Künstler, Stream-Cache mit einstellbarer Größe
(250 MB bis 10 GB, Vorgabe 500 MB), Vorab-Caching, Anzeige für zwischengespeicherte und
heruntergeladene Titel, Queue-Sync, „Zuletzt abgespielte Playlists“, Laufschrift bei langen Titeln,
Einstellungen nach Kategorien (Server, Wiedergabe, Songtexte, Speicher, API), Radio mit Senderlogo und Live-Titel,
Taskleisten-Knöpfe in der Fenstervorschau, Shuffle/Repeat, Gapless, ReplayGain, 10-Band-EQ mit Presets,
Lyrics vom Server, aus LRCLIB und von Radiant Lyrics (Wort für Wort), Scrobbling (offline gehörte Titel werden nachgereicht), kontinuierliche
Wiedergabe, Crossfade, Windows-Medientasten, Offline-Modus, 23 Sprachen (siehe unten).

**Aussehen:** an die C#-Version angelehnt (Suche in der Titelleiste, Banner und großer Player
mit unscharfem Cover).

**Systemeinträge:** Die App legt beim Start `VeloSonic.lnk` im Startmenü und den Registry-Schlüssel
`HKCU\Software\Classes\AppUserModelId\VeloSonic.Rust` an, damit Windows sie in der
Mediensteuerung beim Namen nennt.

**Playlists:** Eigene Playlists lassen sich umbenennen, öffentlich schalten und mit einem Coverbild
versehen (das Cover geht über die Navidrome-API). Die Sortierung nach Titel oder Länge gilt nur für
die Ansicht; auf dem Server bleibt die Reihenfolge. Ein neues Cover zeigt die App sofort, auch wenn der Server es noch nicht ausliefert.
Ganz vorne stehen die **Lieblingssongs**: alle favorisierten Titel wie eine Playlist, nach Datum, Titel, Künstler oder Länge sortierbar.
Die Übersicht zeigt sie als Liste (getrennt nach eigenen und geteilten, bei mehreren Servern auch nach Server) oder als Raster und lässt sich
nach Name, Erstellungsdatum, letzter Änderung, Dauer oder Anzahl der Songs sortieren; dasselbe Feld noch einmal gewählt dreht die Richtung um.
Filtern lässt sie sich nach Namen, Besitzer und „Heruntergeladen“. Das findet nur Playlists, die auf diesem PC schon einmal geöffnet oder heruntergeladen wurden,
denn erst dann kennt die App ihre Titel. Ansicht, Sortierung und Filter bleiben gespeichert.
Angeheftete Playlists stehen in jeder Sortierung vorne. Das Anheften gilt für diesen PC und ist im Backup enthalten.

**Suche:** Kurz nach dem Tippen erscheinen Treffer aus der eigenen Bibliothek, dann die der Server in deren Reihenfolge. Antwortet
ein Server nicht oder ist der Offline-Modus an, bleiben die eigenen. „Top-Treffer“ zeigt das Beste von allem, daneben gibt es Künstler, Alben, Songs und
Radio einzeln. Ein gefundenes Album, das noch nicht synchronisiert ist, holt die App beim Öffnen. Die letzten zehn Suchen stehen auf der leeren Suchseite;
gemerkt wird eine mit der Eingabetaste oder sobald ein Treffer geöffnet oder abgespielt wird. Anders als auf iOS spielt ein Song die ganze Trefferliste weiter.

**Rechtsklick-Menüs:** Titel, Alben und Playlists lassen sich darüber abspielen, einreihen, herunterladen und teilen. Bei Titeln startet
„Instant Mix“ den Titel und spielt danach ähnliche weiter; bei Playlists gibt es Anheften, Bearbeiten und Löschen.

**Smart Playlists** (nur Navidrome): Playlists → „Smart Playlist“, oder „Bearbeiten“ bei einer eigenen.
Regeln, die der Editor nicht darstellen kann (etwa verschachtelte Gruppen), zeigt er als Text an und
speichert sie unverändert mit; die iOS-App verwirft sie.

**Playlist-Import:** Aus einer CSV-Datei von [Exportify](https://exportify.net) oder über einen
Spotify-Link. Gesucht wird in der synchronisierten Bibliothek des Zielservers: gleicher Titel (Zusätze wie
„Remastered“ oder „feat.“ zählen nicht) und gleicher Künstler; ohne passenden Künstler nur bei gleichem
Titel und gleicher Länge (±3 s). Vor dem Import zeigt die Liste zu jedem Titel, was gefunden wurde. Gibt es
schon eine eigene Playlist mit dem Namen, wird ihr **Inhalt ersetzt**, die ID bleibt.
Der Spotify-Weg braucht eine Client-ID und ein Client-Secret (Einstellungen → API, abgelegt in der
Windows-Anmeldeinformationsverwaltung) und nutzt die seit 2026 gültige Adresse `/playlists/{id}/items`.
Laut Spotify muss der Besitzer der dafür angelegten App Premium haben. Ob Spotify damit ohne Benutzer-Login fremde Playlists herausgibt, ist nicht dokumentiert.

**Teilen:** Songs (Rechtsklick), Alben, Künstler und Playlists bekommen einen öffentlichen Link, mit
Beschreibung, Ablaufdatum und auf Wunsch Downloads. Bei „Nie“ entscheidet der Server; Navidrome setzt
normalerweise ein Jahr, das tatsächliche Datum steht neben dem fertigen Link. Alle Links liegen unter
Einstellungen → Server → Freigaben verwalten. Stattdessen lässt sich im selben Dialog ein **App-Link** wählen
(`velosonic://server/album/…`, auch offline), der auf dem iPhone und unter Windows VeloSonic öffnet; die App merkt sich die Wahl.
Anders als iOS legt sie dafür keine öffentliche Freigabe an. Auch die Lieblingssongs haben einen App-Link.

**App-Links öffnen:** Das Setup meldet `velosonic://` für den Benutzer an. Läuft die App schon, kommt sie nach vorn, statt ein zweites Mal
zu starten; das gilt auch beim Start ohne Link. Ein Song-Link spielt den Song, die anderen öffnen die Seite. Kennt die App den Server aus dem Link nicht, sucht sie
bei den eigenen; findet sich nichts, sagt sie das.

**Server-Seite:** Das Info-Symbol in der Serverliste zeigt Verbindung, Version und den lokalen Bestand. Dort
lassen sich Name, Adresse und Konto ändern; Bibliothek, Downloads und Playlists bleiben, solange es
derselbe Server ist. Admins sehen außerdem den Bibliotheksscan und was gerade gehört wird.

**Queue-Sync:** Ist er eingeschaltet, sichert die App die Warteschlange beim Pausieren und höchstens
einmal pro Minute auf dem Server des laufenden Titels. „Synchronisierte Warteschlange neu laden“ auf
der Startseite holt die neueste zurück (pausiert). Von sehr langen Warteschlangen werden 5.000 Titel
rund um den aktuellen gespeichert, weil der Server die Zahl der Parameter begrenzt.

**Vorspulen:** Beim Sprung in einen noch ladenden Titel holt die App zuerst die nötige Stelle per
HTTP-Range und füllt die Lücken danach auf; erst dann landet der Titel im Cache. Gemessen am echten
Server: jeweils rund 1 s bei einem 78-Minuten-MP3 (vorher 14 s), einer Stunde FLAC, WAV und M4A.
MP3s mit konstanter Bitrate werden berechnet (Abweichung unter 0,05 s).

**Warteschlangen-Verlauf:** Die letzten zehn ersetzten oder geleerten Warteschlangen lassen sich über
das Uhr-Symbol in „Als Nächstes“ zurückholen, mit dem Titel, der zuletzt lief. Gespeichert werden nur
die IDs; Titel, die nicht mehr in der Bibliothek sind, fehlen dann.

**Bewertung:** Ein bis fünf Sterne im großen Player (Einstellungen → Wiedergabe, Vorgabe: aus) und im Menü jedes Titels. Ein Klick
auf den letzten gefüllten Stern entfernt sie. Offline gesperrt, wie Favoriten.

**SFW-Modus:** Explizite Titel sind ausgegraut und kommen weder beim Abspielen noch über „Als Nächstes“,
die kontinuierliche Wiedergabe oder den Warteschlangen-Verlauf in die Warteschlange. Was beim
Einschalten schon darin steht oder von einem anderen Gerät übernommen wird, bleibt wie auf iOS.

**Arabisch und Jiddisch:** Die Oberfläche ist gespiegelt, Cover und gezeichnete Lyrics nicht.

**Equalizer:** Eigene Voreinstellungen lassen sich speichern und löschen; derselbe Name überschreibt.
Anders als auf iOS sind die eingebauten nicht änderbar.

**Transkodierung:** Fürs Streamen (Einstellungen → Wiedergabe) und für Downloads (Einstellungen → Speicher) getrennt: aus, MP3, AAC, M4A oder ein
eigenes Format, dazu eine Bitrate aus der Liste oder eine eigene. Umwandeln muss der Server; kennt er das Format nicht oder lässt es sich nicht abspielen,
holt der Player MP3. Formate, die der Player nicht beherrscht (etwa Opus), nimmt die App nicht an. Beim Streamen lassen sich auf Wunsch nur
verlustfreie Dateien umwandeln. Eine neue Download-Qualität gilt für neue Downloads, vorhandene bleiben, wie sie sind.

**Scrobbeln:** Ein Titel zählt als gehört, sobald der eingestellte Anteil gespielt ist (Vorgabe 20 % wie auf iOS), spätestens nach vier Minuten.

**Kontinuierliche Wiedergabe:** Läuft der letzte Titel der Warteschlange, werden weitere angehängt:
ähnliche Songs (nach Klang vom Server, sonst aus der Audioanalyse, sonst die Vorschläge des Servers), Künstler-, Genre- oder globaler Mix. Offline kommen nur
heruntergeladene oder zwischengespeicherte Titel in Frage. Bei Wiederholen und Radio passiert nichts.

**Crossfade:** 1 bis 15 Sekunden, nur wenn beide Titel vollständig vorliegen; sonst wird lückenlos
angeschlossen.

**Lyrics:** Ist Radiant Lyrics eingeschaltet (Vorgabe: aus), wird es zuerst gefragt; dorthin gehen
Titel, erster Künstler und ISRC. Sonst gilt die eingestellte Quelle: Server, LRCLIB oder
„Automatisch“ (erst Server, dann LRCLIB; dorthin gehen Titel, Künstler, Album und Länge).
Wortgenaue Texte werden gespeichert und stehen auch offline bereit. Liefert Radiant Lyrics nur Text
ohne Zeitmarken, zählt eine synchrone Fassung vom Server oder von LRCLIB mehr. Server mit
OpenSubsonic-Lyrics in Version 2 können Wort-Timing liefern (nur per Test geprüft, der Testserver hat
keines). Rechts-nach-links-Zeilen sollen sich von rechts füllen (noch nicht mit einem Titel geprüft),
Begleitstimmen werden weggelassen.

**Songtext-Sync:** Unter Einstellungen → Songtexte holt die App die Songtexte aller Titel vom Server und speichert sie, auf Wunsch (Vorgabe: aus) nach jeder
Synchronisierung. Geprüfte Titel überspringt sie beim nächsten Mal, auch nach einem Neustart. Die gespeicherten Texte erscheinen offline oder wenn sonst
keine Quelle etwas findet (Pille „Lokal“).

Die Ansicht folgt der iOS-App: Pillen für Quelle und Modus (bei Radiant Lyrics mit Glanz), Zeilen
werden mit Abstand zur gesungenen kleiner, blasser und unscharf, dazu Funken an der Füllkante
(abschaltbar). Mausrad, Touchpad und Touch scrollen; beim nächsten Zeilenwechsel nach 3 Sekunden
folgt sie wieder dem Song. Ein Klick auf ein Wort oder eine Zeile springt dorthin. Sie wird mit
Direct2D auf Flächen des XAML-Compositors gezeichnet (`ui/lyrics_paint.rs`, `composition.rs`), eine
unsichtbare `ScrollView` darüber nimmt die Eingaben an. Ein `SwapChainPanel` ginge nicht, weil
WinUI 3 dafür den Hintergrund ausstanzt. Neu gezeichnet wird nur, was sich ändert; dem Bildtakt
folgt die Ansicht nur, solange sich etwas bewegt.

**Backup:** Einstellungen → Backup & Wiederherstellen schreibt Bibliothek, Server, Einstellungen, Warteschlange,
Verlauf, Audioanalyse, Romaji-Namen, synchronisierte Songtexte, gespeicherte Radiant-Lyrics, geöffnete Playlists und die Liste der heruntergeladenen Playlists in eine Datei; auf einem neuen PC lässt sie sich schon auf der Anmeldeseite einlesen. **Passwörter, Spotify-Zugangsdaten,
heruntergeladene Musik, Covers, Protokolle und noch nicht gemeldete Scrobbles sind nicht enthalten.** Der Import ersetzt die Bibliothek; Downloads auf diesem PC bleiben bei
Servern erhalten, die auch im Backup stehen (gleiche Adresse, gleicher Benutzer). Server ohne hier gespeichertes Passwort bekommen es
über „Passwort eingeben“ in der Serverliste. Downloads von Servern, die im Backup fehlen, gelten danach als verwaist; das Aufräumen löscht sie. Backups der iOS-App lassen sich nicht einlesen.

**Audioanalyse:** Einstellungen → Audioanalyse berechnet auf diesem PC Tempo, Tonart, Energie, Lautstärke, Tanzbarkeit und
Akustik; gestartet wird sie nur von Hand. Von heruntergeladenen und zwischengespeicherten Titeln werden 30 Sekunden gelesen, von
allen anderen holt die App etwa 280 KB als MP3 (15 Sekunden) vom Server, der sie dafür umwandeln muss. Bei großen Bibliotheken
dauert das Stunden; nach dem Stoppen geht es später dort weiter. Tempo und Tonart stehen in den Song-Infos des großen Players.
Sind mindestens 20 Titel eines Servers analysiert, bestimmen die Werte auch „Ähnliche Musik“ und die kontinuierliche Wiedergabe.
Geprüft an 20 bekannten Songs (Vergleichswerte aus dem Gedächtnis, nicht nachgeschlagen): Das Tempo stimmte 17-mal, dreimal war es
halb oder doppelt so hoch. Die Tonart stimmte bei 8 der 14 Songs, an denen das Verfahren ausgewählt wurde, und bei 5 von 6 weiteren.
Die Verfahren weichen dafür von der iOS-App ab. Stil, Instrumente, Gesang und Sprache
fehlen, weil iOS dafür Modelle von Apple benutzt.

**Debug:** Einstellungen → Debug schreibt auf Wunsch (Vorgabe: aus) ein Protokoll je Sitzung nach `%LOCALAPPDATA%\VeloSonicRust\logs`:
Anfragen mit Status und Dauer, Fehlermeldungen des Servers und der App, Titelwechsel, Sync, Downloads, Audioanalyse und Abstürze.
Serveradresse und Zugangsdaten sind darin geschwärzt, solange man das nicht abschaltet; Kopfzeilen und Inhalte von Anfragen werden nie
geschrieben. Songtitel und die Adressen anderer Dienste stehen offen darin. Neueste Einträge stehen oben. Alte Protokolle löscht nur „Alle Protokolle löschen“.

**Datenbank-Viewer:** Einstellungen → Backup & Wiederherstellen → Datenbank-Viewer zeigt alle Tabellen (mit Suche) und Zeilen. Nach einer Warnung lassen
sich die Werte einer Zeile ändern. Die App lehnt ab, was sie danach nicht mehr lesen könnte (falsche Art von Wert, ungültiges JSON, andere Server-Nummer).
Eine vollständige Neusynchronisierung überschreibt Änderungen an der Bibliothek wieder, eine gewöhnliche nur die an Künstlern, Alben und den Titeln geänderter Alben.

**Synchronisierung:** Beim Start, stündlich und über „Neu synchronisieren“ holt die App nur die Listen der Künstler und Alben und lädt die Titel
neuer oder geänderter Alben. Das geschieht im Hintergrund; eine Anzeige kommt nur auf Knopfdruck oder ab 500 Titeln. Was der Server an einem Titel ändert,
ohne dass sich sein Album ändert (Bewertungen von anderen Geräten, ein korrigierter Titelname), bringt erst
„Vollständige Neusynchronisierung“ unter Einstellungen → Server verwalten.

**Anmeldung:** Schlägt sie fehl, zeigt „Debug-Protokoll anzeigen“ den Ablauf: Adresse, HTTP-Status und den Anfang der Antwort, ohne Passwort.

**Song-Infos:** Rechtsklick auf einen Titel oder der Knopf im großen Player zeigt alle Angaben des Servers und die lokale Datei. Offline
steht dort nur, was die Bibliothek kennt.

**Künstlerseite:** Top-Titel (vom Server; hat er keine, die auf diesem Konto meistgespielten), Alben mit Filter Alben/Singles (nur wenn der Server die Art der
Veröffentlichung kennt), „Erscheint auch in“, Biografie, ähnliche Künstler und Links zu Last.fm und Spotify. Der Download-Knopf lädt die eigenen Alben des
Künstlers; sind alle hier, entfernt er sie nach einer Rückfrage wieder. Was heruntergeladene Playlists oder Lieblingssongs brauchen, bleibt.

**Albumseite:** Unter den Titeln stehen weitere Alben des Künstlers und zufällige Vorschläge. Die Album-Infos zeigen alle Angaben des Servers. Offline
fehlen Vorschläge, Biografie und ähnliche Künstler.

**Heruntergeladene Playlists:** Wird eine Playlist über ihren Download-Knopf geladen oder liegen alle ihre Titel schon hier (das erkennt die App nur bei Playlists, die schon einmal geöffnet waren), bleibt sie vollständig:
Fehlende und neu hinzugekommene Titel lädt die App von selbst nach: beim App-Start, sobald der Server die Playlist als geändert meldet, beim Öffnen der Playlist und nach dem Hinzufügen
in der App. Von Hand geht es unter Einstellungen → Speicher.
Dasselbe gilt für **Alben**, deren Titel alle heruntergeladen sind: Was eine Synchronisierung neu findet, wird nachgeladen. Bleibt die App offen, fragt sie stündlich nach.
Auch die **Lieblingssongs** bleiben vollständig, sobald sie einmal über ihren Download-Knopf geladen wurden: Neue Favoriten kommen von selbst dazu, auch solche von anderen Geräten.
Waren beim ersten Start von 0.16.0 schon alle hier, gilt das ohne weiteren Klick.
Ein entfernter Favorit bleibt heruntergeladen. Es zählen nur die Server, die in der Liste gerade angezeigt werden.
Wer einen Titel vom PC löscht oder Downloads abbricht, nimmt dessen Alben und Playlists davon aus, bis sie wieder vollständig hier sind, und die Lieblingssongs dieses Servers, bis ihr Download-Knopf wieder gedrückt wird.
Wer einen Titel daraus vom PC entfernt oder alle Downloads löscht, beendet das. Ein Backup bringt seine Liste mit: Nach dem Einlesen lädt die App die Titel dieser Playlists nach, die hier fehlen.

**Download-Warteschlange:** Die Karte auf der Startseite zeigt den Fortschritt und die geschätzte Restzeit. Ein Klick darauf (oder der Knopf unter
„Downloads“) öffnet die Liste mit laufendem, wartenden, fehlgeschlagenen und fertigen Titeln; Fehlgeschlagene lassen sich erneut versuchen.
Beim Abbrechen lädt die App die betroffenen Playlists auch später nicht von selbst nach. Nach einem Neustart ist die Liste leer.

**Aufräumen:** Einstellungen → Speicher → Verwaiste Dateien bereinigen löscht Dateien, die zu keinem Download und keinem
eingerichteten Server gehören, sowie Reste abgebrochener Downloads. Dateien der letzten zehn Minuten bleiben liegen.

**Darstellung:** Einstellungen → Darstellung, mit denselben Voreinstellungen wie auf iOS (animierte Cover und
Artwork-API an; Sternebewertung, Romaji und animiertes Album-Grid aus).

**Animierte Cover:** Album- und Playlist-Seite, Player und Radio zeigen sie, Album-Kacheln nur auf Wunsch. Quellen sind
animierte WebP-Cover vom Server und Videos der Artwork-API; in den Kacheln bewegen sich wie auf iOS
nur die vom Server. Verdeckt der Player eine Seite, ruhen deren Cover. Ein animiertes WebP wandelt die App einmalig
in ein kleines MP4 um (einige Sekunden im Hintergrund), weil das Abspielen dann deutlich weniger CPU braucht.
Media Foundation dekodiert, gezeichnet wird über dem stehenden Cover; minimiert ruht beides.
Die Dateien liegen im Artwork-Cache.

**Artwork-API:** Bei jedem Album, von dem ein Titel länger als zwei Sekunden läuft oder heruntergeladen wird, fragt die App
einmal einen **fremden Dienst** (voreingestellt `ama.trainswift.net`) und schickt ihm Künstler, Album, Titel und ISRC. Alben ohne
Treffer werden 14 Tage lang nicht erneut angefragt. Abschalten oder eine andere Adresse eintragen: Einstellungen → Darstellung.

**Romaji:** Namen aus den Navidrome-Tags `ROMAJI_TITLE`, `ROMAJI_ARTIST` und `ROMAJI_ALBUM`, geladen beim Einschalten und bei
jedem Sync. Nur die Anzeige ändert sich; die Suche findet beide Schreibweisen, Scrobbles, Lyrics, Freigaben und die
Windows-Mediensteuerung behalten die Originalnamen. Bei mehreren Künstlern wird nur ersetzt, wessen Name eindeutig zuzuordnen ist.

**Server-Badges:** Ab zwei Servern steht der Servername an Alben, Künstlern, Playlists, Radiosendern und Freigaben.

**Cover:** Die App lädt nur Cover, die gerade angezeigt werden, und behält sie auf der Platte. Beim ersten Anzeigen dauert es
einen Moment, weil der Server sie erst verkleinern muss.

**Kennung:** Alle Anfragen tragen den User-Agent `VeloSonic-Windows`, damit sie in Server-Protokollen zu erkennen sind.

**Weiterhören:** Nach einem Neustart steht der letzte Titel pausiert an der Stelle, an der die App geschlossen wurde; Abspielen setzt dort fort.

**Playlists ergänzen:** Ist der Server nicht erreichbar oder der Offline-Modus an, merkt sich die App die Titel, zeigt sie schon in der
Playlist und trägt sie nach, sobald der Server wieder antwortet, spätestens alle fünf Minuten. Was schon in der Playlist steht, wird dabei
nicht noch einmal hinzugefügt. Entfernen geht nur mit Verbindung. Playlists und Lieblingssongs haben ein Suchfeld für Titel und Künstler;
ein Treffer spielt innerhalb der ganzen Liste.

**Verbindung:** Kommt keine Verbindung zustande, versucht die App es sofort ein zweites Mal. Adressen, zu denen es von diesem PC
keinen Weg gibt (meist IPv6), lässt sie aus. Danach heißt es „Der Server antwortet nicht“ oder „Kein Netzwerk“; der genaue Fehler steht im Protokoll.

**Offline:** Bibliothek, Downloads, zwischengespeicherte Titel, zuletzt geladene Startseite/Favoriten und schon einmal
geöffnete Playlists sind sichtbar; Änderungen am Server sind gesperrt.

**Gegen einen echten Server geprüft** (Navidrome 0.64.2 und 0.66.0, ca. 38.000 Titel): Anmelden, Sync
(rund 20 s), Bibliotheksseiten samt Album- und Künstleransicht, Suche, Download, Wiedergabe (FLAC, MP3, M4A, WAV, WMA), Radio, Lyrics,
Windows-Mediensteuerung, Stream-Cache, Vorab-Caching, Queue-Sync, nachgereichte Scrobbles, kontinuierliche Wiedergabe (ähnliche Songs),
Crossfade, Taskleisten-Knöpfe (über die Fensternachricht); Favorit und eigene Playlist anlegen/ändern/löschen über die API;
Playlist umbenennen, Cover hochladen, sortieren und Titel daraus entfernen in der App;
Bewertung über die API; Smart Playlist anlegen/ändern/löschen und CSV-Import mit 450 Titeln samt Ersetzen (über den Kern); Freigaben anlegen und löschen (über den Kern); Downloads in allen Qualitäten (abspielen und springen);
Radiant Lyrics (auch offline aus dem Speicher) und LRCLIB.
Auf dem Bildschirm durchgesehen: Debug-Seiten, Datenbank-Viewer, Audioanalyse (kurzer Lauf mit 28 Songs), Song-Infos,
Prüfung heruntergeladener Playlists und Aufräumen (beide ohne Funde), Server-Seite, Warteschlangen-Verlauf (Liste), Sterne im Player;
Covers mit Navidrome 0.66.0, ein animiertes Cover des Webdienstes, die gefüllte Lyrics-Liste, Export eines Backups und Import
in eine leere App ohne Passwort samt Nachladen der heruntergeladenen Playlist;
Tabellensuche und Ändern von Werten im Datenbank-Viewer, das Protokoll auf der Anmeldeseite, „Passwort eingeben“;
Freigaben (leer), Smart Playlist, Import und Speichern einer EQ-Voreinstellung nur geöffnet, nicht ausgeführt.

**Noch nicht geprüft:** die Sperre beim Ändern von Datenbankwerten während einer Synchronisierung,
animierte Cover, die vom eigenen Server kommen, auf dem Bildschirm (geprüft sind Umwandeln und Dekodieren),
ein langer Lauf der Audioanalyse, Prüfung und Aufräumen mit echten Funden in der App,
in der gespiegelten Oberfläche die Rechtsklick-Menüs und Klicks in die Lyrics,
Server-Badges und Romaji auf dem Bildschirm (geprüft ist das Abrufen der Romaji-Namen),
der Spotify-Import mit echten Zugangsdaten (nur gegen nachgestellte Antworten),
der Server-Scan und die Admin-Ansicht (das Testkonto ist kein Admin),
die Namenseingabe beim Anlegen von Smart Playlists und EQ-Voreinstellungen (geprüft sind Ändern, Auswählen und Löschen), Bewerten über die Oberfläche,
das sofort gezeigte Playlist-Cover, das Anklicken eines App-Links in Browser oder Chat (geprüft ist der Start mit einem Link),
Wechsel des Ausgabegeräts, die physischen Medientasten (geprüft ist die Windows-Schnittstelle
dahinter).

**Nicht relevant unter Windows:** Apple Watch, Widgets, Live Activities, SharePlay, Haptik.

**Bekannte Grenzen:** Opus und andere nicht dekodierbare Formate lässt der Server nach MP3
wandeln, auch bei Downloads.
MP3s mit wechselnder Bitrate warten beim weiten Vorspulen, bis der Download die Stelle erreicht hat,
weil sich ihre Zeit nicht aus der Dateiposition ergibt. Dasselbe gilt für frisch umgewandelte Titel und
für Server ohne HTTP-Range.
Der erste Sync und das Laden der Bibliotheksansichten sind nicht inkrementell.
