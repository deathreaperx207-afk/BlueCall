#!/usr/bin/env bash
# Removes a BlueCall installation made by install.sh.
#
#   ./uninstall.sh                 remove the per-user installation (~/.local)
#   sudo ./uninstall.sh --system   remove the system-wide one (/usr/local)
#
# Options:
#   --prefix DIR   the directory given to install.sh --prefix
#   --purge        also delete your BlueCall settings and cached phonebook
#                  (per-user data of the user running the script)
#
# If you installed the RPM, use `sudo dnf remove bluecall` instead.
set -euo pipefail

system=0
purge=0
prefix=""
while [ $# -gt 0 ]; do
    case "$1" in
        --system) system=1 ;;
        --purge) purge=1 ;;
        --prefix) prefix="${2:?--prefix needs a directory}"; shift ;;
        -h|--help) sed -n '2,12p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "uninstall: unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [ "$system" = 1 ]; then
    [ "$(id -u)" -eq 0 ] || { echo "uninstall: --system needs root (use sudo)" >&2; exit 1; }
    prefix=/usr/local
    autostart_dir=/etc/xdg/autostart
else
    if [ "$(id -u)" -eq 0 ]; then
        echo "uninstall: run this as the user who installed BlueCall, or pass --system" >&2
        exit 1
    fi
    prefix="${prefix:-$HOME/.local}"
    autostart_dir="${XDG_CONFIG_HOME:-$HOME/.config}/autostart"
    # Stop the running instance of this user, if there is one.
    if [ -x "$prefix/bin/bluecall" ]; then
        "$prefix/bin/bluecall" --quit >/dev/null 2>&1 || true
    fi
fi

echo "Removing BlueCall from $prefix"
rm -f "$prefix/bin/bluecall" "$prefix/bin/bluecall-diagnose" \
    "$prefix/share/applications/bluecall.desktop" \
    "$prefix/share/icons/hicolor/scalable/apps/bluecall.svg" \
    "$prefix/share/icons/hicolor/scalable/apps/bluecall-attention.svg"
rm -rf "$prefix/share/doc/bluecall"
# Directories that install.sh created and that are empty now; anything else
# in them is left alone, and so is the prefix itself.
if [ -d "$prefix" ]; then
    (cd "$prefix" && rmdir -p --ignore-fail-on-non-empty \
        share/icons/hicolor/scalable/apps share/applications share/doc bin 2>/dev/null) || true
fi

# Only remove an autostart entry that points at this installation: with the
# RPM installed too, the user's entry may be an override of the system one.
entry="$autostart_dir/bluecall.desktop"
if [ -f "$entry" ] && grep -q "^Exec=\"\{0,1\}$prefix/bin/bluecall" "$entry"; then
    rm -f "$entry"
fi
if [ "$system" = 1 ]; then
    if [ -f /etc/bluecall/settings.json ]; then
        echo "Keeping /etc/bluecall/settings.json (administrator defaults); delete it by hand if unwanted."
    fi
fi

command -v gtk-update-icon-cache >/dev/null 2>&1 \
    && gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" 2>/dev/null || true
command -v update-desktop-database >/dev/null 2>&1 \
    && update-desktop-database -q "$prefix/share/applications" 2>/dev/null || true

if [ "$purge" = 1 ]; then
    if [ "$(id -u)" -eq 0 ]; then
        echo "Not purging personal data as root; run ./uninstall.sh --purge as the user instead."
    else
        rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/bluecall" "${XDG_CACHE_HOME:-$HOME/.cache}/bluecall"
        rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/bluecall.desktop"
        echo "Removed your BlueCall settings and cache."
    fi
elif [ "$system" = 1 ]; then
    echo "Each user's own settings (~/.config/bluecall) were kept."
else
    echo "Your settings in ${XDG_CONFIG_HOME:-$HOME/.config}/bluecall were kept (use --purge to delete them)."
fi
echo "Done. The phone's Bluetooth pairing was not touched."
