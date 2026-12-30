# Packaging axross-notepad

For distributions that build from source. Our own releases are built by `.github/workflows/release.yml`
([docs/RELEASING.md](docs/RELEASING.md)).

## Licence

Apache-2.0 ([LICENSE](LICENSE)). The crates linked in, the grammars and the fonts:
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

## Build

```sh
cargo build --release --locked -p axross-notepad --no-default-features --features system-certs
# target/release/axross-notepad
```

- Rust 1.95 or later, a C compiler (the grammars are C).
- One program. It runs itself as the highlighting helper (`--highlight-helper`): do not ship
  `axn-highlight-helper`, which only the tests use.
- Features: `updater` (default) and `webpki-roots` (default). Without `updater` the program never asks GitHub and
  says the package manager updates it; `system-certs` uses the system's certificate store. Alternatively keep the
  defaults and install the empty file `/etc/axross-notepad/no-update-check`. A Flatpak (a program below `/app` with
  `FLATPAK_ID`) and a Scoop install are recognised by themselves and never replaced.
- Run-time libraries are loaded by name: libxkbcommon, libwayland-client or libX11/libxcb/libXcursor/libXi, and
  OpenGL (libGL or libEGL).

## Files to install

| File (under `crates/axross-notepad/packaging/`) | Goes to |
|---|---|
| (the built program) | `/usr/bin/axross-notepad` |
| `io.github.c0decave.axross-notepad.desktop` | `/usr/share/applications/` |
| `io.github.c0decave.axross-notepad.metainfo.xml` | `/usr/share/metainfo/` |
| `icons/hicolor/` | `/usr/share/icons/hicolor/` |
| `linux/axross-notepad.1` | `/usr/share/man/man1/` |

## Check

`axross-notepad --self-test` prints `axross-notepad VERSION ok` only when highlighting works.
