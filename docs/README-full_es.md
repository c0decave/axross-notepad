[English](README-full.md) | [Deutsch](README-full_de.md) | [Polski](README-full_pl.md) | **Español**

# axross-notepad: el README largo

Versión corta: [../README_es.md](../README_es.md). Diseño: [DESIGN.md](DESIGN.md) (en inglés).

## Qué funciona hoy

| Área | Funciones |
|---|---|
| Pestañas | nueva, abrir, cerrar (pregunta si hay cambios), cerrar con el botón central, Ctrl+Tab, punto de cambios sin guardar, ruta en el cuadro de ayuda |
| Edición | escribir, sangría automática, Tab/Shift+Tab (también sobre líneas), duplicar/eliminar/mover línea, alternar comentario, saltos y borrados por palabra, deshacer/rehacer (las rachas de escritura se unen; los pasos compuestos grandes se deshacen por partes), portapapeles, selección con arrastre y con doble y triple clic, zoom |
| Cursores | Ctrl+clic, Ctrl+D (añadir la siguiente coincidencia), Ctrl+Shift+L (todas las coincidencias), Ctrl+Alt+Up/Down (cursor arriba/abajo), selección en columna con Alt+arrastrar o Alt+Shift+flechas/Inicio/Fin; escribir, pegar (una línea por cursor) y borrar actúan sobre todos |
| Resaltado | tree-sitter, incremental, primero la zona visible; 52 gramáticas; lenguaje por nombre, línea `#!` o la barra de estado |
| Plegado | rangos de plegado del árbol de sintaxis (sangría si no hay gramática), flechas en el margen, una etiqueta con el número de líneas ocultas, Alt+0 plegar todo, Alt+Shift+0 desplegar todo; los pliegues siguen las ediciones y se guardan en la sesión |
| Minimapa | una imagen de todo el texto con los colores de la sintaxis, construida con fragmentos en caché en un hilo de trabajo; clic o arrastre para desplazarse; Ver > Minimapa |
| Vista dividida | el mismo texto dos veces o dos textos, lado a lado o apilados; `Ctrl+\`; desplazamiento sincronizado opcional |
| Marcadores y marcas | Ctrl+F2 alternar, F2 / Shift+F2 siguiente/anterior, lista en el panel de resultados; Ctrl+M marca todas las coincidencias (segundo color de resaltado), Ctrl+Shift+M quita las marcas; todos siguen las ediciones y se guardan en la sesión |
| Buscar en el archivo | Ctrl+F / Ctrl+H, F3 / Shift+F3, regex con `$1`/`${name}`, mayúsculas, palabra completa, recuento en vivo, coincidencias visibles, Marcar todo, cancelar |
| Buscar en archivos | Ctrl+Shift+F: carpeta (selector), globs en `Archivos` y `Omitir` (`*.rs, *.{c,h}`, `src/**`), archivos ocultos, tamaño máximo de archivo, regex/mayúsculas/palabra; resultados agrupados por archivo con contadores en vivo; los archivos binarios y demasiado grandes se omiten y se cuentan; los búferes abiertos se buscan tal como los ves; un clic en una coincidencia la abre |
| Reemplazar en archivos | el texto nuevo se muestra junto a cada coincidencia, una casilla por archivo y por coincidencia, confirmación con dos clics; los archivos del disco se reescriben de forma atómica con su propia codificación y finales de línea (se rechazan si cambiaron desde la búsqueda o tienen finales de línea mezclados); los archivos abiertos cambian en su búfer como un solo paso de deshacer |
| Macros | Ctrl+Shift+R grabar, Ctrl+Shift+P reproducir; ejecutar N veces, ejecutar hasta el final del archivo, guardar con un nombre (`macros.json`), ejecutar desde el menú Macro; se graban como órdenes del editor y se reproducen unos milisegundos por fotograma como un solo paso de deshacer |
| Comparar | menú Comparar: con el archivo del disco, con otra pestaña o con un archivo; lado a lado, líneas y caracteres cambiados marcados, barra de cambios, Alt+Down / Alt+Up, copiar un cambio en cualquier sentido, guardar un lado |
| Codificaciones | UTF-8, UTF-8 BOM, UTF-16 LE/BE (BOM), Windows-1252, ISO-8859-1; detección; «Guardar como» y «Reabrir con» en la barra de estado |
| Finales de línea | LF, CRLF, CR; los archivos mezclados se marcan `LF*`; conversión desde la barra de estado |
| Archivos enormes | vista de solo lectura desde 128 MB (ajuste) con índice de líneas, búsqueda e ir a la línea; «Editar» carga en segundo plano |
| Sesión | pestañas, cursores, desplazamiento, marcadores, marcas, pliegues y texto sin guardar se restauran; escrituras atómicas; se detectan los cambios externos |
| Aspecto | oscuro (por defecto) y claro, colores de sintaxis conformes con WCAG-AA, barra de estado plana, icono de ventana, id de la aplicación; F1 muestra la lista de atajos |
| Idiomas | alemán, inglés, polaco, español: por este orden `--lang xx`, `AXROSS_LANG`, Preferencias > Idioma (cambia al instante), el idioma del sistema, si no alemán; menús, diálogos, avisos, barra de estado, `--help`, los README y los textos de tienda están traducidos, los archivos de registro siguen en inglés |

## Aún no construido

El **árbol** de deshacer (el historial sigue siendo lineal; la sección 5 de DESIGN.md explica por qué), inyecciones de lenguaje, historial de búsqueda y «buscar en la selección», `.gitignore` al buscar en archivos, complementos, autocompletado, corrector ortográfico, vista hexadecimal, SFTP.

## Atajos de teclado

La misma lista está en la aplicación: **F1** o Ayuda > Atajos de teclado. Se usan las teclas de Notepad++ donde las tiene.

| Teclas | Acción |
|---|---|
| Ctrl+N / O / S / Shift+S / W | nuevo, abrir, guardar, guardar como, cerrar pestaña |
| Ctrl+Tab / Ctrl+Shift+Tab | pestaña siguiente, anterior |
| Ctrl+F / H / G, F3 / Shift+F3 | buscar, reemplazar, ir a la línea (`línea` o `línea:columna`), coincidencia siguiente / anterior |
| Ctrl+Shift+F | buscar (y reemplazar) en archivos |
| Ctrl+Z / Y (Ctrl+Shift+Z) | deshacer, rehacer |
| Ctrl+Shift+D, Ctrl+Shift+K | duplicar línea, eliminar línea (Ctrl+D es «añadir la siguiente coincidencia») |
| Ctrl+Shift+Up / Down, Alt+Up / Down | mover línea(s) |
| Ctrl+/ | alternar comentario de línea |
| Tab / Shift+Tab | aumentar / reducir sangría |
| Ctrl+clic, Ctrl+D, Ctrl+Shift+L, Ctrl+Alt+Up / Down | añadir un cursor, añadir la siguiente coincidencia, seleccionar todas las coincidencias, cursor arriba / abajo |
| Alt+arrastrar, Alt+Shift+flechas | selección en columna; Esc deja un solo cursor |
| Ctrl+F2, F2, Shift+F2, Ctrl+Shift+F2 | alternar marcador, siguiente, anterior, quitar todos |
| Ctrl+M, Ctrl+Shift+M | marcar todas las coincidencias, quitar las marcas |
| Alt+0, Alt+Shift+0 | plegar todo, desplegar todo |
| `Ctrl+\` | vista dividida activar / desactivar |
| Ctrl+Shift+R, Ctrl+Shift+P | grabar una macro, reproducirla (Esc detiene una ejecución) |
| Alt+Down / Alt+Up | siguiente / anterior cambio en una comparación |
| Ctrl+rueda, Ctrl +/-/0 | tamaño del texto |
| Ctrl+Q | salir (pregunta mientras haya algo sin guardar) |
| F1 | la lista de atajos |

## Actualizaciones, salida y archivos de una versión

- Las actualizaciones son un ajuste (Ayuda › Buscar actualizaciones…, también en Acerca de): desactivadas (por defecto: ninguna petición a GitHub), avisar cuando salga una, o descargar e instalar solas. Tienen efecto en el siguiente inicio; nada se reinicia por sí solo.
- Una versión solo se acepta si `SHA256SUMS` lleva una firma válida de la clave incluida en el programa, el archivo coincide con su suma, la versión es más nueva y el programa nuevo supera `--self-test` (en él resalta una línea de código por sí mismo).
- `AXROSS_NOTEPAD_NO_UPDATE_CHECK=1` detiene las comprobaciones en segundo plano. Las instalaciones de `cargo install`, las compilaciones desde el código y los paquetes de distribución nunca se sustituyen. Lo mismo con el Flatpak y una instalación con Scoop: el programa te dice cómo actualizarlo allí.
- Con una ventana por usuario, una actualización no toca la ventana abierta: sigue con la versión antigua hasta que la cierres. Al reiniciar se guarda antes la sesión, también con «Restaurar la sesión» desactivado, y la ventana nueva la restaura. Si el programa nuevo falla al arrancar, se devuelve el antiguo, que restaura la misma sesión.
- Salir pregunta mientras haya texto sin guardar, un cambio en una comparación o un guardado, reemplazo o descarga en marcha. El texto sin guardar se conserva para el próximo inicio salvo que «Restaurar la sesión» esté desactivado. SIGTERM, SIGINT, «Salir» del Dock de macOS y el cierre de sesión no preguntan; el texto sin guardar está en las copias de seguridad (escritas unas dos veces por segundo). Con esa opción desactivada, el texto sin guardar que quedó sin esa pregunta (una señal, un cierre de sesión, un fallo) se ofrece en el siguiente inicio; «Salir sin guardar» lo descarta.

## Límites conocidos

- Los programas de macOS no están firmados ni notarizados: macOS pide tu permiso en el primer inicio. Todavía no se pueden abrir archivos desde el Finder («Abrir con»): ábrelos desde la ventana o el terminal.
- El AppImage necesita FUSE; sin él, ejecútalo con `--appimage-extract-and-run`.
- La actualización y los paquetes solo se han probado con pruebas automáticas: aún no hay ninguna versión publicada.
- Portapapeles: solo texto (sin imágenes ni texto con formato). Copiar sin selección copia la línea entera, y esa línea se pega encima de la línea del cursor (solo dentro de este editor: otro programa recibe solo el texto). Pegar descarta los caracteres de control (NUL, escape, campana ...) y convierte cada final de línea al del documento. Un pegado de más de 1 MiB se hace en porciones de unos milisegundos (escribir espera, Escape lo abandona, un Deshacer lo revierte). La vista de archivos enormes (solo lectura) no tiene selección, así que no puede copiar.
- Selección PRIMARY (X11 y Wayland): una selección hecha con el ratón (arrastre, doble o triple clic, hasta 1 M de caracteres) se ofrece a otros programas para pegar con el botón central; un *clic* central aquí la pega donde se hace clic (un *arrastre* central sigue siendo la selección en columna). Una selección hecha con el teclado no se ofrece, y Shift+Insert pega el portapapeles, no PRIMARY. En Wayland hace falta un compositor que deje a un cliente sin foco leer la selección con los protocolos habituales (smithay-clipboard); no probado a mano aquí.
- El texto que la fuente incorporada no sabe dibujar (CJK, árabe, hebreo, escrituras índicas, emoji) se dibuja con un archivo de fuente del sistema si lo hay (DejaVu, Noto, fuentes del sistema de Windows y macOS, de una lista fija de rutas); si no, aparece un recuadro. Los emoji en color no se dibujan. El texto de un método de entrada se muestra en un recuadro bajo el cursor, no dentro de la línea.
- Los lectores de pantalla aún no ven el editor (el adaptador de accesibilidad no ha pasado la puerta de la cadena de suministro, véase [DESIGN](DESIGN.md)).
- El traspaso a la instancia en marcha en Windows usa una carpeta de entrada (sondeo, de hasta unos 100 ms), no una tubería con nombre. Windows y macOS se comprueban con la compilación, clippy y las pruebas de CI; no se han ejecutado a mano.
- «Deshacer reemplazo» (reemplazar en archivos) funciona hasta que se cierra la ventana. Los diarios permanecen 30 días o 2 GiB en `replace-backups/` y después no se pueden restaurar desde la interfaz. Si no se puede escribir una línea del diario, el archivo no se reemplaza; si solo falla la última línea, el resumen dice que deshacer no funcionará para ese archivo.
- Los archivos con varios enlaces duros se escriben en su sitio (no de forma atómica); un fallo puede dejar un archivo a medio escribir junto a una copia `.bak`. Deshacer un archivo así tras un fallo vuelve a ofrecer la restauración.
- Un fallo durante un guardado puede dejar un `.nombre.axn-*.tmp` oculto junto al archivo; la siguiente apertura o guardado en esa carpeta elimina los que tienen más de 10 minutos, son tuyos y no están en uso.
- Un segundo inicio no respeta `--debug` ni `--new-session`; las ventanas separadas (cuando la primera no responde) conservan su propia sesión, y el texto sin guardar de una que terminó se ofrece como pestañas «recuperadas».
- Una carpeta como argumento (`axross-notepad CARPETA`) significa «empezar aquí»: una pestaña nueva vacía cuyos diálogos Abrir y Guardar como empiezan allí; la ventana en marcha la recibe y no se crea nada. Una ventana de una compilación anterior muestra la carpeta como «no es un archivo normal».
- `axross-notepad +LÍNEA[:COL] ARCHIVO` abre el archivo con el cursor ahí (desde 1), también cuando lo recibe la ventana ya abierta; un archivo grande en el visor salta a la línea. `+` seguido de cifras es una posición: un archivo que se llame así va después de `--` o como `./+5`.
- Abrir miles de archivos a la vez los pone en cola en 4 hilos de trabajo (más solo cuando un recurso compartido no responde); un inicio reenvía como máximo 10 000 archivos.
- El estado de las versiones previas en macOS y Windows se copia una vez a las carpetas nuevas en el primer inicio (`.migrated-from-prerelease` lo marca); las carpetas antiguas se quedan.

## Dónde está cada cosa

| Qué | Dónde |
|---|---|
| Sesión, copias de seguridad | Linux `$XDG_STATE_HOME/axross-notepad/` (`~/.local/state/axross-notepad/`), macOS `~/Library/Application Support/axross-notepad/`, Windows `%LOCALAPPDATA%\axross-notepad\`: `session.json`, `backups/` |
| Ajustes, macros guardadas | Linux `$XDG_CONFIG_HOME/axross-notepad/`, macOS como arriba, Windows `%APPDATA%\axross-notepad\`: `settings.json`, `macros.json` |
| Registro, crash.log, volcados | la carpeta de diag (`logs/` bajo la carpeta de estado); `kill -USR1 <pid>` vuelca todos los hilos |
| Salida de un inicio en segundo plano | `detached.log` en la carpeta de estado |

## Compilar y probar

```sh
cargo build --release
cargo test --workspace           # pruebas unitarias, de propiedades y de GUI (egui_kittest)
cargo test -p axross-notepad large_file -- --ignored --nocapture   # prueba de 1 GB sin congelarse (AXN_LARGE_GB=2 para más)
cargo test -p axross-notepad find_in_files_over -- --ignored --nocapture   # 50 000 archivos / 2 GB (AXN_FIF_FILES, AXN_FIF_GB)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots -- --ignored       # imágenes renderizadas por software (también screenshots_i18n: alemán, polaco, español)
AXN_SCREENSHOTS=docs/screenshots cargo test -p axross-notepad screenshots_pro -- --ignored   # buscar en archivos, comparar, minimapa, cursores
python3 -I scripts/kit/check_catalogs.py --dir crates/axross-notepad/i18n --src crates/axross-notepad/src --allow crates/axross-notepad/i18n/allow.txt --strict   # los cuatro idiomas están completos
```

## Cadena de suministro y privacidad

- Crates: `security/` tiene la configuración de la puerta y una entrada revisada por crate; CI ejecuta la puerta antes de cualquier compilación.
- Las copias de código compartido de axross (`diag.rs`, `desktop_entry.rs`, `i18n.rs`, `scripts/kit/kit_sync.py`) están fijadas por `kit.lock`.
- Nada sale del equipo. El texto sin guardar vive solo en la carpeta de estado privada. El texto de un pánico nunca llega a crash.log.
