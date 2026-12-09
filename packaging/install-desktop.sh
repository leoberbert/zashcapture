#!/bin/sh
# Invoked from AppRun with --install-desktop; never installs on ordinary startup.
set -eu
: "${APPIMAGE:?Execute o AppImage com --install-desktop}"
HERE="$(dirname "$(readlink -f "$0")")"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$DATA/applications" "$DATA/icons/hicolor"
cp -R "$HERE/usr/share/icons/hicolor/." "$DATA/icons/hicolor/"
# Desktop Exec quoting differs from shell quoting; percent introduces field codes.
EXE=$(printf '%s' "$APPIMAGE" | sed 's/\\/\\\\\\\\/g; s/"/\\\\"/g; s/`/\\\\`/g; s/\$/\\\\$/g; s/%/%%/g')
case "$APPIMAGE" in *'
'*) echo 'Caminho do AppImage não pode conter quebra de linha.' >&2; exit 1;; esac
{
  printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=ZashCapture' 'Comment=Captura, anotação e gravação de tela'
  printf 'Exec="%s" --appimage-extract-and-run\n' "$EXE"
  printf '%s\n' 'Icon=zashcapture' 'Terminal=false' 'Categories=Graphics;Utility;' 'StartupWMClass=zashcapture'
} > "$DATA/applications/zashcapture.desktop"
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$DATA/applications"; fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -f -t "$DATA/icons/hicolor"; fi
printf 'Atalho e ícone instalados em %s. Mantenha o AppImage neste caminho.\n' "$DATA"
