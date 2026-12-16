# BlueCall

A tiny Rust utility for **Fedora KDE** that shows incoming **Android phone calls**
as a beautiful floating pill on your laptop — and lets you **answer, mute and
end** them without touching your phone.

**No Android app required.** The phone and the laptop talk over standard
Bluetooth HFP (Hands-Free Profile) using BlueZ + PipeWire, which are already on
your system.

```
Android phone (HFP Audio Gateway)
        │  standard Bluetooth HFP
        ▼
Fedora BlueZ + PipeWire (HFP Hands-Free)
        │  org.pipewire.Telephony (D-Bus)
        ▼
BlueCall (Rust, GTK4 tray + floating pill)
```

## Features

- Floating **Dynamic-Island-style call pill** (layer-shell overlay on KWin/Wayland,
  undecorated always-on-top window on X11, desktop-notification fallback otherwise)
- Caller **name and number** as supplied by the phone over HFP
  (number-only → shows the number; withheld → "Unknown caller")
- **Answer / Decline** buttons on the incoming pill
- **Elapsed call timer, mic mute toggle, end call** on the active pill
- **Microphone mute done right**: mutes only the Bluetooth uplink node,
  preserves and restores the original state, survives Bluetooth reconnects,
  and disables itself rather than guessing when the uplink cannot be
  identified confidently
- **KDE system tray icon** (StatusNotifierItem) with status, phone name,
  settings, test notification, autostart toggle and quit
- **Desktop notifications** as a fallback, once per call, with Answer/Decline actions
- **Autostart** as a systemd user service (never runs as root)
- **Diagnostics**: `bluecall --diagnose` explains exactly what is missing and how to fix it
- Event-driven (D-Bus signals only, no polling), extremely low idle resource use

Out of scope (by design): no KDE Connect, no Android app, no SMS, no contacts,
no call history, no recording, no outgoing dialler, no cloud.

## Requirements

- Fedora (developed against KDE Plasma 6 / Wayland; X11 supported)
- BlueZ, PipeWire + WirePlumber (stock Fedora components)
- `gtk4-layer-shell` for the Wayland overlay (see below)
- An Android phone paired over Bluetooth with **Calls / Hands-Free** enabled

## Install

### From RPM (recommended)

```sh
sudo dnf install ./bluecall-1.0.0-1.x86_64.rpm
systemctl --user enable --now bluecall.service
```

The RPM installs `/usr/bin/bluecall`, a systemd **user** unit
(`/usr/lib/systemd/user/bluecall.service`), icons, and a settings
`.desktop` entry. Nothing is bundled over your system BlueZ/PipeWire.

### User-local (no root)

```sh
cargo build --release
./scripts/install.sh            # add --no-autostart to skip enabling
./scripts/uninstall.sh          # to remove again
```

## Pair your Android phone

1. **Fedora:** enable Bluetooth in KDE System Settings → Bluetooth.
2. **Android:** enable Bluetooth and pair with the laptop (confirm the code on both sides).
3. On the laptop device entry, make sure **Calls / Handsfree** capability is allowed
   (Android sometimes shows a per-device "Calls" toggle — turn it on).
4. Check that BlueCall's tray tooltip now says **Ready**.
5. Make a test call from another phone to your Android.

Details and troubleshooting: [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md).

## First-run diagnostics

```sh
bluecall --diagnose
```

checks (and explains how to fix):

- D-Bus session bus, BlueZ, Bluetooth adapter
- paired Hands-Free phones
- PipeWire / WirePlumber / bluetooth services
- the PipeWire **Telephony D-Bus API** (`org.pipewire.Telephony`)
- whether the **`hfp_hf` role** is enabled (laptop as hands-free headset)
- the PipeWire audio graph used for mic mute
- availability of the layer-shell overlay library

If the telephony API is missing, the usual cause is WirePlumber without the
`hfp_hf` role; the diagnostic prints the exact config snippet to add.

## System tray

Right-click the tray icon:

```
Ready — Pixel 7                (connection status)
Phone: Pixel 7                 (connected phone)
─────────────────────────────
Open BlueCall settings
Show test notification
Start automatically at login   (checkmark)
─────────────────────────────
Quit
```

Left-click opens the settings window.

## Settings

Deliberately minimal: pill on/off, notifications on/off, overlay position,
start-at-login, connection status + phone, and a diagnostics pane. Stored in
`~/.config/bluecall/settings.json`.

## Status meanings

| State | Meaning |
|---|---|
| Bluetooth unavailable | no adapter / bluetooth service down |
| Phone not paired | no paired device advertising Hands-Free |
| *Phone* not connected | paired, but Bluetooth link is down |
| *Phone* paired — calls profile not connected | connected (e.g. audio only) but HFP down |
| Telephony service unavailable | `org.pipewire.Telephony` not on the bus |
| Ready — *phone* | HFP connected, waiting for calls |

## Building from source

```sh
# Fedora build dependencies
sudo dnf install rust cargo gtk4-devel pkgconf-pkg-config make
cargo build --release
cargo test          # unit + D-Bus integration tests (dbus-run-session needed)
```

Reproducible builds are pinned by `Cargo.lock`; CI runs `cargo fmt --check`,
`cargo clippy -D warnings`, `cargo test` and `cargo build --release` on every push
and publishes the RPM to the `ci/dist` branch.

## Privacy

- No network access, no telemetry, no storage of anything.
- Logs redact phone numbers (`BLUECALL_LOG=full` opts in for debugging).

## Repository layout

```
src/            Rust sources (core, D-Bus, tray, GUI, simulator)
tests/          end-to-end D-Bus integration test
packaging/      systemd user unit + .desktop
scripts/        user-local install/uninstall
assets/         icons (SVG/PNG + embedded RGBA)
docs/           architecture + troubleshooting
.github/        CI (build, test, RPM, dev caches)
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how the pieces fit together.

## License

MIT
