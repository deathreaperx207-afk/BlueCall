#!/usr/bin/env bash
# BlueCall installer.
#
# Preferred: install the RPM (system-wide)   : sudo dnf install ./bluecall-*.rpm
# Fallback  : user-local install (no root)   : ./scripts/install.sh --user
#
# This script implements the user-local fallback: installs the binary, icons,
# the user systemd unit and the settings .desktop entry under $HOME.
set -euo pipefail

MODE="${1:---user}"
SRC_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${BLUECALL_BIN:-$SRC_DIR/target/release/bluecall}"

if [[ "$MODE" == "--user" ]]; then
  PREFIX="$HOME/.local"
  SYSTEMD_DIR="$HOME/.config/systemd/user"
  AUTOSTART_OPT="--user"
else
  echo "For the system-wide RPM install use: sudo dnf install ./bluecall-*.rpm"
  echo "This script only performs the user-local fallback."
  exit 1
fi

[[ -x "$BIN" ]] || { echo "error: $BIN missing — run 'cargo build --release' first"; exit 1; }
[[ "$(id -u)" -ne 0 ]] || { echo "error: do not run this as root"; exit 1; }

echo "Installing BlueCall (user-local) → $PREFIX"
install -Dm755 "$BIN" "$PREFIX/bin/bluecall"
install -Dm644 "$SRC_DIR/assets/icons/scalable/apps/bluecall.svg" \
  "$PREFIX/share/icons/hicolor/scalable/apps/bluecall.svg"
install -Dm644 "$SRC_DIR/assets/icons/64x64/apps/bluecall.png" \
  "$PREFIX/share/icons/hicolor/64x64/apps/bluecall.png"
install -Dm644 "$SRC_DIR/assets/icons/scalable/status/bluecall-tray.svg" \
  "$PREFIX/share/icons/hicolor/scalable/status/bluecall-tray.svg"
install -Dm644 "$SRC_DIR/assets/icons/64x64/status/bluecall-tray.png" \
  "$PREFIX/share/icons/hicolor/64x64/status/bluecall-tray.png"
install -Dm644 "$SRC_DIR/packaging/bluecall-settings.desktop" \
  "$PREFIX/share/applications/bluecall-settings.desktop"
install -Dm644 "$SRC_DIR/packaging/bluecall.service" "$SYSTEMD_DIR/bluecall.service"

# Fix the Exec path in the user unit to point at the user-local binary.
sed -i "s|ExecStart=/usr/bin/bluecall|ExecStart=$PREFIX/bin/bluecall|" "$SYSTEMD_DIR/bluecall.service"

systemctl --user daemon-reload || true
if [[ "${1:-}" != "--no-autostart" ]]; then
  systemctl --user enable --now bluecall.service || true
  echo "Enabled: systemctl --user status bluecall"
else
  echo "Autostart skipped (--no-autostart). Start later with:"
  echo "  systemctl --user enable --now bluecall.service"
fi

echo "Done. Run 'bluecall --diagnose' to verify prerequisites."
