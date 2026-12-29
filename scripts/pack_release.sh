#!/usr/bin/env bash
# Pack a release archive: the program with the licence, the third-party licences, the READMEs and (Linux)
# the desktop entry, the icons, the AppStream data and the man page, in a folder of its own. The program
# is its own highlighting helper: there is no second program to pack.
#
# Usage: scripts/pack_release.sh PROGRAM NAME OUTDIR [linux]
set -euo pipefail

PROGRAM="${1:?usage: pack_release.sh PROGRAM NAME OUTDIR [linux]}"
NAME="${2:?name}"
OUTDIR="${3:?outdir}"
KIND="${4:-}"
HERE="$(cd -- "$(dirname -- "$0")/.." && pwd)"
PKG="$HERE/crates/axross-notepad/packaging"
ID=io.github.c0decave.axross-notepad

STAGE="$(mktemp -d)"
trap 'rm -rf -- "$STAGE"' EXIT
DIR="$STAGE/$NAME"
mkdir -p -- "$DIR" "$OUTDIR"
install -m 0755 -- "$PROGRAM" "$DIR/axross-notepad"
install -m 0644 -- "$HERE/LICENSE" "$DIR/LICENSE"
install -m 0644 -- "$HERE/THIRD_PARTY_LICENSES.md" "$DIR/THIRD_PARTY_LICENSES.md"
install -m 0644 -- "$HERE/README.md" "$DIR/README.md"
install -m 0644 -- "$HERE/docs/README-full.md" "$DIR/README-full.md"
if [ "$KIND" = linux ]; then
    install -m 0644 -- "$PKG/$ID.desktop" "$DIR/$ID.desktop"
    install -m 0644 -- "$PKG/$ID.metainfo.xml" "$DIR/$ID.metainfo.xml"
    install -m 0644 -- "$PKG/icons/hicolor/scalable/apps/$ID.svg" "$DIR/$ID.svg"
    install -m 0644 -- "$PKG/linux/axross-notepad.1" "$DIR/axross-notepad.1"
fi
tar -C "$STAGE" -czf "$OUTDIR/$NAME.tar.gz" "$NAME"
echo ">>> $OUTDIR/$NAME.tar.gz"
tar -tzf "$OUTDIR/$NAME.tar.gz"
