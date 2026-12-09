#!/usr/bin/env bash
# Monta o AppDir do ZashCapture e gera o AppImage.
# Uso: packaging/build-appimage.sh <binário> <versão> <pasta-de-saída>
# Variáveis: APPIMAGETOOL (caminho do appimagetool; padrão: baixa a versão contínua).
set -euo pipefail

BIN="${1:?binário do zashcapture}"
VERSION="${2:?versão (ex.: 0.2.0)}"
OUT="${3:?pasta de saída}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
APPDIR="$WORK/ZashCapture.AppDir"

install -Dm755 "$BIN" "$APPDIR/usr/bin/zashcapture"
install -Dm644 "$ROOT/packaging/zashcapture.desktop" "$APPDIR/usr/share/applications/zashcapture.desktop"
cp "$ROOT/packaging/zashcapture.desktop" "$APPDIR/zashcapture.desktop"
mkdir -p "$APPDIR/usr/share/icons"
cp -r "$ROOT/packaging/icons/hicolor" "$APPDIR/usr/share/icons/"
install -Dm755 "$ROOT/packaging/install-desktop.sh" "$APPDIR/install-desktop.sh"
cp "$ROOT/packaging/icons/hicolor/256x256/apps/zashcapture.png" "$APPDIR/zashcapture.png"
ln -s zashcapture.png "$APPDIR/.DirIcon"
install -Dm644 "$ROOT/LICENSE" "$APPDIR/usr/share/licenses/zashcapture/LICENSE"

cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
if [ "${1:-}" = "--install-desktop" ]; then
  exec "$HERE/install-desktop.sh"
fi
exec "$HERE/usr/bin/zashcapture" "$@"
RUN
chmod +x "$APPDIR/AppRun"

TOOL="${APPIMAGETOOL:-}"
if [ -z "$TOOL" ]; then
  TOOL="$WORK/appimagetool"
  curl -fsSL -o "$TOOL" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  chmod +x "$TOOL"
fi

mkdir -p "$OUT"
# --appimage-extract-and-run: roda sem FUSE (contêineres e runners de CI)
ARCH=x86_64 "$TOOL" --appimage-extract-and-run --no-appstream \
  "$APPDIR" "$OUT/ZashCapture-${VERSION}-x86_64.AppImage"
echo "Gerado: $OUT/ZashCapture-${VERSION}-x86_64.AppImage"
