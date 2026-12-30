[English](README-full.md) | **Deutsch** | [Polski](README-full_pl.md) | [Español](README-full_es.md)

# axross-notepad: das lange README

Kurzfassung: [../README_de.md](../README_de.md). Entwurf: [DESIGN.md](DESIGN.md) (englisch).

## Was heute funktioniert

| Bereich | Funktionen |
|---|---|
| Tabs | neu, öffnen, schließen (fragt bei Änderungen), Schließen mit Mittelklick, Ctrl+Tab, Punkt für ungespeicherte Änderungen, Pfad als Tooltip |
| Bearbeiten | Tippen, automatisches Einrücken, Tab/Shift+Tab (auch auf Zeilen), Zeile duplizieren/löschen/verschieben, Kommentar umschalten, Wortsprünge und -löschen, Rückgängig/Wiederholen (Tippläufe werden zusammengefasst; große zusammengesetzte Schritte werden scheibchenweise rückgängig gemacht), Zwischenablage, Auswahl per Ziehen sowie Doppel- und Dreifachklick, Zoom |
| Cursor | Ctrl+Klick, Ctrl+D (nächstes Vorkommen hinzufügen), Ctrl+Shift+L (alle Vorkommen), Ctrl+Alt+Hoch/Runter (Cursor darüber/darunter), Spaltenauswahl mit Alt+Ziehen oder Alt+Shift+Pfeile/Pos1/Ende; Tippen, Einfügen (eine Zeile pro Cursor) und Löschen wirken auf alle |
| Hervorhebung | tree-sitter, inkrementell, zuerst der sichtbare Bereich; 52 Grammatiken; Sprache nach Name, `#!`-Zeile oder über die Statusleiste |
| Falten | Faltbereiche aus dem Syntaxbaum (Einrückung ohne Grammatik), Pfeile in der Randleiste, ein Chip mit der Zahl der verborgenen Zeilen, Alt+0 alles einklappen, Alt+Shift+0 alles ausklappen; Faltungen folgen den Änderungen und werden in der Sitzung gespeichert |
| Minimap | ein Bild des ganzen Textes aus den Syntaxfarben, aus zwischengespeicherten Blöcken auf einem Worker gebaut; Klicken oder Ziehen scrollt; Ansicht > Minimap |
| Geteilte Ansicht | derselbe Text zweimal oder zwei Texte, nebeneinander oder untereinander; `Ctrl+\`; optional synchrones Scrollen |
| Bookmarks und Markierungen | Ctrl+F2 umschalten, F2 / Shift+F2 nächstes/voriges, Liste im Ergebnisbereich; Ctrl+M markiert alle Treffer (zweite Hervorhebungsfarbe), Ctrl+Shift+M entfernt die Markierungen; alle folgen den Änderungen und werden in der Sitzung gespeichert |
| Suchen in der Datei | Ctrl+F / Ctrl+H, F3 / Shift+F3, Regex mit `$1`/`${name}`, Groß-/Kleinschreibung, ganzes Wort, Live-Zählung, sichtbare Treffer, Alle markieren, Abbrechen |
| In Dateien suchen | Ctrl+Shift+F: Ordner (Auswahl), Globs für `Dateien` und `Auslassen` (`*.rs, *.{c,h}`, `src/**`), versteckte Dateien, maximale Dateigröße, Regex/Groß-Kleinschreibung/Wort; Ergebnisse nach Datei gruppiert mit Live-Zählern; Binär- und zu große Dateien werden übersprungen und gezählt; geöffnete Puffer werden so durchsucht, wie du sie siehst; ein Klick auf einen Treffer öffnet ihn |
| In Dateien ersetzen | der neue Text neben jedem Treffer, ein Kästchen pro Datei und pro Treffer, Bestätigung mit zwei Klicks; Dateien auf der Platte werden atomar mit eigener Kodierung und eigenen Zeilenenden neu geschrieben (abgelehnt, wenn sie sich seit der Suche geändert haben oder gemischte Zeilenenden haben); geöffnete Dateien werden in ihrem Puffer als ein Rückgängig-Schritt geändert |
| Makros | Ctrl+Shift+R aufzeichnen, Ctrl+Shift+P abspielen; N-mal ausführen, bis zum Dateiende ausführen, unter einem Namen speichern (`macros.json`), aus dem Makro-Menü starten; als Editorbefehle aufgezeichnet, pro Frame wenige Millisekunden lang als ein Rückgängig-Schritt wiedergegeben |
| Vergleichen | Menü Vergleichen: mit der Datei auf der Platte, einem anderen Tab oder einer Datei; nebeneinander, geänderte Zeilen und Zeichen markiert, Änderungsleiste, Alt+Runter / Alt+Hoch, eine Änderung in beide Richtungen kopieren, eine Seite speichern |
| Kodierungen | UTF-8, UTF-8 BOM, UTF-16 LE/BE (BOM), Windows-1252, ISO-8859-1; Erkennung; „Speichern als“ und „Erneut öffnen mit“ in der Statusleiste |
| Zeilenenden | LF, CRLF, CR; gemischte Dateien sind mit `LF*` markiert; Umwandlung über die Statusleiste |
| Riesige Dateien | schreibgeschützte Ansicht ab 128 MB (Einstellung) mit Zeilenindex, Suchen, Gehe zu Zeile; „Bearbeiten“ lädt im Hintergrund |
| Sitzung | Tabs, Cursor, Scrollposition, Bookmarks, Markierungen, Faltungen, ungespeicherter Text werden wiederhergestellt; atomare Schreibvorgänge; externe Änderungen werden bemerkt |
| Aussehen | dunkel (Standard) und hell, Syntaxfarben nach WCAG-AA, flache Statusleiste, Fenstersymbol, App-ID; F1 zeigt die Liste der Tastenkürzel |
| Sprachen | Deutsch, Englisch, Polnisch, Spanisch: in dieser Reihenfolge `--lang xx`, `AXROSS_LANG`, Einstellungen > Sprache (schaltet sofort um), die Systemsprache, sonst Deutsch; Menüs, Dialoge, Hinweise, Statusleiste, `--help`, die READMEs und die Store-Texte sind übersetzt, Logdateien bleiben englisch |

## Noch nicht gebaut

Der Rückgängig-**Baum** (der Verlauf bleibt linear; DESIGN.md Abschnitt 5 sagt warum), Sprach-Injektionen, Suchverlauf und „Suchen in der Auswahl“, `.gitignore` beim Suchen in Dateien, Plugins, Vervollständigung, Rechtschreibprüfung, Hex-Ansicht, SFTP.

## Tastenkürzel

Dieselbe Liste gibt es in der App: **F1** oder Hilfe > Tastatur-Shortcuts. Die Tasten von Notepad++ werden verwendet, wo es welche hat.

| Tasten | Aktion |
|---|---|
| Ctrl+N / O / S / Shift+S / W | neu, öffnen, speichern, speichern unter, Tab schließen |
| Ctrl+Tab / Ctrl+Shift+Tab | nächster, voriger Tab |
| Ctrl+F / H / G, F3 / Shift+F3 | suchen, ersetzen, Gehe zu Zeile (`Zeile` oder `Zeile:Spalte`), nächster / voriger Treffer |
| Ctrl+Shift+F | in Dateien suchen (und ersetzen) |
| Ctrl+Z / Y (Ctrl+Shift+Z) | rückgängig, wiederholen |
| Ctrl+Shift+D, Ctrl+Shift+K | Zeile duplizieren, Zeile löschen (Ctrl+D heißt „nächstes Vorkommen hinzufügen“) |
| Ctrl+Shift+Hoch / Runter, Alt+Hoch / Runter | Zeile(n) verschieben |
| Ctrl+/ | Zeilenkommentar umschalten |
| Tab / Shift+Tab | einrücken / Einrückung verkleinern |
| Ctrl+Klick, Ctrl+D, Ctrl+Shift+L, Ctrl+Alt+Hoch / Runter | Cursor hinzufügen, nächstes Vorkommen hinzufügen, alle Vorkommen auswählen, Cursor darüber / darunter |
| Alt+Ziehen, Alt+Shift+Pfeile | Spaltenauswahl; Esc behält einen Cursor |
| Ctrl+F2, F2, Shift+F2, Ctrl+Shift+F2 | Bookmark umschalten, nächstes, voriges, alle entfernen |
| Ctrl+M, Ctrl+Shift+M | alle Treffer markieren, Markierungen entfernen |
| Alt+0, Alt+Shift+0 | alles einklappen, alles ausklappen |
| `Ctrl+\` | geteilte Ansicht ein / aus |
| Ctrl+Shift+R, Ctrl+Shift+P | Makro aufzeichnen, abspielen (Esc stoppt einen Lauf) |
| Alt+Runter / Alt+Hoch | nächste / vorige Änderung in einem Vergleich |
| Ctrl+Mausrad, Ctrl +/-/0 | Schriftgröße |
| Ctrl+Q | beenden (fragt nach, solange etwas ungespeichert ist) |
| F1 | die Liste der Tastenkürzel |

## Updates, Beenden und Release-Dateien

- Updates sind eine Einstellung (Hilfe › Nach Updates suchen…, auch in Info): aus (Vorgabe: keine Anfrage an GitHub), Bescheid sagen, oder von selbst laden und einspielen. Sie wirken ab dem nächsten Start; nichts startet von allein neu.
- Ein Release wird nur genommen, wenn `SHA256SUMS` eine gültige Signatur des im Programm eingebauten Schlüssels trägt, die Datei zu ihrer Summe passt, die Version neuer ist und das neue Programm `--self-test` besteht (dabei hebt es mit sich selbst eine Zeile Code hervor).
- `AXROSS_NOTEPAD_NO_UPDATE_CHECK=1` stoppt die Prüfungen im Hintergrund. Builds aus `cargo install`, aus dem Quellbaum und Distributionspakete werden nie ersetzt. Ebenso das Flatpak und eine Installation mit Scoop: das Programm sagt dir, wie du dort aktualisierst.
- Bei einem Fenster pro Benutzer lässt ein Update das laufende Fenster in Ruhe: es behält die alte Version, bis du es schließt. „Jetzt neu starten“ speichert zuerst die Sitzung, auch wenn „Sitzung wiederherstellen“ aus ist, und das neue Fenster stellt sie wieder her. Scheitert das neue Programm beim Start, wird das alte zurückgelegt und stellt dieselbe Sitzung her.
- Beenden fragt nach, solange es ungespeicherten Text, eine Änderung in einem Vergleich oder ein laufendes Speichern, Ersetzen oder Herunterladen gibt. Ungespeicherter Text bleibt für den nächsten Start erhalten, außer „Sitzung wiederherstellen“ ist aus. SIGTERM, SIGINT, „Beenden“ im macOS-Dock und eine Abmeldung fragen nicht; der ungespeicherte Text liegt in den Sicherungen (etwa zweimal pro Sekunde geschrieben). Ist sie aus, wird ungespeicherter Text, der ohne diese Frage zurückblieb (Signal, Abmelden, Absturz), beim nächsten Start angeboten; „Ohne Speichern beenden“ verwirft ihn.

## Bekannte Grenzen

- Die macOS-Programme sind nicht signiert oder notarisiert: macOS verlangt beim ersten Start deine Erlaubnis. Dateien lassen sich noch nicht aus dem Finder öffnen („Öffnen mit“): öffne sie im Fenster oder im Terminal.
- Das AppImage braucht FUSE; ohne FUSE starte es mit `--appimage-extract-and-run`.
- Update und Release-Pakete wurden nur durch automatische Tests geprüft: es gibt noch kein veröffentlichtes Release.
- Zwischenablage: nur Text (keine Bilder oder formatierter Text). Kopieren ohne Auswahl kopiert die ganze Zeile, und eine solche Zeile wird über der Zeile des Cursors eingefügt (nur innerhalb dieses Editors: ein anderes Programm bekommt nur den Text). Einfügen verwirft Steuerzeichen (NUL, Escape, Klingel ...) und wandelt jedes Zeilenende in das des Dokuments um. Ein Einfügen über 1 MiB geschieht in Scheiben von wenigen Millisekunden (Tippen wartet, Escape gibt es auf, ein Rückgängig nimmt es zurück). Die Ansicht für riesige Dateien (schreibgeschützt) hat keine Auswahl und kann daher nicht kopieren.
- PRIMARY-Auswahl (X11 und Wayland): Eine mit der Maus gemachte Auswahl (Ziehen, Doppel- oder Dreifachklick, bis zu 1 M Zeichen) wird anderen Programmen für das Einfügen mit Mittelklick angeboten; ein Mittel*klick* hier fügt sie an der Klickstelle ein (ein Mittel*ziehen* ist weiterhin die Spaltenauswahl). Eine Auswahl per Tastatur wird nicht angeboten, und Shift+Einfg fügt die Zwischenablage ein, nicht PRIMARY. Unter Wayland braucht es einen Compositor, der einem Client ohne Fokus erlaubt, die Auswahl über die üblichen Protokolle zu lesen (smithay-clipboard); hier nicht von Hand ausprobiert.
- Text, den die eingebaute Schrift nicht zeichnen kann (CJK, Arabisch, Hebräisch, indische Schriften, Emoji), wird mit einer Schriftdatei des Systems gezeichnet, falls es eine gibt (DejaVu, Noto, System-Schriften von Windows und macOS, aus einer festen Liste von Pfaden); sonst erscheint ein Kästchen. Farbige Emoji werden nicht gezeichnet. Der Text einer Eingabemethode erscheint in einem Kasten unter dem Cursor, nicht in der Zeile.
- Bildschirmleser sehen den Editor noch nicht (der Barrierefreiheits-Adapter hat das Supply-Chain-Gate noch nicht bestanden, siehe [DESIGN](DESIGN.md)).
- Die Übergabe an die laufende Instanz unter Windows nutzt einen Eingangsordner (Abfrage, bis zu etwa 100 ms), keine benannte Pipe. Windows und macOS werden beim Kompilieren, mit clippy und in den CI-Tests geprüft; von Hand wurden sie nicht ausgeführt.
- „Ersetzen rückgängig“ (Ersetzen in Dateien) funktioniert, bis das Fenster geschlossen wird. Die Journale bleiben 30 Tage oder 2 GiB in `replace-backups/` und lassen sich später nicht über die Oberfläche zurückspielen. Kann eine Journalzeile nicht geschrieben werden, wird die Datei nicht ersetzt; scheitert nur die letzte Zeile, sagt die Zusammenfassung, dass Rückgängig für diese Datei nicht funktioniert.
- Dateien mit mehreren Hardlinks werden an Ort und Stelle geschrieben (nicht atomar); ein Absturz kann eine halb geschriebene Datei neben einer `.bak`-Kopie hinterlassen. Das Rückgängig einer solchen Datei nach einem Absturz bietet das Zurückspielen erneut an.
- Ein Absturz beim Speichern kann eine versteckte `.name.axn-*.tmp` neben der Datei hinterlassen; das nächste Öffnen oder Speichern in diesem Ordner entfernt die, die älter als 10 Minuten sind, dir gehören und nicht in Benutzung sind.
- Ein zweiter Start beachtet `--debug` und `--new-session` nicht; getrennte Fenster (wenn das erste nicht antwortet) behalten ihre eigene Sitzung, und ungespeicherter Text eines beendeten wird als „wiederhergestellte“ Tabs angeboten.
- Ein Ordner als Argument (`axross-notepad ORDNER`) heißt „hier starten“: ein neuer leerer Tab, dessen Dialoge „Öffnen“ und „Speichern unter“ dort beginnen; das laufende Fenster übernimmt ihn, nichts wird angelegt. Ein Fenster eines älteren Builds zeigt den Ordner als „keine normale Datei“.
- `axross-notepad +ZEILE[:SPALTE] DATEI` öffnet die Datei mit dem Cursor dort (ab 1), auch wenn das laufende Fenster sie übernimmt; eine große Datei in der Ansicht springt zur Zeile. `+` mit Ziffern ist eine Position: eine Datei, die so heißt, gibst du nach `--` oder als `./+5` an.
- Das Öffnen von Tausenden Dateien auf einmal reiht sie auf 4 Workern ein (mehr nur, wenn eine Freigabe nicht antwortet); ein Start leitet höchstens 10 000 Dateien weiter.
- Der Zustand von Vorabversionen unter macOS und Windows wird beim ersten Start einmal in die neuen Ordner kopiert (`.migrated-from-prerelease` markiert das); die alten Ordner bleiben.

## Wo was liegt

| Was | Wo |
|---|---|
| Sitzung, Sicherungen | Linux `$XDG_STATE_HOME/axross-notepad/` (`~/.local/state/axross-notepad/`), macOS `~/Library/Application Support/axross-notepad/`, Windows `%LOCALAPPDATA%\axross-notepad\`: `session.json`, `backups/` |
| Einstellungen, gespeicherte Makros | Linux `$XDG_CONFIG_HOME/axross-notepad/`, macOS wie oben, Windows `%APPDATA%\axross-notepad\`: `settings.json`, `macros.json` |
| Log, crash.log, Dumps | der diag-Ordner (`logs/` unter dem Zustandsordner); `kill -USR1 <pid>` schreibt jeden Thread aus |
| Ausgabe eines abgelösten Starts | `detached.log` im Zustandsordner |

## Bauen und testen

```sh
cargo build --release
cargo test --workspace           # Unit-, Property- und GUI-Tests (egui_kittest)
cargo test -p axross-notepad large_file -- --ignored --nocapture   # 1-GB-Test ohne Einfrieren (AXN_LARGE_GB=2 für mehr)
cargo test -p axross-notepad find_in_files_over -- --ignored --nocapture   # 50 000 Dateien / 2 GB (AXN_FIF_FILES, AXN_FIF_GB)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots -- --ignored       # in Software gerenderte Bilder (auch screenshots_i18n: Deutsch, Polnisch, Spanisch)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots_pro -- --ignored   # Suchen in Dateien, Vergleich, Minimap, Cursor
python3 -I scripts/kit/check_catalogs.py --dir crates/axross-notepad/i18n --src crates/axross-notepad/src --allow crates/axross-notepad/i18n/allow.txt --strict   # die vier Sprachen sind vollständig
```

## Lieferkette und Datenschutz

- Crates: `security/` hat die Gate-Konfiguration und einen geprüften Eintrag pro Crate; CI führt das Gate vor jedem Build aus.
- Kopien von gemeinsamem axross-Code (`diag.rs`, `desktop_entry.rs`, `i18n.rs`, `scripts/kit/kit_sync.py`) sind durch `kit.lock` festgelegt.
- Nichts verlässt den Rechner. Ungespeicherter Text liegt nur im privaten Zustandsordner. Panik-Text gelangt nie in crash.log.
