# Troubleshooting

Run `bluecall doctor` as the desktop user. Never run BlueCall with sudo: it must connect to the user's session bus. Diagnostics report the Telephony service owner/service availability and gateway count separately from transfer capability; a missing PipeWire module name in `pw-cli ls Module` is not treated as proof that call monitoring is broken. Remote BlueZ HFP UUIDs are informational only and do not gate a gateway already found through PipeWire.

## PipeWire Telephony missing

- Check `pipewire --version`, `wireplumber --version`, `systemctl --user status pipewire wireplumber`.
- PipeWire Bluetooth telephony requires a sufficiently recent PipeWire build (upstream support landed in 1.4-era versions) and WirePlumber's BlueZ integration. Fedora 45 is the target, but local packaging/configuration may differ.
- Inspect `busctl --user tree org.pipewire.Telephony`. If no name exists, see WirePlumber/PipeWire logs with `journalctl --user -b -u wireplumber -u pipewire`.
- Verify the installed PipeWire BlueZ backend has the `hfp_hf` role enabled. BlueCall only reports guidance; it never silently alters system configuration. Do not install oFono just to satisfy BlueCall when the native PipeWire service is available.

## Device paired but no call events

- Start `bluecall run` in the same logged-in user session (not with sudo). The monitor installs explicit D-Bus match rules for the current unique `org.pipewire.Telephony` owner before its ObjectManager snapshots. Subscription or snapshot errors are reported instead of ignored.
- Check the `InterfacesAdded` / `PropertiesChanged` stream with `busctl --user monitor org.pipewire.Telephony` during a test call. PipeWire can represent ring as `alerting`; the state parser treats that as incoming.
- Pair from KDE Bluetooth settings, then open Android's paired-device settings and enable **Phone calls** if shown.
- Confirm the device has a connected Hands-Free profile rather than A2DP media only. BlueZ `Connected=true` alone does not prove that HFP is active.
- Check `bluecall doctor`; the PipeWire telephony gateway should appear after profile connection. Restarting/reconnecting Bluetooth can trigger profile negotiation again.
- The phone controls whether caller name/number are disclosed over HFP. BlueCall does not have access to the complete Android contact database.

## Notifications

Run `bluecall test-notification` in the same graphical login session. The notification daemon must implement `org.freedesktop.Notifications`. If the action buttons do not appear, the notification daemon may have suppressed actions; `Answer()`/`Hangup()` remain available through the low-level command, but this release has no call overlay.

## Audio transfer

The CLI commands `bluecall transfer-to-phone OBJECT_PATH` and `bluecall transfer-to-laptop OBJECT_PATH` use PipeWire's `AudioGatewayTransport1` `RejectSCO` property and `Activate()` method, not call hangup or global mute. They refuse to operate unless the call is `active`, the transport properties are readable, and they only report a successful handoff after the transport state change is confirmed while the call remains active. On timeout or unsupported/read-only properties, the command returns an error and attempts to restore the prior reject flag. Inspect `busctl --user introspect org.pipewire.Telephony /org/pipewire/Telephony/agN` for the live API. This build has no transfer button and does not verify Android's actual selected output; physical-phone testing is required before relying on handoff behavior.

## Audio/mute

Mute is not exposed in this build. Do not use global microphone mute tools as a substitute. The in-tree helper is deliberately not activated until the GTK controls and call/audio-node lifecycle can be integrated and tested.
