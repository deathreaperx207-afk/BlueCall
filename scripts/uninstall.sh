#!/usr/bin/env bash
# BlueCall uninstaller (user-local fallback install).
# For the RPM install use: sudo dnf remove bluecall
set -euo pipefail

echo "Stopping BlueCall…"
systemctl --user disable --now bluecall.service 2>/dev/null || true
pkill -x bluecall 2>/dev/null || true

rm -f "$HOME/.config/systemd/user/bluecall.service"
systemctl --user daemon-reload 2>/dev/null || true
rm -f "$HOME/.config/autostart/bluecall.desktop"

rm -f "$HOME/.local/bin/bluecall"
rm -f "$HOME/.local/share/icons/hicolor/scalable/apps/bluecall.svg"
rm -f "$HOME/.local/share/icons/hicolor/64x64/apps/bluecall.png"
rm -f "$HOME/.local/share/icons/hicolor/scalable/status/bluecall-tray.svg"
rm -f "$HOME/.local/share/icons/hicolor/64x64/status/bluecall-tray.png"
rm -f "$HOME/.local/share/applications/bluecall-settings.desktop"

rm -rf "$HOME/.config/bluecall"

echo "BlueCall removed."
