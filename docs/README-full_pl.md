[English](README-full.md) | [Deutsch](README-full_de.md) | **Polski** | [Español](README-full_es.md)

# axross-notepad: długi README

Wersja krótka: [../README_pl.md](../README_pl.md). Projekt: [DESIGN.md](DESIGN.md) (po angielsku).

## Co działa dziś

| Obszar | Funkcje |
|---|---|
| Karty | nowa, otwórz, zamknij (pyta przy zmianach), zamykanie środkowym przyciskiem, Ctrl+Tab, kropka przy niezapisanych zmianach, ścieżka w dymku |
| Edycja | pisanie, automatyczne wcięcia, Tab/Shift+Tab (także na wierszach), powielanie/usuwanie/przesuwanie wiersza, przełączanie komentarza, ruchy i usuwanie po słowach, cofnij/ponów (ciągi pisania są łączone; duże złożone kroki cofają się porcjami), schowek, zaznaczanie przeciąganiem oraz podwójnym i potrójnym kliknięciem, powiększanie |
| Kursory | Ctrl+klik, Ctrl+D (dodaj następne wystąpienie), Ctrl+Shift+L (wszystkie wystąpienia), Ctrl+Alt+Up/Down (kursor powyżej/poniżej), zaznaczanie kolumnowe przez Alt+przeciąganie lub Alt+Shift+strzałki/Home/End; pisanie, wklejanie (jeden wiersz na kursor) i usuwanie działają na wszystkich |
| Kolorowanie | tree-sitter, przyrostowe, najpierw widoczny fragment; 52 gramatyki; język według nazwy, wiersza `#!` albo paska stanu |
| Zwijanie | zakresy zwijania z drzewa składni (wcięcia, gdy nie ma gramatyki), strzałki na marginesie, znacznik z liczbą ukrytych wierszy, Alt+0 zwiń wszystko, Alt+Shift+0 rozwiń wszystko; zwinięcia podążają za edycją i są zapisywane w sesji |
| Minimapa | obraz całego tekstu z kolorów składni, budowany z buforowanych fragmentów w wątku roboczym; kliknięcie lub przeciągnięcie przewija; Widok > Minimapa |
| Podzielony widok | ten sam tekst dwa razy albo dwa teksty, obok siebie lub jeden pod drugim; `Ctrl+\`; opcjonalnie przewijanie synchroniczne |
| Zakładki i oznaczenia | Ctrl+F2 przełącz, F2 / Shift+F2 następna/poprzednia, lista w panelu wyników; Ctrl+M oznacza wszystkie trafienia (drugi kolor podświetlenia), Ctrl+Shift+M usuwa oznaczenia; wszystkie podążają za edycją i są zapisywane w sesji |
| Szukanie w pliku | Ctrl+F / Ctrl+H, F3 / Shift+F3, regex z `$1`/`${name}`, wielkość liter, całe słowo, licznik na żywo, widoczne trafienia, Oznacz wszystkie, anuluj |
| Znajdź w plikach | Ctrl+Shift+F: folder (wybierak), wzorce glob w polach `Pliki` i `Pomiń` (`*.rs, *.{c,h}`, `src/**`), ukryte pliki, maksymalny rozmiar pliku, regex/wielkość liter/słowo; wyniki pogrupowane według plików z licznikami na żywo; pliki binarne i zbyt duże są pomijane i liczone; otwarte bufory są przeszukiwane tak, jak je widzisz; kliknięcie trafienia otwiera je |
| Zamień w plikach | nowy tekst widoczny obok każdego trafienia, pole wyboru przy każdym pliku i trafieniu, potwierdzenie dwoma kliknięciami; pliki na dysku są przepisywane atomowo z własnym kodowaniem i zakończeniami wierszy (odmowa, jeśli zmieniły się od szukania lub mają mieszane zakończenia wierszy); otwarte pliki zmieniają się w swoim buforze jako jeden krok cofania |
| Makra | Ctrl+Shift+R nagrywanie, Ctrl+Shift+P odtwarzanie; uruchom N razy, uruchom do końca pliku, zapisz pod nazwą (`macros.json`), uruchom z menu Makro; nagrywane jako polecenia edytora, odtwarzane po kilka milisekund na klatkę jako jeden krok cofania |
| Porównywanie | menu Porównaj: z plikiem na dysku, z inną kartą lub z plikiem; obok siebie, zmienione wiersze i znaki zaznaczone, pasek zmian, Alt+Down / Alt+Up, kopiowanie zmiany w obie strony, zapis jednej strony |
| Kodowania | UTF-8, UTF-8 BOM, UTF-16 LE/BE (BOM), Windows-1252, ISO-8859-1; wykrywanie; „Zapisz jako” i „Otwórz ponownie jako” na pasku stanu |
| Zakończenia wierszy | LF, CRLF, CR; pliki z mieszanymi zakończeniami są oznaczone `LF*`; konwersja z paska stanu |
| Ogromne pliki | widok tylko do odczytu od 128 MB (ustawienie) z indeksem wierszy, szukaniem i przejściem do wiersza; „Edytuj” wczytuje w tle |
| Sesja | karty, kursory, przewijanie, zakładki, oznaczenia, zwinięcia i niezapisany tekst są przywracane; zapisy atomowe; zmiany z zewnątrz są zauważane |
| Wygląd | ciemny (domyślnie) i jasny, kolory składni zgodne z WCAG-AA, płaski pasek stanu, ikona okna, identyfikator aplikacji; F1 pokazuje listę skrótów |
| Języki | niemiecki, angielski, polski, hiszpański: w tej kolejności `--lang xx`, `AXROSS_LANG`, Ustawienia > Język (przełącza od razu), język systemu, w innym razie niemiecki; menu, okna dialogowe, komunikaty, pasek stanu, `--help`, pliki README i teksty sklepowe są przetłumaczone, pliki logów pozostają po angielsku |

## Jeszcze nie zbudowane

**Drzewo** cofania (historia pozostaje liniowa; DESIGN.md, sekcja 5, wyjaśnia dlaczego), wstrzykiwanie języków, historia szukania i „szukanie w zaznaczeniu”, `.gitignore` przy szukaniu w plikach, wtyczki, uzupełnianie, sprawdzanie pisowni, widok szesnastkowy, SFTP.

## Skróty klawiszowe

Ta sama lista jest w aplikacji: **F1** lub Pomoc > Skróty klawiszowe. Używane są klawisze z Notepad++, tam gdzie je ma.

| Klawisze | Działanie |
|---|---|
| Ctrl+N / O / S / Shift+S / W | nowy, otwórz, zapisz, zapisz jako, zamknij kartę |
| Ctrl+Tab / Ctrl+Shift+Tab | następna, poprzednia karta |
| Ctrl+F / H / G, F3 / Shift+F3 | znajdź, zamień, przejdź do wiersza (`wiersz` lub `wiersz:kolumna`), następne / poprzednie trafienie |
| Ctrl+Shift+F | znajdź (i zamień) w plikach |
| Ctrl+Z / Y (Ctrl+Shift+Z) | cofnij, ponów |
| Ctrl+Shift+D, Ctrl+Shift+K | powiel wiersz, usuń wiersz (Ctrl+D to „dodaj następne wystąpienie”) |
| Ctrl+Shift+Up / Down, Alt+Up / Down | przesuń wiersz(e) |
| Ctrl+/ | przełącz komentarz wiersza |
| Tab / Shift+Tab | zwiększ / zmniejsz wcięcie |
| Ctrl+klik, Ctrl+D, Ctrl+Shift+L, Ctrl+Alt+Up / Down | dodaj kursor, dodaj następne wystąpienie, zaznacz wszystkie wystąpienia, kursor powyżej / poniżej |
| Alt+przeciąganie, Alt+Shift+strzałki | zaznaczanie kolumnowe; Esc zostawia jeden kursor |
| Ctrl+F2, F2, Shift+F2, Ctrl+Shift+F2 | przełącz zakładkę, następna, poprzednia, usuń wszystkie |
| Ctrl+M, Ctrl+Shift+M | oznacz wszystkie trafienia, usuń oznaczenia |
| Alt+0, Alt+Shift+0 | zwiń wszystko, rozwiń wszystko |
| `Ctrl+\` | podzielony widok włącz / wyłącz |
| Ctrl+Shift+R, Ctrl+Shift+P | nagraj makro, odtwórz je (Esc zatrzymuje uruchomienie) |
| Alt+Down / Alt+Up | następna / poprzednia zmiana w porównaniu |
| Ctrl+kółko myszy, Ctrl +/-/0 | rozmiar tekstu |
| Ctrl+Q | zakończ (pyta, dopóki coś jest niezapisane) |
| F1 | lista skrótów |

## Aktualizacje, kończenie i pliki wydania

- Aktualizacje to ustawienie (Pomoc › Sprawdź aktualizacje…, także w Informacjach): wyłączone (domyślnie: żadnego zapytania do GitHuba), powiadom o nowej, albo pobieraj i wgrywaj samodzielnie. Działają od następnego uruchomienia; nic nie uruchamia się ponownie samo.
- Wydanie jest przyjmowane tylko, gdy `SHA256SUMS` ma ważny podpis klucza wbudowanego w program, plik zgadza się z sumą, wersja jest nowsza, a nowy program przechodzi `--self-test` (przy tym sam koloruje wiersz kodu).
- `AXROSS_NOTEPAD_NO_UPDATE_CHECK=1` wyłącza sprawdzanie w tle. Programy z `cargo install`, zbudowane ze źródeł i pakiety dystrybucji nigdy nie są zastępowane. Tak samo Flatpak i instalacja przez Scoop: program mówi ci, jak go tam zaktualizować.
- Przy jednym oknie na użytkownika aktualizacja nie rusza działającego okna: ma ono starą wersję, dopóki go nie zamkniesz. Ponowne uruchomienie najpierw zapisuje sesję, także przy wyłączonym przywracaniu sesji, a nowe okno ją przywraca. Jeśli nowy program zawiedzie przy starcie, stary wraca na miejsce i przywraca tę samą sesję.
- Zakończenie pyta, dopóki jest niezapisany tekst, zmiana w porównaniu albo trwający zapis, zamiana lub pobieranie. Niezapisany tekst zostaje na następne uruchomienie, chyba że przywracanie sesji jest wyłączone. SIGTERM, SIGINT, „Zakończ” z Docka macOS i wylogowanie nie pytają; niezapisany tekst leży w kopiach zapasowych (zapisywanych około dwa razy na sekundę). Gdy jest wyłączona, niezapisany tekst pozostawiony bez tego pytania (sygnał, wylogowanie, awaria) jest proponowany przy następnym uruchomieniu; „Zakończ bez zapisywania” go odrzuca.

## Znane ograniczenia

- Programy na macOS nie są podpisane ani notaryzowane: macOS przy pierwszym uruchomieniu prosi o zgodę. Plików nie da się jeszcze otwierać z Findera („Otwórz za pomocą”): otwieraj je z okna lub terminala.
- AppImage wymaga FUSE; bez niego uruchom go z `--appimage-extract-and-run`.
- Aktualizacja i pakiety wydania były sprawdzane tylko testami automatycznymi: nie ma jeszcze opublikowanego wydania.
- Schowek: tylko tekst (bez obrazów i tekstu sformatowanego). Kopiowanie bez zaznaczenia kopiuje cały wiersz, a taki wiersz wkleja się nad wierszem kursora (tylko w tym edytorze: inny program dostaje sam tekst). Wklejanie odrzuca znaki sterujące (NUL, escape, dzwonek ...) i zamienia każde zakończenie wiersza na zakończenie dokumentu. Wklejenie powyżej 1 MiB odbywa się porcjami po kilka milisekund (pisanie czeka, Escape rezygnuje, jedno Cofnij je cofa). Widok ogromnych plików (tylko do odczytu) nie ma zaznaczenia, więc nie można w nim kopiować.
- Zaznaczenie PRIMARY (X11 i Wayland): zaznaczenie zrobione myszą (przeciąganie, podwójne lub potrójne kliknięcie, do 1 M znaków) jest oferowane innym programom do wklejenia środkowym przyciskiem; środkowe *kliknięcie* tutaj wkleja je w miejscu kliknięcia (środkowe *przeciągnięcie* to nadal zaznaczanie kolumnowe). Zaznaczenie zrobione klawiaturą nie jest oferowane, a Shift+Insert wkleja ze schowka, nie z PRIMARY. W Waylandzie potrzebny jest kompozytor, który pozwala klientowi bez fokusu odczytać zaznaczenie zwykłymi protokołami (smithay-clipboard); nie sprawdzone ręcznie.
- Tekst, którego wbudowana czcionka nie potrafi narysować (CJK, arabski, hebrajski, pisma indyjskie, emoji), jest rysowany czcionką z systemu, jeśli ją ma (DejaVu, Noto, czcionki systemowe Windows i macOS, ze stałej listy ścieżek); w przeciwnym razie widać prostokąt. Kolorowe emoji nie są rysowane. Tekst metody wprowadzania jest pokazany w ramce pod kursorem, a nie w wierszu.
- Czytniki ekranu nie widzą jeszcze edytora (adapter dostępności nie przeszedł jeszcze bramki łańcucha dostaw, zob. [DESIGN](DESIGN.md)).
- Przekazanie do działającej instancji w Windows używa folderu skrzynki (odpytywanie, do około 100 ms), a nie nazwanego potoku. Windows i macOS są sprawdzane kompilacją, clippy i testami w CI; ręcznie nie były uruchamiane.
- „Cofnij zamianę” (zamiana w plikach) działa do zamknięcia okna. Dzienniki zostają na 30 dni lub 2 GiB w `replace-backups/` i nie da się ich później przywrócić z interfejsu. Jeśli nie można zapisać wiersza dziennika, plik nie jest zamieniany; jeśli zawiedzie tylko ostatni wiersz, podsumowanie mówi, że cofnięcie dla tego pliku nie zadziała.
- Pliki z kilkoma twardymi dowiązaniami są zapisywane w miejscu (nie atomowo); awaria może zostawić pół zapisany plik obok kopii `.bak`. Cofnięcie takiego pliku po awarii ponownie proponuje przywrócenie.
- Awaria podczas zapisu może zostawić ukryty `.nazwa.axn-*.tmp` obok pliku; następne otwarcie lub zapis w tym folderze usuwa te, które są starsze niż 10 minut, należą do Ciebie i nie są używane.
- Drugie uruchomienie nie uwzględnia `--debug` ani `--new-session`; osobne okna (gdy pierwsze nie odpowiada) mają własną sesję, a niezapisany tekst zakończonego jest proponowany jako karty „odzyskane”.
- Folder jako argument (`axross-notepad FOLDER`) oznacza „zacznij tutaj”: nowa pusta karta, której okna Otwórz i Zapisz jako zaczynają w tym folderze; przejmuje go działające okno i nic nie jest tworzone. Okno starszej kompilacji pokazuje folder jako „to nie jest zwykły plik”.
- `axross-notepad +WIERSZ[:KOL] PLIK` otwiera plik z kursorem w tym miejscu (od 1), także gdy przejmuje go działające okno; duży plik w przeglądarce przechodzi do wiersza. `+` z cyframi to pozycja: plik o takiej nazwie podaj po `--` albo jako `./+5`.
- Otwarcie tysięcy plików naraz ustawia je w kolejce na 4 wątkach roboczych (więcej tylko wtedy, gdy udział sieciowy nie odpowiada); jedno uruchomienie przekazuje najwyżej 10 000 plików.
- Stan wersji przedpremierowych w macOS i Windows jest raz kopiowany do nowych folderów przy pierwszym uruchomieniu (oznacza to `.migrated-from-prerelease`); stare foldery zostają.

## Gdzie co leży

| Co | Gdzie |
|---|---|
| Sesja, kopie zapasowe | Linux `$XDG_STATE_HOME/axross-notepad/` (`~/.local/state/axross-notepad/`), macOS `~/Library/Application Support/axross-notepad/`, Windows `%LOCALAPPDATA%\axross-notepad\`: `session.json`, `backups/` |
| Ustawienia, zapisane makra | Linux `$XDG_CONFIG_HOME/axross-notepad/`, macOS jak wyżej, Windows `%APPDATA%\axross-notepad\`: `settings.json`, `macros.json` |
| Log, crash.log, zrzuty | folder diag (`logs/` pod folderem stanu); `kill -USR1 <pid>` zrzuca każdy wątek |
| Wyjście uruchomienia w tle | `detached.log` w folderze stanu |

## Budowanie i testy

```sh
cargo build --release
cargo test --workspace           # testy jednostkowe, własności i GUI (egui_kittest)
cargo test -p axross-notepad large_file -- --ignored --nocapture   # test 1 GB bez zawieszeń (AXN_LARGE_GB=2 dla więcej)
cargo test -p axross-notepad find_in_files_over -- --ignored --nocapture   # 50 000 plików / 2 GB (AXN_FIF_FILES, AXN_FIF_GB)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots -- --ignored       # obrazy renderowane programowo (także screenshots_i18n: niemiecki, polski, hiszpański)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots_pro -- --ignored   # znajdź w plikach, porównywanie, minimapa, kursory
python3 -I scripts/kit/check_catalogs.py --dir crates/axross-notepad/i18n --src crates/axross-notepad/src --allow crates/axross-notepad/i18n/allow.txt --strict   # cztery języki są kompletne
```

## Łańcuch dostaw i prywatność

- Crates: `security/` zawiera konfigurację bramki i jeden sprawdzony wpis na crate; CI uruchamia bramkę przed każdą kompilacją.
- Kopie wspólnego kodu axross (`diag.rs`, `desktop_entry.rs`, `i18n.rs`, `scripts/kit/kit_sync.py`) są przypięte przez `kit.lock`.
- Nic nie opuszcza komputera. Niezapisany tekst leży tylko w prywatnym folderze stanu. Tekst paniki nigdy nie trafia do crash.log.
