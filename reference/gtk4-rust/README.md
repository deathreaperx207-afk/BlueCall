# BlueCall

Phone calls from your Android phone, on your Fedora KDE laptop, over plain
Bluetooth.

When the phone rings, a small black pill appears in the bottom-right corner
of the screen with **Answer** and **Decline**. During the call it shows the
timer and expands into a compact card with mute, audio transfer and hang-up.
A full dialer with keypad, call history and contacts opens from the system
tray.

| Incoming call | Call card | Dialer |
|---|---|---|
| ![Incoming call pill](docs/screenshots/pill-incoming.png) | ![Expanded call card](docs/screenshots/card-active.png) | ![Dialer keypad](docs/screenshots/dialer-keypad.png) |

*Screenshots come from BlueCall's development simulation mode, with made-up
contacts. See [What has and has not been tested](#what-has-and-has-not-been-tested).*

## What it is

- A native Rust / GTK 4 application. No web view, no Electron.
- It uses two standard Bluetooth profiles that every Android phone has:
  - **HFP** (Hands-Free Profile) for calls, through PipeWire's native
    telephony service `org.pipewire.Telephony`;
  - **PBAP** (Phone Book Access Profile) for contacts and call history,
    through BlueZ `obexd` (`org.bluez.obex`).
- **Nothing is installed on the phone.** No Android app, no KDE Connect, no
  Wi-Fi or network connection, no account, no cloud service, no notification
  forwarding.

## Privacy

Everything happens between the laptop and the phone.

- No analytics, telemetry, advertising, account or remote server. BlueCall
  makes no network connection at all; it only talks to the local D-Bus
  buses, PipeWire and the display server.
- No call recording and no microphone recording. BlueCall never reads audio
  samples: it only mutes a node and links ports in the PipeWire graph.
- No SMS access, no message forwarding, no screen mirroring, no contact
  synchronisation to any service.
- Contacts and call history are kept **in memory only** by default. Keeping
  contacts between sessions is an opt-in setting; the file is then written to
  `~/.cache/bluecall` with user-only permissions (directory `0700`, file
  `0600`). Contact photos are never written to disk.
- Caller numbers, contact names and call history are never logged.
- BlueCall runs as your normal desktop user and refuses to start as root. It
  does not bundle, replace or reconfigure BlueZ, PipeWire or WirePlumber, and
  it never changes Bluetooth settings: it does not pair, connect, power on
  adapters or start discovery.

## Requirements

- Fedora 45 KDE Plasma (Wayland session; an X11 session works too).
- A Bluetooth adapter, and an Android phone paired with the laptop.
- PipeWire ≥ 1.4 with WirePlumber (Fedora's default audio stack) and BlueZ
  with `bluez-obexd`. The RPM declares these dependencies.

## Install

### RPM (recommended)

```sh
sudo dnf install ./bluecall-0.1.0-1.fc45.x86_64.rpm
```

The package is not signed. `dnf` installs a local file like this anyway and
only prints a warning that the OpenPGP check was skipped; plain `rpm -i`
refuses unsigned packages on Fedora 45 unless you add `--nosignature`.

The package installs:

| Path | Purpose |
|---|---|
| `/usr/bin/bluecall` | the application |
| `/usr/bin/bluecall-diagnose` | diagnostic report script |
| `/usr/share/applications/bluecall.desktop` | application menu entry |
| `/etc/xdg/autostart/bluecall.desktop` | starts BlueCall quietly at login |
| `/usr/share/icons/hicolor/scalable/apps/bluecall*.svg` | icons |
| `/etc/bluecall/settings.json` | default settings (see [Settings](#settings)) |
| `/usr/share/doc/bluecall/`, `/usr/share/licenses/bluecall/` | documentation, licences |

BlueCall starts at the next login. To start it right away, launch **BlueCall**
from the application menu or run `bluecall`.

Remove it with `sudo dnf remove bluecall`. Your own settings stay in
`~/.config/bluecall`; delete that directory (and `~/.cache/bluecall`) if you
do not want them any more.

### Portable archive

`bluecall-0.1.0-linux-x86_64.tar.gz` contains the same release binary plus an
installer that needs no package manager:

```sh
tar xf bluecall-0.1.0-linux-x86_64.tar.gz
cd bluecall-0.1.0-linux-x86_64
./install.sh                  # for you only, under ~/.local
# or: sudo ./install.sh --system    (for all users, under /usr/local)
```

`./install.sh --no-autostart` skips the login entry. The binary links against
the system's GTK 4, gtk4-layer-shell and PipeWire libraries; the installer
tells you if one is missing (`sudo dnf install gtk4-layer-shell bluez-obexd`
covers what a default Fedora KDE installation may lack).

Uninstall with `./uninstall.sh` (add `--system` if you installed that way,
and `--purge` to delete your settings and cached phonebook too).

### From source

```sh
sudo dnf install cargo rust gcc clang-libs gtk4-devel gtk4-layer-shell-devel \
    pipewire-devel desktop-file-utils rpm-build
cargo build --release              # target/release/bluecall
scripts/build-rpm.sh               # dist/bluecall-0.1.0-1.fc45.x86_64.rpm (+ SRPM, source archive)
scripts/build-portable.sh          # dist/bluecall-0.1.0-linux-x86_64.tar.gz
```

`scripts/build-rpm.sh` vendors the crates pinned in `Cargo.lock`, so the RPM
build itself runs offline.

## Set up the phone

1. **Pair** the phone in *System Settings → Bluetooth* (or the Bluetooth tray
   applet). BlueCall never pairs anything itself.
2. On the phone open *Settings → Connected devices* (on some phones
   *Bluetooth*), tap the gear next to the laptop's name and turn on:
   - **Phone calls** (also called *Calls* or *Call audio*): this is HFP;
   - **Contact sharing** (also *Contacts and call history*): this is PBAP.
3. The first time BlueCall loads contacts the phone may ask whether to allow
   access to contacts and call history. Accept it (tick *Don't ask again* if
   offered).

The tray menu and the dialer's header show how far the connection has got:

| Status | Meaning |
|---|---|
| Bluetooth unavailable | no adapter, or Bluetooth is switched off |
| No paired phone | pair a phone in the desktop's Bluetooth settings |
| Phone paired | paired, but not connected right now |
| Phone connected | connected, but the hands-free profile is not up yet |
| HFP disconnected | *Phone calls* is off for this laptop on the phone, or the profile dropped |
| HFP connected | the profile is up; waiting for PipeWire to announce the phone |
| Telephony service unavailable | PipeWire's `org.pipewire.Telephony` is not running |
| Ready | calls can be answered and placed |

BlueCall only says *Ready* once it has found the phone's audio gateway
object on the telephony service.

## Using it

### Floating call controller

- Appears on its own for an incoming call and stays for the whole call; it
  never takes keyboard focus and never opens the dialer.
- **Incoming**: name (or number), *Incoming call*, **Decline** and **Answer**.
- **Active**: *Connected · 02:35*, an expand arrow and a small hang-up button.
- **Outgoing**: *Calling…* until the other side answers; the timer only starts
  when the call is really connected.
- Click the pill to expand it into the call card: name, number, timer,
  Bluetooth status, **Mute**, **To phone / To laptop**, **End call**. A second
  incoming call shows as a *Call waiting* banner with its own Answer/Decline.
- Collapse with the arrow at the top of the card, or (on Wayland) by clicking
  anywhere outside it.
- After the call it shows *Call ended* briefly and disappears.

The caller's name comes from the phone (HFP) when it sends one, otherwise
from the phone's contacts if they have been loaded, otherwise the number is
shown, otherwise *Unknown caller*. Nothing is ever made up.

### Dialer

Opens from the **tray icon** (left click), never by itself. Launching BlueCall
again from the application menu while it is running also brings it up, and
so do `bluecall --toggle-dialer` and `bluecall --show-dialer [keypad|recents|contacts]`
(handy for a global shortcut).

- **Keypad** – digits with letters, `+` on long-press of `0`, backspace
  (long-press clears), contact suggestions while typing, and a call button
  that dials through the phone. During a call the keypad sends DTMF tones.
- **Recents** – the phone's call history, with All / Incoming / Outgoing /
  Missed filters, search, and redial. It is re-read from the phone when the
  tab is opened.
- **Contacts** – the phone's contacts: search by name or number, alphabetical
  sections, a fast-scroll index, a details page with every number, and photos
  when the phone provides them.
- **Settings** (the sliders icon in the header).

### Tray menu

Open BlueCall · selected phone · Bluetooth state · HFP status · PBAP status ·
Settings · Start on login · Quit.

### Mute and audio transfer

- **Mute** mutes the PipeWire node that carries your microphone to the phone,
  so the other side really hears nothing; the button reflects the node's real
  state. If that node cannot be found, the button is disabled and says why.
- **To phone** hands the call's audio back to the handset without hanging up
  or disconnecting Bluetooth; **To laptop** takes it back. The button only
  changes once the phone's audio transport has really changed state. If the
  phone does not support it, the button is disabled with the reason.

## Settings

All settings are in the dialer's Settings page:

- **Phone** – which paired phone to use (*Automatic* picks the connected one).
- **Status** – Bluetooth, HFP, PBAP, telephony service and call audio.
- **Floating call controller** – on/off, corner, monitor, margins, keep clear
  of panels, panel height (only for desktops that do not report their
  panels), collapse when clicking outside.
- **Behaviour** – incoming-call notification (never / as a fallback /
  always), animations, reduced motion (follows the desktop by default), start
  on login, match callers to contacts, manage call audio links.
- **Phonebook** – refresh, clear cache, keep contacts between sessions.
- **Diagnostics** and **About**.

Your choices are stored in `~/.config/bluecall/settings.json` (user-only
permissions). `/etc/bluecall/settings.json` holds defaults for all users of
the machine: a key that your own file does not set takes its value from
there. BlueCall never writes to `/etc`.

*Start on login* follows the XDG autostart specification: switching it off
writes `~/.config/autostart/bluecall.desktop` with `Hidden=true`, which
overrides the packaged entry for you only.

## Diagnostics

```sh
bluecall-diagnose          # or: bluecall --diagnose [--json]
```

checks the Bluetooth adapter, pairing, HFP, PipeWire, WirePlumber, the
telephony service, call-audio routing, PBAP, the session type (Wayland / X11)
and whether the floating controller can be pinned to the corner. The script
additionally prints package versions and service states. Nothing leaves the
terminal.

More help: [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md).

## Command line

```
bluecall                    start BlueCall (it lives in the system tray)
bluecall --background       start quietly (used by the autostart entry)
bluecall --toggle-dialer    open the dialer, or hide it
bluecall --show-dialer TAB  open the dialer on keypad, recents or contacts
bluecall --settings         open the settings page
bluecall --quit             stop the running instance
bluecall --diagnose         print the diagnostic report (--json for JSON)
bluecall -v                 log at debug level (or set RUST_LOG=bluecall=debug)
```

## What has and has not been tested

BlueCall was developed and verified in a build environment **without
Bluetooth hardware and without a phone**. That means:

- **Verified automatically**: the call state machine, number handling, vCard
  parsing, contact and history logic, placement geometry and settings (unit
  tests); the telephony, BlueZ and PBAP clients against simulated D-Bus
  services that speak the same wire protocol (integration tests); mute and
  routing against a live PipeWire daemon with stand-in nodes; and both
  interfaces, driven through scripted scenarios, on X11 (Xvfb) and on a real
  Wayland layer-shell compositor (headless sway). The release binary itself
  was started there without Bluetooth: it stays in the background, opens no
  window, reports *Bluetooth unavailable* and refuses a second instance.
- **Not verified**: anything that needs a real phone. No call has been
  answered, placed, muted or transferred on real hardware, no phonebook has
  been pulled from a real phone, and the interface has not been run under
  KWin itself.

The D-Bus interfaces BlueCall uses were taken from the PipeWire 1.6 and BlueZ
5.88 sources and API documents rather than guessed, but until someone runs
the checklist in [docs/TESTING.md](docs/TESTING.md) on real hardware, treat
this release as untested with real phones.

## Known limitations

- Phones differ: some do not send caller names over HFP, some refuse PBAP
  until the permission is granted on the handset, and a few do not let a
  hands-free device hand the audio back (*To phone*).
- A waiting call can be answered (the current call is put on hold) or
  declined; there is no interface for swapping between or merging calls.
- Only the phone's own call audio is handled. BlueCall does not play its own
  ringtone; the incoming call is signalled visually (and by the phone, and by
  in-band ringing if the phone provides it).
- X11: the controller is an undecorated always-on-top window and relies on
  the window manager honouring those hints. Clicking outside to collapse is
  Wayland-only.
- GNOME and other desktops without a StatusNotifierItem tray will not show
  the tray icon; use `bluecall --toggle-dialer` there.

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) – how the pieces fit together
- [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) – fixing common problems
- [docs/TESTING.md](docs/TESTING.md) – automated tests and the hardware checklist

## Licence

MIT. See [LICENSE](LICENSE); the licences of the Rust crates compiled into
the binary are listed in `LICENSE.dependencies`.
