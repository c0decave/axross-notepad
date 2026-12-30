[English](README.md) | [Deutsch](README_de.md) | [Polski](README_pl.md) | **Español**

# axross-notepad

Un editor de texto bonito y rápido en Rust: pestañas, resaltado de sintaxis, archivos enormes, oscuro por defecto.
Núcleo de edición propio (búfer rope, tree-sitter), egui para la ventana.

> Estado: 0.1.0, la primera versión. Las pruebas automáticas se ejecutan en CI en Linux, Windows y macOS; a mano solo se ha ejecutado en Linux (en una pantalla virtual). Todavía no ha habido ninguna actualización de una versión a la siguiente.

![axross-notepad, oscuro, en español](docs/screenshots/dark-es.png)

| Buscar (y reemplazar) en archivos | Preferencias |
|---|---|
| ![Buscar en archivos](docs/screenshots/find-in-files-es.png) | ![Preferencias](docs/screenshots/settings-es.png) |

Más imágenes (interfaz en inglés): [comparación](docs/screenshots/diff-dark.png), [minimapa](docs/screenshots/minimap-dark.png), [varios cursores](docs/screenshots/multicursor-dark.png), [vista dividida](docs/screenshots/split-light.png), [archivo enorme](docs/screenshots/large.png).

## Por qué

- **Oscuro por defecto**, más un tema claro; el mismo aspecto Hallmark que las demás herramientas de axross.
- **Nunca se congela**: cargar, guardar, buscar, analizar, plegar, el minimapa y la comparación se ejecutan en hilos de trabajo; reemplazar todo, las ejecuciones de macros y su deshacer se aplican unos milisegundos por fotograma. Cada fotograma tiene una prueba de presupuesto de tiempo (50 000 archivos / 2 GB, un millón de líneas, medio millón de reemplazos).
- **Buscar y reemplazar en archivos**: selector de carpeta, patrones glob para incluir y excluir, regex / mayúsculas / palabra completa, omisión de binarios y archivos grandes, resultados en vivo agrupados por archivo, una casilla por archivo y por coincidencia con vista previa del texto nuevo, escritura atómica; los archivos abiertos cambian con su propio paso de deshacer.
- **Edición avanzada**: Ctrl+D (siguiente coincidencia), seleccionar todas las coincidencias, selección en columna (Alt+arrastrar), cursores arriba y abajo, macros (grabar, reproducir N veces o hasta el final del archivo, guardar con un nombre), vista dividida (el mismo archivo dos veces o dos archivos, desplazamiento sincronizado), plegado de código, un minimapa en el que se puede hacer clic y arrastrar, marcadores y marcas que siguen tus ediciones.
- **Comparar dos archivos**: lado a lado, líneas y caracteres cambiados marcados, cambio siguiente / anterior, copiar un cambio al otro lado.
- **Archivos enormes**: un registro de 1 GB se abre al instante (vista de solo lectura con índice de líneas), se desplaza y busca en milisegundos; «Editar» lo carga en segundo plano.
- **Resaltado de sintaxis** con tree-sitter: 52 gramáticas (Rust, Python, JS/TS/TSX, C/C++, C#, Java, Go, Swift, Scala, Ruby, PHP, Lua, Haskell, OCaml, Elixir, Zig, Dart, Shell, PowerShell, JSON, YAML, TOML, INI, Markdown, HTML, CSS, SQL, XML y más).
- **Pestañas y restauración de la sesión**: los archivos abiertos, los cursores, el desplazamiento, los marcadores, los pliegues y el *texto sin guardar* vuelven tras reiniciar.
- **Codificaciones y finales de línea**: UTF-8 (+BOM), UTF-16 LE/BE, Windows-1252, ISO-8859-1; LF/CRLF/CR; mostrados, convertidos, nunca con pérdidas.
- **Cuatro idiomas**: alemán, inglés, polaco y español, en la ventana, en la línea de órdenes y en la documentación. Decide el idioma del sistema (si no, alemán); Lo sustituyen, por este orden, `--lang xx`, `AXROSS_LANG` y las preferencias, y las preferencias lo cambian al instante.
- **Ligero y auditado**: cada crate pasa por la puerta de la cadena de suministro de axross; diagnósticos (registro, crash.log, volcado con `kill -USR1`, vigilante de bloqueos); F1 muestra todos los atajos.

## Inicio rápido

```sh
cargo build --release                 # el binario: target/release/axross-notepad
axross-notepad notes.txt src/main.rs  # abrir archivos (la ventana pasa a segundo plano)
axross-notepad +12:5 src/main.rs     # abrir en la línea 12, columna 5
axross-notepad ~/projects             # empezar aquí: pestaña nueva vacía cuyos diálogos empiezan en esa carpeta
axross-notepad -F                     # quedarse en el terminal (--foreground); --debug también registra allí
axross-notepad --new-session          # no restaurar la última sesión
axross-notepad --lang pl              # de, en, pl o es (también AXROSS_LANG=pl)
axross-notepad --install-desktop-entry   # añadir la entrada del menú de aplicaciones y el icono (opcional)
axross-notepad --check-update          # ¿hay una versión más nueva? (pregunta a GitHub solo ahora)
axross-notepad --update                # descargarla, comprobarla e instalarla
```

## Versiones y actualizaciones

- **Descargas** (cuando se publique): Linux x86-64 (AppImage, tar.gz, el programa solo; glibc 2.34 o posterior), macOS universal (DMG, tar.gz), Windows x64 (zip, exe). Un solo programa: es su propio ayudante de resaltado.
- **Firmadas**: las sumas SHA-256 de una versión llevan una firma Ed25519; la versión de macOS no está firmada por Apple ni notarizada.
- **Las actualizaciones están desactivadas** hasta que elijas otra cosa: Ayuda › Buscar actualizaciones…, o `--check-update` / `--update`. Nunca una versión anterior; el programa antiguo se conserva como `.previous` y vuelve si el nuevo no arranca.
- **El texto sin guardar** sobrevive a una actualización: al reiniciar se escribe la sesión, se cierra la ventana y se abre la versión nueva con las mismas pestañas.
- **Salir** (menú, Ctrl+Q) pregunta mientras haya texto sin guardar.

Compilarlo tú mismo o empaquetarlo para una distribución: [PACKAGING.md](PACKAGING.md) (en inglés). Informar de un problema de seguridad: [SECURITY.md](SECURITY.md) (en inglés).

Más: [docs/README-full_es.md](docs/README-full_es.md) (funciones, atajos, archivos, pruebas) y
[docs/DESIGN.md](docs/DESIGN.md) (arquitectura, dependencias, riesgos; en inglés).

Límites conocidos (el portapapeles solo admite texto, aún no hay soporte para lectores de pantalla, el traspaso en Windows usa una carpeta de entrada, deshacer un reemplazo solo hasta cerrar la ventana y más): [docs/README-full_es.md#límites-conocidos](docs/README-full_es.md#límites-conocidos).

Licencia: Apache-2.0. Avisos de cada crate, de las gramáticas y de las fuentes: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
