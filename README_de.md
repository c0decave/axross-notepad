[English](README.md) | **Deutsch** | [Polski](README_pl.md) | [Español](README_es.md)

# axross-notepad

Ein schöner, schneller Texteditor in Rust: Tabs, Syntaxhervorhebung, riesige Dateien, standardmäßig dunkel.
Eigener Editorkern (Rope-Puffer, tree-sitter), egui für das Fenster.

> Status: 0.1.1 (2026-12-31). Automatische Tests laufen in der CI unter Linux, Windows und macOS; von Hand ausgeführt wurde nur Linux (auf einem virtuellen Bildschirm). Ein Update von einem Release zum nächsten wurde noch nicht ausprobiert.

![axross-notepad, dunkel, auf Deutsch](docs/screenshots/dark-de.png)

| In Dateien suchen (und ersetzen) | Einstellungen |
|---|---|
| ![In Dateien suchen](docs/screenshots/find-in-files-de.png) | ![Einstellungen](docs/screenshots/settings-de.png) |

Weitere Bilder (englische Oberfläche): [Vergleich](docs/screenshots/diff-dark.png), [Minimap](docs/screenshots/minimap-dark.png), [mehrere Cursor](docs/screenshots/multicursor-dark.png), [geteilte Ansicht](docs/screenshots/split-light.png), [riesige Datei](docs/screenshots/large.png).

## Warum

- **Standardmäßig dunkel**, dazu ein helles Design; derselbe Hallmark-Stil wie die anderen axross-Werkzeuge.
- **Friert nie ein**: Laden, Speichern, Suchen, Parsen, Falten, die Minimap und der Vergleich laufen auf Worker-Threads; Alles-ersetzen, Makroläufe und deren Rückgängig werden ein paar Millisekunden pro Frame angewendet. Jeder Frame hat einen Zeitbudget-Test (50 000 Dateien / 2 GB, eine Million Zeilen, eine halbe Million Ersetzungen).
- **Suchen und Ersetzen in Dateien**: Ordnerauswahl, Include-/Exclude-Globs, Regex/Groß-Kleinschreibung/ganzes Wort, Binär- und Größenfilter, Live-Ergebnisse nach Datei gruppiert, ein Kästchen pro Datei und pro Treffer mit Vorschau des neuen Textes, atomare Schreibvorgänge; geöffnete Dateien ändern sich über ihren eigenen Rückgängig-Schritt.
- **Profi-Bearbeitung**: Ctrl+D (nächstes Vorkommen), alle Vorkommen auswählen, Spaltenauswahl (Alt+Ziehen), Cursor darüber/darunter, Makros (aufzeichnen, N-mal oder bis zum Dateiende abspielen, unter einem Namen speichern), geteilte Ansicht (dieselbe Datei zweimal oder zwei Dateien, synchrones Scrollen), Code-Faltung, eine Minimap zum Klicken und Ziehen, Bookmarks und Markierungen, die deinen Änderungen folgen.
- **Zwei Dateien vergleichen**: nebeneinander, geänderte Zeilen und Zeichen markiert, nächste/vorherige Änderung, eine Änderung auf die andere Seite kopieren.
- **Riesige Dateien**: Ein 1-GB-Log öffnet sich sofort (schreibgeschützte Ansicht mit Zeilenindex), scrollt und sucht in Millisekunden; „Bearbeiten“ lädt es im Hintergrund.
- **Syntaxhervorhebung** mit tree-sitter: 52 Grammatiken (Rust, Python, JS/TS/TSX, C/C++, C#, Java, Go, Swift, Scala, Ruby, PHP, Lua, Haskell, OCaml, Elixir, Zig, Dart, Shell, PowerShell, JSON, YAML, TOML, INI, Markdown, HTML, CSS, SQL, XML und mehr).
- **Tabs und Sitzungswiederherstellung**: Offene Dateien, Cursor, Scrollposition, Bookmarks, Faltungen und *ungespeicherter Text* kommen nach einem Neustart zurück.
- **Kodierungen und Zeilenenden**: UTF-8 (+BOM), UTF-16 LE/BE, Windows-1252, ISO-8859-1; LF/CRLF/CR; angezeigt, umgewandelt, nie verlustbehaftet.
- **Vier Sprachen**: Deutsch, Englisch, Polnisch und Spanisch, im Fenster, auf der Kommandozeile und in der Dokumentation. Die Systemsprache entscheidet (sonst Deutsch); `--lang xx`, sonst `AXROSS_LANG`, sonst die Einstellungen überschreiben sie (in dieser Reihenfolge), und die Einstellungen schalten sofort um.
- **Schlank und geprüft**: Jede Crate läuft durch das axross-Supply-Chain-Gate; Diagnose (Log, crash.log, `kill -USR1`-Dump, Stillstands-Wächter); F1 listet jedes Tastenkürzel.

## Schnellstart

```sh
cargo build --release                 # die Binärdatei: target/release/axross-notepad
axross-notepad notes.txt src/main.rs  # Dateien öffnen (das Fenster geht in den Hintergrund)
axross-notepad +12:5 src/main.rs     # in Zeile 12, Spalte 5 öffnen
axross-notepad ~/projects             # hier starten: neuer leerer Tab, dessen Dialoge in diesem Ordner beginnen
axross-notepad -F                     # im Terminal bleiben (--foreground); --debug protokolliert dort auch
axross-notepad --new-session          # die letzte Sitzung nicht wiederherstellen
axross-notepad --lang pl              # de, en, pl oder es (auch AXROSS_LANG=pl)
axross-notepad --install-desktop-entry   # Eintrag im Anwendungsmenü und Symbol anlegen (optional)
axross-notepad --check-update          # ist eine neuere Version da? (fragt GitHub nur jetzt)
axross-notepad --update                # holen, prüfen und einspielen
```

## Releases und Updates

- **Downloads** (sobald veröffentlicht): Linux x86-64 (AppImage, tar.gz, das Programm allein; glibc 2.34 oder neuer), macOS universal (DMG, tar.gz), Windows x64 (zip, exe). Ein Programm: es ist sein eigener Hervorhebungs-Helfer.
- **Signiert**: die SHA-256-Summen eines Releases tragen eine Ed25519-Signatur; der macOS-Build ist nicht von Apple signiert oder notarisiert.
- **Updates sind aus**, bis du es anders wählst: Hilfe › Nach Updates suchen…, oder `--check-update` / `--update`. Nie ein Downgrade; das alte Programm bleibt als `.previous` und kommt zurück, wenn das neue nicht startet.
- **Ungespeicherter Text** übersteht ein Update: „Jetzt neu starten“ schreibt die Sitzung, schließt und startet dann die neue Version mit denselben Tabs.
- **Beenden** (Menü, Ctrl+Q) fragt nach, solange es ungespeicherten Text gibt.

Selbst bauen oder für eine Distribution paketieren: [PACKAGING.md](PACKAGING.md) (englisch). Ein Sicherheitsproblem melden: [SECURITY.md](SECURITY.md) (englisch).

Mehr: [docs/README-full_de.md](docs/README-full_de.md) (Funktionen, Tastenkürzel, Dateien, Tests) und
[docs/DESIGN.md](docs/DESIGN.md) (Architektur, Abhängigkeiten, Risiken; englisch).

Bekannte Grenzen (die Zwischenablage kennt nur Text, noch keine Bildschirmleser-Unterstützung, Übergabe unter Windows über einen Eingangsordner, Rückgängig eines Ersetzens nur bis das Fenster schließt und mehr): [docs/README-full_de.md#bekannte-grenzen](docs/README-full_de.md#bekannte-grenzen).

Lizenz: Apache-2.0. Hinweise zu jeder Crate, den Grammatiken und den Schriften: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
