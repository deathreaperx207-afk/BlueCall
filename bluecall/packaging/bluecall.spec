Name:           bluecall
Version:        0.1.0
Release:        1%{?dist}
Summary:        Lightweight Bluetooth HFP incoming-call notifier
License:        MIT
BuildArch:      x86_64
Requires:       bluez
Requires:       pipewire
Requires:       wireplumber
Requires:       pipewire-utils

%description
Rust monitor for PipeWire's native Bluetooth Hands-Free telephony D-Bus API.
Displays actionable desktop notifications for incoming calls. It does not
include the GTK overlay/tray UI in this initial delivery.

%files
/usr/bin/bluecall
/etc/xdg/autostart/bluecall.desktop
/usr/share/doc/bluecall/README.md
/usr/share/doc/bluecall/ARCHITECTURE.md
/usr/share/doc/bluecall/TROUBLESHOOTING.md
/usr/share/doc/bluecall/FEDORA45_ONEPLUS_NORD5_TEST.md
