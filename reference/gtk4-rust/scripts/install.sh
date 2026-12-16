#!/usr/bin/env bash
# Installs BlueCall without a package manager.
#
#   ./install.sh                 install for the current user, under ~/.local
#   sudo ./install.sh --system   install for all users, under /usr/local
#
# Options:
#   --no-autostart   do not start BlueCall at login
#   --prefix DIR     install under DIR instead (per-user installs only)
#
# On Fedora the RPM is the better choice: it pulls in the runtime
# dependencies and is updated and removed by dnf. This script only copies
# files; it changes no Bluetooth, PipeWire or WirePlumber configuration and
# installs no service. Remove everything again with ./uninstall.sh.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
system=0
autostart=1
prefix=""
while [ $# -gt 0 ]; do
    case "$1" in
        --system) system=1 ;;
        --no-autostart) autostart=0 ;;
        --prefix) prefix="${2:?--prefix needs a directory}"; shift ;;
        -h|--help) sed -n '2,14p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "install: unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [ "$system" = 1 ]; then
    [ "$(id -u)" -eq 0 ] || { echo "install: --system needs root (use sudo)" >&2; exit 1; }
    [ -z "$prefix" ] || { echo "install: --prefix cannot be combined with --system" >&2; exit 2; }
    prefix=/usr/local
    autostart_dir=/etc/xdg/autostart
    defaults_dir=/etc/bluecall
else
    if [ "$(id -u)" -eq 0 ]; then
        echo "install: run this as your normal user, or pass --system to install for everyone" >&2
        exit 1
    fi
    prefix="${prefix:-$HOME/.local}"
    autostart_dir="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
    defaults_dir=""
fi

# The files are next to this script in the portable archive (bin/, share/)
# and under packaging/ in the source tree.
find_first() { for candidate in "$@"; do [ -e "$candidate" ] && { echo "$candidate"; return; }; done; return 1; }
binary="$(find_first "${BLUECALL_BINARY:-}" "$here/bin/bluecall" "$here/../bin/bluecall" \
    "${CARGO_TARGET_DIR:-$here/../target}/release/bluecall")" || {
    echo "install: no bluecall binary found; build it first with: cargo build --release" >&2
    exit 1
}
assets="$(find_first "$here/share/bluecall" "$here/../share/bluecall" "$here/../packaging")" || {
    echo "install: the desktop files and icons are missing next to this script" >&2
    exit 1
}
docs="$(find_first "$here/share/doc/bluecall" "$here/../share/doc/bluecall" "$here/..")"

echo "Installing BlueCall under $prefix"
install -Dm0755 "$binary" "$prefix/bin/bluecall"
install -Dm0755 "$assets/bluecall-diagnose" "$prefix/bin/bluecall-diagnose"
for icon in bluecall bluecall-attention; do
    install -Dm0644 "$assets/icons/$icon.svg" \
        "$prefix/share/icons/hicolor/scalable/apps/$icon.svg"
done
# The documentation keeps the layout of the source tree so that the links
# between the files keep working.
for doc in README.md LICENSE LICENSE.dependencies docs/*.md docs/screenshots/*.png; do
    for source_doc in "$docs"/$doc; do
        [ -f "$source_doc" ] || continue
        install -Dm0644 "$source_doc" "$prefix/share/doc/bluecall/${source_doc#"$docs"/}"
    done
done

# Desktop entries name the program by its full path: the session that starts
# them does not necessarily have $prefix/bin in its PATH.
sed_prefix="$(printf '%s' "$prefix" | sed 's/[&|\\]/\\&/g')"
desktop_entry() { # desktop_entry <source> <destination>
    install -d "$(dirname "$2")"
    sed "s|^Exec=bluecall|Exec=\"$sed_prefix/bin/bluecall\"|" "$1" > "$2"
    chmod 0644 "$2"
}
desktop_entry "$assets/bluecall.desktop" "$prefix/share/applications/bluecall.desktop"
if [ "$autostart" = 1 ]; then
    desktop_entry "$assets/bluecall-autostart.desktop" "$autostart_dir/bluecall.desktop"
else
    echo "Not starting at login (--no-autostart). You can turn it on later in BlueCall's settings."
fi
if [ -n "$defaults_dir" ] && [ ! -e "$defaults_dir/settings.json" ]; then
    install -Dm0644 "$assets/defaults/settings.json" "$defaults_dir/settings.json"
fi

command -v gtk-update-icon-cache >/dev/null 2>&1 \
    && gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true
command -v update-desktop-database >/dev/null 2>&1 \
    && update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true

# Report what the system still needs. Nothing is installed or changed here.
missing="$(ldd "$prefix/bin/bluecall" 2>/dev/null | awk '$2 == "=>" && /not found/ {print $1}' | sort -u)"
if [ -n "$missing" ]; then
    echo
    echo "These libraries are missing; BlueCall will not start without them:"
    echo "$missing" | sed 's/^/    /'
    echo "On Fedora: sudo dnf install gtk4 gtk4-layer-shell pipewire-libs"
fi
if ! [ -x /usr/libexec/bluetooth/obexd ] && ! command -v obexd >/dev/null 2>&1; then
    echo
    echo "obexd was not found: contacts and call history need it."
    echo "On Fedora: sudo dnf install bluez-obexd"
fi
case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) echo; echo "Note: $prefix/bin is not in your PATH; run BlueCall as $prefix/bin/bluecall" ;;
esac

echo
echo "Done. Start BlueCall from the application menu, or run:"
echo "    $prefix/bin/bluecall"
echo "It lives in the system tray. Check your setup with:"
echo "    $prefix/bin/bluecall-diagnose"
