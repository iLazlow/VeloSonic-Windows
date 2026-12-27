# VeloSonic für Windows — Hinweise für Claude

Rust-Port der iOS-App. Aufbau, Bauen, Verhalten und bekannte Grenzen stehen in [docs/ENTWICKLUNG.md](docs/ENTWICKLUNG.md).
Standardwerte und Verhalten richten sich nach der iOS-App.

- Die [README](README.md) ist für die Öffentlichkeit: Englisch, kurz, aus Sicht der Nutzer. Neue Funktionen kommen dort nur
  als Stichpunkt hinein. Fragt die App einen neuen fremden Dienst an, gehört er in die Tabelle unter „Privacy“ und in `docs/PRIVACY.md` (mit neuem Datum).
- Einzelheiten, Prüfstand und Eigenheiten kommen nach `docs/ENTWICKLUNG.md`.
- Lizenz: GPL-3.0 wie bei der iOS-App. Neue Abhängigkeiten müssen dazu passen.

## Vor jedem Commit

```sh
cargo fmt -p velosonic -p velosonic-core    # nicht --all: vendor/ bleibt unverändert
cargo clippy --all-targets
cargo test --workspace --lib --bins
```

- `secrets.env` und `.claude-login` dürfen nie in einen Commit, auch nicht ihre Werte in Code, Tests,
  README oder Release-Text. Das Repo ist für die Öffentlichkeit gedacht. `git diff --cached` vor dem Commit durchsehen.
- Keine echten Serveradressen oder Zugangsdaten in Beispielen, sondern `music.example.com`.

## Texte

Die App hat 23 Sprachen in `crates/core/assets/l10n/*.strings`. Jeder neue, geänderte oder entfernte
Schlüssel kommt in **alle** Dateien, übersetzt. Schlüssel nur für Windows beginnen mit `windows.`.
Platzhalter (`%@`, `%d`, `%lld`) bleiben gleich und in derselben Reihenfolge. Diese Prüfung darf nichts ausgeben:

```bash
cd crates/core/assets/l10n
for f in *.strings; do
  diff <(grep -oE '^"[^"]+"' en.strings | sort) <(grep -oE '^"[^"]+"' $f | sort) >/dev/null || echo "$f weicht ab"
done
```

## Release

Die App fragt `releases/latest` dieses Repos ab und installiert von dort. Ein Release ist für alle
sichtbar und wird installierten Apps sofort angeboten: nur veröffentlichen, wenn der Nutzer es ausdrücklich will.

1. `version` in `crates/app/Cargo.toml` erhöhen (immer drei Zahlen, z. B. `0.23.0`), README und `docs/ENTWICKLUNG.md` anpassen.
2. Die Prüfungen oben ausführen, committen, nach `main` pushen.
3. Der Arbeitsordner muss sauber sein und `secrets.env` vorhanden, sonst fehlt Radiant Lyrics. Dann den Installer bauen:
   ```powershell
   powershell -ExecutionPolicy Bypass -File installer\build.ps1
   ```
4. Den Installer aus `target\installer` einmal über eine vorhandene Version installieren und starten.
5. Release anlegen (GitHub CLI: `winget install --id GitHub.cli -e`, einmalig `gh auth login`):
   ```sh
   gh release create v0.23.0 target/installer/VeloSonic-0.23.0.exe --target main --title "VeloSonic 0.23.0" --notes-file notes.md
   ```
   Ohne `gh` geht es genauso auf der GitHub-Seite unter Releases.
6. Prüfen: In der installierten Vorversion Einstellungen → „Nach Updates suchen“.

7. Für den Microsoft Store `installer\store\build.ps1` ausführen. Die `.msix` aus `target\store` lädt der Nutzer selbst im Partner Center hoch.

Darauf verlässt sich die Update-Prüfung (`crates/core/src/update.rs`):

- Der Tag heißt `v<Version>`, die Datei `VeloSonic-<Version>.exe`. Den Namen vergibt `build.ps1`.
- Kein Entwurf und kein Pre-Release, die liefert `releases/latest` nicht.
- GitHub berechnet die SHA-256-Prüfsumme selbst; ohne sie installiert die App nichts.
- Die Datei eines veröffentlichten Releases nicht austauschen, sondern eine neue Version herausgeben.
- Die `AppId` in `installer/velosonic.iss` und der Name des Repos bleiben, sonst finden alte Versionen keine Updates.
