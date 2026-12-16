# BlueCall architecture

## Implemented path

Android (standard Bluetooth HFP Audio Gateway) → BlueZ/WirePlumber + PipeWire (Hands-Free role) → session D-Bus service `org.pipewire.Telephony` → Rust/zbus monitor → FreeDesktop notification with Answer/Decline actions.

The daemon first resolves the service's unique D-Bus owner and explicitly registers four zbus 5 `MessageStream::for_match_rule()` matches: owner-pinned `PropertiesChanged`, `InterfacesAdded`, and `InterfacesRemoved` under the Telephony object-path namespace, plus `NameOwnerChanged` from `org.freedesktop.DBus` filtered to the service name. It then verifies the owner did not change during subscription setup and takes root and per-gateway `GetManagedObjects` snapshots. New gateway objects trigger their own call snapshot; new call objects, call property changes, invalidated properties, removals, owner loss, and service restarts are handled. A retained call book reconciles snapshots and suppresses duplicate incoming events while closing stale notification tasks for removed calls.

Incoming/alerting and waiting states are treated as incoming. `LineIdentification` and `Name` are read; empty/withheld IDs display as “Unknown caller”. Caller data is only used in the notification and is never logged. Duplicate incoming transitions for a call object do not trigger repeated notifications.

Calls are controlled only through PipeWire's `Call1.Answer()` and `Call1.Hangup()`. It does not implement HFP/AT commands itself. It reconnects with a capped exponential delay when the session-bus service disappears and reconstructs state on reconnect. No phone number is emitted in log messages.

## Current delivery boundary

The UI requested in the project brief is not present in this delivery: no GTK4 application/window, KDE KWin layer-shell integration, X11 overlay, tray/SNI implementation, settings UI, call timer, or call-ended pill. Notifications are the only UI surface; they are a fallback, not a floating pill. The background systemd service is not yet suitable as a complete user-facing call-control utility.

### Call audio handoff

`src/transfer.rs` provides a low-level CLI handoff against the gateway's `org.pipewire.Telephony.AudioGatewayTransport1` interface. For transfer to handset it requires an active `Call1`, sets the documented `RejectSCO` property to true, waits for the transport's `State` to become `idle`, then re-reads the call state and only confirms when it remains `active`. It restores the previous `RejectSCO` value on an unconfirmed transition. Transfer to laptop requires an active call and idle transport, clears `RejectSCO`, invokes the documented `Activate()` method, and waits for `State=active`; failures roll back the reject flag. It never calls `Hangup()`, mutes audio, or disconnects BlueZ. Unknown states and missing/read-only API properties are treated as unsupported.

The transport state proves that PipeWire's SCO/eSCO audio transport changed; it does not directly introspect Android's selected output device. Android routing, uninterrupted media, and exact property writability/backend behavior must be validated with a physical phone. These operations are currently exposed only as diagnostic CLI commands (`transfer-to-phone` / `transfer-to-laptop`), not as UI buttons; no pill exists to show the route status.

The audio module is separate conservative scaffolding. It looks for a unique PipeWire `Audio/Sink` whose Bluetooth address is explicit or encoded in its node/device name, then targets only that node with `wpctl set-mute`. It does not mute global capture or speaker output. It preserves a target's original mute state within its controller object, but is not wired to call lifecycle, reconnect logic, persistent state, or a Mute button. Treat muting as unavailable in this build.

## BlueZ UUID diagnostics

`Device1.UUIDs` is decoded as the typed `as` string array. Full 128-bit UUIDs distinguish the remote Audio Gateway (`0000111F-0000-1000-8000-00805F9B34FB`) from the remote Hands-Free role (`0000111E-0000-1000-8000-00805F9B34FB`). These remote peer roles are diagnostic only: PipeWire gateway discovery is authoritative for call monitoring and is never gated by the BlueZ UUID check.

## D-Bus surface assumptions

Expected PipeWire interfaces include `org.pipewire.Telephony.AudioGateway1`, `org.pipewire.Telephony.AudioGatewayTransport1`, and `org.pipewire.Telephony.Call1`. PipeWire versions have used `alerting` as the state spelling for a ringing call, so the state parser accepts both `incoming` and `alerting`. The service and HFP role availability are environment dependent; BlueCall does not edit PipeWire or BlueZ configuration.
