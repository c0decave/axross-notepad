[English](README.md) | [Deutsch](README_de.md) | **Polski** | [Español](README_es.md)

# axross-notepad

Piękny, szybki edytor tekstu w Rust: karty, kolorowanie składni, ogromne pliki, domyślnie ciemny.
Własny rdzeń edytora (bufor typu rope, tree-sitter), egui do okna.

> Stan: 0.1.0, jeszcze nie wydana. Testy automatyczne działają w CI na Linuksie, Windows i macOS; ręcznie uruchamiany był tylko Linux (na wirtualnym ekranie). Żadne wydanie nie zostało jeszcze naprawdę opublikowane, pobrane ani zaktualizowane.

![axross-notepad, ciemny, po polsku](docs/screenshots/dark-pl.png)

| Znajdź (i zamień) w plikach | Ustawienia |
|---|---|
| ![Znajdź w plikach](docs/screenshots/find-in-files-pl.png) | ![Ustawienia](docs/screenshots/settings-pl.png) |

Więcej obrazów (angielski interfejs): [porównywanie](docs/screenshots/diff-dark.png), [minimapa](docs/screenshots/minimap-dark.png), [wiele kursorów](docs/screenshots/multicursor-dark.png), [podzielony widok](docs/screenshots/split-light.png), [ogromny plik](docs/screenshots/large.png).

## Dlaczego

- **Domyślnie ciemny**, a do tego jasny motyw; ten sam wygląd Hallmark co w innych narzędziach axross.
- **Nigdy się nie zawiesza**: wczytywanie, zapisywanie, szukanie, parsowanie, zwijanie, minimapa i porównywanie działają w wątkach roboczych; zamiana wszystkiego, uruchomienia makr i ich cofanie są stosowane po kilka milisekund na klatkę. Każda klatka ma test budżetu czasu (50 000 plików / 2 GB, milion wierszy, pół miliona zamian).
- **Znajdź i zamień w plikach**: wybór folderu, wzorce glob do włączania i pomijania, regex / wielkość liter / całe słowo, pomijanie plików binarnych i zbyt dużych, wyniki na żywo pogrupowane według plików, pole wyboru przy każdym pliku i trafieniu z podglądem nowego tekstu, zapis atomowy; otwarte pliki zmieniają się własnym krokiem cofania.
- **Zaawansowana edycja**: Ctrl+D (następne wystąpienie), zaznaczanie wszystkich wystąpień, zaznaczanie kolumnowe (Alt+przeciąganie), kursory powyżej i poniżej, makra (nagrywanie, odtwarzanie N razy lub do końca pliku, zapis pod nazwą), podzielony widok (ten sam plik dwa razy lub dwa pliki, synchroniczne przewijanie), zwijanie kodu, minimapa do klikania i przeciągania, zakładki i oznaczenia, które podążają za edycją.
- **Porównywanie dwóch plików**: obok siebie, zmienione wiersze i znaki zaznaczone, następna / poprzednia zmiana, kopiowanie zmiany na drugą stronę.
- **Ogromne pliki**: log o rozmiarze 1 GB otwiera się od razu (widok tylko do odczytu z indeksem wierszy), przewija się i przeszukuje w milisekundach; „Edytuj” wczytuje go w tle.
- **Kolorowanie składni** z tree-sitter: 52 gramatyki (Rust, Python, JS/TS/TSX, C/C++, C#, Java, Go, Swift, Scala, Ruby, PHP, Lua, Haskell, OCaml, Elixir, Zig, Dart, Shell, PowerShell, JSON, YAML, TOML, INI, Markdown, HTML, CSS, SQL, XML i inne).
- **Karty i przywracanie sesji**: otwarte pliki, kursory, pozycja przewijania, zakładki, zwinięcia i *niezapisany tekst* wracają po ponownym uruchomieniu.
- **Kodowania i zakończenia wierszy**: UTF-8 (+BOM), UTF-16 LE/BE, Windows-1252, ISO-8859-1; LF/CRLF/CR; pokazywane, konwertowane, nigdy ze stratami.
- **Cztery języki**: niemiecki, angielski, polski i hiszpański, w oknie, w wierszu poleceń i w dokumentacji. Decyduje język systemu (w innym razie niemiecki); `--lang xx`, `AXROSS_LANG` i ustawienia go nadpisują, a ustawienia przełączają go od razu.
- **Lekki i sprawdzony**: każdy crate przechodzi przez bramkę łańcucha dostaw axross; diagnostyka (log, crash.log, zrzut po `kill -USR1`, strażnik zawieszeń); F1 pokazuje każdy skrót.

## Szybki start

```sh
cargo build --release                 # plik wykonywalny: target/release/axross-notepad
axross-notepad notes.txt src/main.rs  # otwórz pliki (okno przechodzi w tło)
axross-notepad +12:5 src/main.rs     # otwórz w wierszu 12, kolumnie 5
axross-notepad ~/projects             # zacznij tutaj: nowa pusta karta, której okna dialogowe zaczynają w tym folderze
axross-notepad -F                     # zostań w terminalu (--foreground); --debug też tam loguje
axross-notepad --new-session          # nie przywracaj ostatniej sesji
axross-notepad --lang pl              # de, en, pl lub es (także AXROSS_LANG=pl)
axross-notepad --install-desktop-entry   # dodaj wpis w menu aplikacji i ikonę (opcjonalnie)
axross-notepad --check-update          # czy jest nowsza wersja? (pyta GitHub tylko teraz)
axross-notepad --update                # pobierz, sprawdź i wgraj
```

## Wydania i aktualizacje

- **Pliki do pobrania** (po wydaniu): Linux x86-64 (AppImage, tar.gz, sam program; glibc 2.34 lub nowsze), macOS universal (DMG, tar.gz), Windows x64 (zip, exe). Jeden program: sam jest swoim pomocnikiem kolorowania.
- **Podpisane**: sumy SHA-256 wydania mają podpis Ed25519; wersja na macOS nie jest podpisana przez Apple ani notaryzowana.
- **Aktualizacje są wyłączone**, dopóki nie zdecydujesz inaczej: Pomoc › Sprawdź aktualizacje…, albo `--check-update` / `--update`. Nigdy wersja starsza; stary program zostaje jako `.previous` i wraca, jeśli nowy nie wystartuje.
- **Niezapisany tekst** przetrwa aktualizację: ponowne uruchomienie zapisuje sesję, zamyka okno i otwiera nową wersję z tymi samymi kartami.
- **Zakończ** (menu, Ctrl+Q) pyta, dopóki jest niezapisany tekst.

Samodzielne budowanie lub pakowanie dla dystrybucji: [PACKAGING.md](PACKAGING.md) (po angielsku). Zgłaszanie problemów z bezpieczeństwem: [SECURITY.md](SECURITY.md) (po angielsku).

Więcej: [docs/README-full_pl.md](docs/README-full_pl.md) (funkcje, skróty, pliki, testy) i
[docs/DESIGN.md](docs/DESIGN.md) (architektura, zależności, ryzyka; po angielsku).

Znane ograniczenia (schowek obsługuje tylko tekst, brak jeszcze obsługi czytników ekranu, przekazanie w systemie Windows przez folder skrzynki, cofnięcie zamiany tylko do zamknięcia okna i inne): [docs/README-full_pl.md#znane-ograniczenia](docs/README-full_pl.md#znane-ograniczenia).

Licencja: Apache-2.0. Informacje o każdym crate, gramatykach i czcionkach: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
