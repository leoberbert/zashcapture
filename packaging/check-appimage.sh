#!/usr/bin/env bash
# Smoke-test the real bundle without writing to the user's desktop directories.
set -euo pipefail
IMAGE="$(realpath "${1:?AppImage}")"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
export XDG_DATA_HOME="$WORK/share"
"$IMAGE" --appimage-extract-and-run --install-desktop
ENTRY="$XDG_DATA_HOME/applications/zashcapture.desktop"
test -s "$ENTRY"
grep -Fx 'Icon=zashcapture' "$ENTRY"
grep -Fx 'StartupWMClass=zashcapture' "$ENTRY"
for size in 16 32 48 64 128 256 512; do
  test -s "$XDG_DATA_HOME/icons/hicolor/${size}x${size}/apps/zashcapture.png"
done
if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$ENTRY"
fi
"$IMAGE" --appimage-extract-and-run --self-test "$WORK/self-test.json"
# This mode has three independent steps; all must pass.
test "$(grep -c '"passed": true' "$WORK/self-test.json")" = 3
! grep -q '"passed": false' "$WORK/self-test.json"
# Unlike --self-test, normal startup exercises the window mapping and input loop.
# The app must remain open until the smoke test deliberately terminates it.
set +e
timeout --signal=TERM 3s "$IMAGE" --appimage-extract-and-run > "$WORK/startup.log" 2>&1
STATUS=$?
set -e
if [ "$STATUS" -ne 124 ]; then
  cat "$WORK/startup.log" >&2
  printf 'Inicialização normal encerrou prematuramente (status %s)\\n' "$STATUS" >&2
  exit 1
fi
printf 'AppImage: integração do desktop e autoteste OK\n'
