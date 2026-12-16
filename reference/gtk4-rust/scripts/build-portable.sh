#!/usr/bin/env bash
# Builds the release binary and packs the portable archive:
#
#   bluecall-<version>-linux-<arch>.tar.gz
#     bluecall-<version>-linux-<arch>/
#       bin/bluecall                 the release binary
#       share/bluecall/...           desktop entries, icons, defaults, diagnose script
#       share/doc/bluecall/...       README, guides, licences
#       install.sh, uninstall.sh
#
#   scripts/build-portable.sh [output-dir]      (default: ./dist)
#
# "Portable" means no package manager is needed; the binary still links
# against the system's GTK 4, gtk4-layer-shell and PipeWire libraries.
# Set BLUECALL_BINARY to pack an existing release binary instead of building.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="$(mkdir -p "${1:-$root/dist}" && cd "${1:-$root/dist}" && pwd)"
cd "$root"

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
name="bluecall-$version-linux-$(uname -m)"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(stat -c %Y Cargo.lock)}"

binary="${BLUECALL_BINARY:-}"
if [ -z "$binary" ]; then
    cargo build --release --locked
    binary="${CARGO_TARGET_DIR:-$root/target}/release/bluecall"
fi
[ -x "$binary" ] || { echo "build-portable: $binary is not an executable" >&2; exit 1; }
[ -f LICENSE.dependencies ] || { echo "build-portable: run scripts/build-rpm.sh first (it writes LICENSE.dependencies)" >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
dest="$stage/$name"
install -Dm0755 "$binary" "$dest/bin/bluecall"
install -Dm0755 packaging/bluecall-diagnose "$dest/share/bluecall/bluecall-diagnose"
install -Dm0644 packaging/bluecall.desktop "$dest/share/bluecall/bluecall.desktop"
install -Dm0644 packaging/bluecall-autostart.desktop "$dest/share/bluecall/bluecall-autostart.desktop"
install -Dm0644 packaging/defaults/settings.json "$dest/share/bluecall/defaults/settings.json"
install -Dm0644 -t "$dest/share/bluecall/icons" packaging/icons/*.svg
install -Dm0644 -t "$dest/share/doc/bluecall" README.md LICENSE LICENSE.dependencies
install -Dm0644 -t "$dest/share/doc/bluecall/docs" docs/*.md
install -Dm0644 -t "$dest/share/doc/bluecall/docs/screenshots" docs/screenshots/*.png
install -Dm0755 -t "$dest" scripts/install.sh scripts/uninstall.sh

tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
    -C "$stage" -cf - "$name" | gzip -n -9 > "$out/$name.tar.gz"
echo "build-portable: $out/$name.tar.gz"
