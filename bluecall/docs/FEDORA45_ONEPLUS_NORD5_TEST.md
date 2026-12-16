# Manual incoming-call test: Fedora KDE + OnePlus Nord 5

No physical-device test was performed by the maintainers of this workspace. Use this checklist on the target machine; do not treat a successful build or mock-bus test as proof of real HFP compatibility.

## 1. Install and confirm prerequisites

```sh
sudo dnf install ./artifacts/bluecall-0.1.0-1.x86_64.rpm
bluecall --version
bluecall doctor
```

In KDE System Settings → Bluetooth, enable Bluetooth and pair the OnePlus Nord 5 normally. On the phone, open the paired Fedora device details and enable **Phone calls** / **Calls** if the switch is present. Do not disable or unpair the device during call tests.

`bluecall doctor` should independently report:

- BlueZ service/device information (the phone's advertised HFP Audio Gateway role is diagnostic, not a gate).
- `PipeWire Telephony service on session bus: true`.
- `PipeWire HFP gateways discovered: 1` (or the actual count).
- The backend's transport-transfer capabilities separately; a failure there does not disable call monitoring.

If the Telephony service exists but the gateway count is zero, check the phone's Calls profile and the WirePlumber/PipeWire logs. The PipeWire BlueZ module list is not used as proof of Telephony availability.

## 2. Observe real incoming-call signals

Stop any duplicate BlueCall process first. Start one foreground instance:

```sh
bluecall run
```

In another terminal, optionally monitor the service signals:

```sh
busctl --user monitor org.pipewire.Telephony
```

From a third phone, call the Nord 5. Confirm the monitor logs a generic incoming-call detection (no caller name/number is logged) and KDE shows one BlueCall notification. Caller ID may be unavailable/withheld; in that case the notification title should be **Unknown caller**. Repeated property updates for the same ringing call should not create repeated notifications.

Test the notification actions:

1. Click **Answer**; verify the mobile call remains connected and the call state becomes active.
2. End that call from the Nord 5; verify the BlueCall notification closes when the call is removed/ended.
3. Place another test call and click **Decline**; verify the call is rejected and no stale BlueCall notification remains.
4. Repeat with the caller ID withheld if the carrier/Android settings permit it.

## 3. Test reconnect and restart handling

During a separate test (not an important call), disconnect/reconnect the phone's **Calls** Bluetooth profile from Android or KDE and make another incoming test call. BlueCall should remain running and handle newly added gateways/calls. To test service restart recovery, restart WirePlumber only when no call is active, then confirm `bluecall run` remains alive and rediscovers the Telephony owner/gateway.

## 4. Verify backend signal matching

If no notification appears, preserve the foreground BlueCall stderr/stdout and inspect:

```sh
busctl --user tree org.pipewire.Telephony
busctl --user introspect org.pipewire.Telephony /org/pipewire/Telephony
journalctl --user -b -u wireplumber -u pipewire
```

Check that `InterfacesAdded` for the call or `PropertiesChanged` on a `Call1` object is visible from `busctl`. BlueCall uses explicit D-Bus matches pinned to the unique owner of `org.pipewire.Telephony`; it subscribes before reading the root and per-gateway ObjectManager snapshots.

## Rollback

RPM installation/removal:

```sh
sudo dnf remove bluecall
```

This removes BlueCall and its XDG autostart entry. It does not change pairing, WirePlumber, PipeWire, or BlueZ configuration.

User-local development installation/removal:

```sh
./uninstall.sh
```

No automatic system configuration changes are made by BlueCall.
