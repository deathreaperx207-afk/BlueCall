#!/usr/bin/env bash
set -euo pipefail
systemctl --user disable --now bluecall.service 2>/dev/null || true
rm -f "${HOME}/.config/systemd/user/bluecall.service" "${HOME}/.local/bin/bluecall"
systemctl --user daemon-reload
printf 'BlueCall user service and binary removed. Source files were left in place.\n'
