# Troubleshooting

Start with:

```sh
bluecall --diagnose
```

It tells you exactly which prerequisite is missing and how to fix it. The
sections below give more detail per symptom.

## 1. "Bluetooth unavailable"

- Is bluetooth.service running? `systemctl status bluetooth`
- Is the adapter up? KDE System Settings → Bluetooth; or `bluetoothctl power on`
- USB adapter plugged in? `bluetoothctl list`

## 2. "Phone not paired"

- Pair normally in KDE System Settings → Bluetooth. BlueCall needs **no Android app**.
- After pairing, check the phone's Bluetooth device settings for a
  **"Calls"/"Phone audio"** capability and enable it if present.

## 3. "Phone paired — calls profile not connected"

The phone is connected (probably for audio/A2DP) but the Hands-Free profile is
not up.

- Toggle Bluetooth off/on on the phone once.
- On the laptop, forget + re-pair if the problem persists.
- Make sure the phone exposes the Calls capability (see above).
- Check: `bluetoothctl info XX:XX:...` → look for `Handsfree` / `Headset` in UUIDs.

## 4. "Telephony service unavailable"

`org.pipewire.Telephony` is not on the session bus. This almost always means
WirePlumber is running without the native HFP backend or without the `hfp_hf`
role.

Create `~/.config/wireplumber/wireplumber.conf.d/51-bluecall-hfp.conf`:

```
monitor.bluez.properties = {
  bluez5.roles = [ a2dp_sink a2dp_source hfp_hf ]
  bluez5.enable-msbc = true
}
```

then:

```sh
systemctl --user restart wireplumber
```

Notes:

- WirePlumber's stock Fedora configuration usually already includes
  `hfp_hf`; if you previously disabled it or use a stripped config, add it.
- oFono is **not** required — BlueCall uses PipeWire's native telephony API
  and never installs or configures oFono.
- Verify with `busctl --user | grep -i telephony`.

## 5. Pill does not appear on Wayland

The floating pill needs `gtk4-layer-shell`:

```sh
sudo dnf install gtk4-layer-shell
```

BlueCall loads it at runtime; restart BlueCall after installing. Without it,
BlueCall falls back to desktop notifications (by design — a plain GTK window
cannot reliably float on Wayland).

## 6. Mute button is disabled

BlueCall could not identify the Bluetooth **uplink** node confidently, and it
refuses to mute anything else. Check:

```sh
busctl --user tree org.pipewire | grep -i bluez
```

You should see Device/Node objects like `bluez_card.<MAC>` and
`bluez_input.<MAC>.N`. If the phone is connected with HFP but no nodes appear,
restart PipeWire: `systemctl --user restart pipewire`. If nodes appear but the
button stays disabled, run `bluecall --diagnose` and report the audio-graph
line.

## 7. No sound in the call

- The call audio routes through PipeWire: check KDE Audio settings while a
  call is active — a device named after your phone should be the output.
- Make sure nothing muted the downlink node (`bluez_output.<MAC>.*`).

## 8. Tray icon missing

- Plasma must have a system tray enabled (default in KDE Plasma 6).
- BlueCall re-registers automatically when Plasma restarts; if it was started
  *before* Plasma finished booting and the icon is missing, it retries every
  few seconds until the StatusNotifierWatcher appears.

## 9. Autostart does not work

- Check the unit: `systemctl --user status bluecall`
- The unit targets `graphical-session.target`; ensure your session starts it
  (standard on KDE Plasma 6).
- Fallback: `~/.config/autostart/bluecall.desktop` is used when the systemd
  user manager is unavailable.

## 10. Resetting BlueCall state

Settings live in `~/.config/bluecall/settings.json` — delete it to reset.
Uninstall: `sudo dnf remove bluecall` or `./scripts/uninstall.sh`.

## 11. Reporting bugs

Run `BLUECALL_LOG=debug bluecall --diagnose` and attach the output. Debug logs
redact phone numbers by default; only `BLUECALL_LOG=full` shows them.
