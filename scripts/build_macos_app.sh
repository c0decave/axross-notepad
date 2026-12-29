#!/usr/bin/env bash
# Build axross-notepad.app and a DMG holding it (and the licences). The program is its own
# highlighting helper: the bundle holds one program.
#
# Usage: scripts/build_macos_app.sh PROGRAM VERSION OUTDIR [NAME]
#   PROGRAM  the macOS program (arm64, x86_64 or a universal one)
#   VERSION  0.1.0
#   OUTDIR   where axross-notepad.app and NAME.dmg go
#   NAME     the DMG's name (default axross-notepad-VERSION-macos)
# APP_ONLY=1 builds the .app alone (no hdiutil: for a check on any system).
set -euo pipefail

PROGRAM="${1:?usage: build_macos_app.sh PROGRAM VERSION OUTDIR [NAME]}"
VERSION="${2:?version}"
OUTDIR="${3:?outdir}"
NAME="${4:-axross-notepad-$VERSION-macos}"
HERE="$(cd -- "$(dirname -- "$0")/.." && pwd)"
PKG="$HERE/crates/axross-notepad/packaging"
ID=io.github.c0decave.axross-notepad

APP="$OUTDIR/axross-notepad.app"
rm -rf -- "$APP"
mkdir -p -- "$APP/Contents/MacOS" "$APP/Contents/Resources"
install -m 0755 -- "$PROGRAM" "$APP/Contents/MacOS/axross-notepad"
install -m 0644 -- "$HERE/LICENSE" "$APP/Contents/Resources/LICENSE"
install -m 0644 -- "$HERE/THIRD_PARTY_LICENSES.md" "$APP/Contents/Resources/THIRD_PARTY_LICENSES.md"
install -m 0644 -- "$PKG/icons/$ID.icns" "$APP/Contents/Resources/axross-notepad.icns"
sed -e "s/@VERSION@/$VERSION/g" -- "$PKG/macos/Info.plist" > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
echo ">>> $APP"
if [ "${APP_ONLY:-0}" = 1 ]; then
    exit 0
fi
STAGE="$(mktemp -d)"
cp -R -- "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
cp -- "$HERE/LICENSE" "$STAGE/LICENSE"
cp -- "$HERE/THIRD_PARTY_LICENSES.md" "$STAGE/THIRD_PARTY_LICENSES.md"
hdiutil create -volname "axross-notepad $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$OUTDIR/$NAME.dmg"
rm -rf -- "$STAGE"
echo ">>> $OUTDIR/$NAME.dmg"
