#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
UNIT_DIR="${HOME}/.config/systemd/user"
install -d "$BIN_DIR" "$UNIT_DIR"
if [[ ! -x "$ROOT/target/release/bluecall" ]]; then
  (cd "$ROOT" && cargo build --release)
fi
install -m 0755 "$ROOT/target/release/bluecall" "$BIN_DIR/bluecall"
install -m 0644 "$ROOT/packaging/bluecall.service" "$UNIT_DIR/bluecall.service"
systemctl --user daemon-reload
systemctl --user enable --now bluecall.service
printf 'BlueCall installed and enabled for this user. Run: %s/bluecall doctor\n' "$BIN_DIR"
