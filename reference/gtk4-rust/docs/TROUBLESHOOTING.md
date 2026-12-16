# Troubleshooting BlueCall

Start with the report:

```sh
bluecall-diagnose
```

Each line is marked `ok`, `info`, `warning` or `problem`. The sections below
follow the order in which the connection is built up. Run BlueCall with
`bluecall -v` (after `bluecall --quit`) to see debug logging in the terminal;
it never prints numbers or contact names.

BlueCall itself never changes Bluetooth, PipeWire or WirePlumber settings.
Every fix below is something you do yourself, in the desktop's settings, on
the phone, or with the commands shown.

## Status: "Bluetooth unavailable"

- Bluetooth is switched off or blocked: turn it on in the Bluetooth tray
  applet, check `rfkill list bluetooth`.
- The Bluetooth service is not running: `systemctl status bluetooth`,
  `sudo systemctl enable --now bluetooth`.
- No adapter: `bluetoothctl list` prints nothing.

## Status: "No paired phone"

Pair the phone in *System Settings → Bluetooth*. If the phone is paired but
not recognised as a phone, remove the pairing on both sides and pair again
so BlueZ re-reads the phone's services.

## Status: "Phone paired" (not connected)

Connect it from the Bluetooth tray applet, or from the phone. BlueCall does
not connect devices on its own.

## Status: "Phone connected" or "HFP disconnected"

The Bluetooth link is up but the hands-free profile is not.

- On the phone: *Settings → Connected devices →* (gear next to the laptop)
  *→ Phone calls* must be on. Toggle it off and on, or disconnect and
  reconnect.
- Another hands-free device (car, headset, watch) may hold the call audio;
  some phones allow only one.
- Check that WirePlumber has the hands-free role enabled. It is by default.
  If you have customised `bluez5.roles` in
  `~/.config/wireplumber/wireplumber.conf.d/`, the list must contain
  `hfp_hf`, and `bluez5.hfphsp-backend` must be `native` (the default).
  Restart with `systemctl --user restart wireplumber`.
- `wpctl status` should list the phone under *Devices* once HFP is up.

## Status: "HFP connected", never "Ready"

BlueZ reports the profile, but PipeWire has not announced the phone's audio
gateway on the telephony service. Reconnect the phone; if it stays like
this, see the next section.

## Status: "Telephony service unavailable"

`org.pipewire.Telephony` is not on the session bus.

```sh
busctl --user list | grep -i telephony
busctl --user tree org.pipewire.Telephony
```

- PipeWire older than 1.4 does not have the service: `pipewire --version`.
- PipeWire or WirePlumber is not running:
  `systemctl --user status pipewire wireplumber`.
- The service was disabled or moved by configuration: the WirePlumber
  Bluetooth monitor properties `bluez5.telephony-dbus-service = false`,
  `bluez5.telephony.use-system-bus = true` or
  `bluez5.telephony.provide-ofono = true` all make it unreachable for
  BlueCall. Remove them and restart WirePlumber.
- The oFono backend is selected (`bluez5.hfphsp-backend = ofono`): the
  native backend is required.

## The floating controller does not appear

- *Settings → Floating call controller → Show for calls* must be on.
- `bluecall-diagnose` line *Floating controller* says how it is displayed.
  On a Wayland compositor without `zwlr_layer_shell_v1` (GNOME Shell) the
  controller cannot be pinned; BlueCall then shows incoming calls as
  notifications with Answer / Decline.
- If it appears on the wrong screen, choose the monitor in the settings.
- If it overlaps a panel on X11, your window manager does not publish its
  panels; set *Panel height* in the settings.
- Do-not-disturb mode does not affect the controller, but it can hide the
  fallback notification.

## The tray icon is missing

BlueCall uses the StatusNotifierItem protocol, which Plasma supports
natively. On GNOME install an AppIndicator extension, or use
`bluecall --toggle-dialer` (bind it to a keyboard shortcut).

## I can answer, but there is no sound / they cannot hear me

- During the call open the card: the status line says *Audio on laptop* or
  *Audio on phone*. If it is on the phone, press **To laptop**.
- *Settings → Status → Call audio* says *Not routed through this laptop*
  when the phone's audio nodes exist but are not linked. Leave *Manage call
  audio links* on so BlueCall creates the links, and check that the desktop
  has a working default microphone and output (`wpctl status`).
- If the **Mute** button is disabled, BlueCall could not find the node that
  carries your microphone to the phone; the tooltip gives the reason. That
  normally means the audio link (SCO) is not open, as above.
- Audio quality: HFP uses a narrow-band (CVSD) or wide-band (mSBC / LC3-SWB)
  voice codec chosen by the phone and PipeWire. That is a property of
  Bluetooth calls, not something BlueCall processes.

## "To phone" / "To laptop" is disabled or fails

The reason is shown on the button's tooltip and as a message. Some phones do
not let a hands-free device release the audio link while keeping the call,
or reopen it immediately. BlueCall reports the route the transport really
has and will not pretend the transfer worked. You can always move the audio
on the phone itself (the Bluetooth button on the call screen).

*To phone* closes the audio link by switching the phone's Bluetooth card in
PipeWire to its `off` profile and straight back (`pactl list cards short`
lists it as `bluez_card.…`). If the card or these profiles cannot be found,
BlueCall logs a warning that starts with "cannot release the call audio"
(run `bluecall -v` in a terminal to see the log) and the transfer times out.

## Contacts or Recents are empty / "Access denied"

- `bluez-obexd` must be installed: `rpm -q bluez-obexd`. It is started on
  demand; `systemctl --user status obex` shows it.
- On the phone: *Settings → Connected devices →* (gear next to the laptop)
  *→ Contact sharing* must be on.
- The phone shows a permission prompt the first time. If it was declined,
  toggle *Contact sharing* off and on (or remove and re-pair) to be asked
  again, then press *Refresh contacts* in BlueCall's settings.
- Only one PBAP client at a time is supported by many phones. KDE's own
  phonebook integration or another tool holding a session can block
  BlueCall, and vice versa.
- Some phones only share call history while unlocked.

## Caller shows as a number although the contact exists

Names come from HFP when the phone sends them. Otherwise BlueCall matches
the number against contacts that have been loaded in this session: open the
Contacts tab once, or enable *Keep contacts between sessions*. The setting
*Match callers to contacts* must be on.

## After suspend / resume or a PipeWire restart

BlueCall re-reads everything on resume and reconnects by itself with
backoff when D-Bus services or PipeWire restart. If the phone does not
reconnect after resume, that is the Bluetooth stack: reconnect it from the
tray applet.

## BlueCall does not start

- `bluecall: refusing to run as root` – start it as your normal user.
- `cannot open the display` – it needs a graphical session.
- A second `bluecall` exits immediately because one is already running; it
  asks the running one to open the dialer.
- Autostart: *Settings → Start on login*, or check
  `/etc/xdg/autostart/bluecall.desktop` and
  `~/.config/autostart/bluecall.desktop` (`Hidden=true` there disables it).

## Reset

```sh
bluecall --quit
rm -rf ~/.config/bluecall ~/.cache/bluecall
```

removes your settings and the optional phonebook cache. The Bluetooth
pairing is not affected.

## Reporting a problem

Include the output of `bluecall-diagnose` and the debug log from
`bluecall -v`. Check both before sharing: the diagnostic report contains
your phone's Bluetooth name and address.
