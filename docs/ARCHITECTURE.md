# BlueCall architecture

This document explains how BlueCall works internally: the protocol stack, the
process model, and the reasoning behind the important design decisions.

## 1. Protocol stack

```
┌────────────────────────── Android phone ──────────────────────────┐
│  Bluetooth stack, Hands-Free Profile Audio Gateway (AG) role      │
└───────────────┬───────────────────────────────────────────────────┘
                │ Bluetooth HFP (AT commands + mSBC/CVSD audio over eSCO)
┌───────────────▼───────────────────────────────────────────────────┐
│  Fedora BlueZ     — pairing, RFCOMM/SDP, profile management        │
│  PipeWire         — native HFP HF backend                          │
│    • registers the HF profile with BlueZ                          │
│    • parses AT signalling into call state                         │
│    • exposes org.pipewire.Telephony on the session bus            │
│    • creates bluez_input.*/bluez_output.* nodes for call audio    │
│  WirePlumber      — session manager, role/profile configuration   │
└───────────────┬───────────────────────────────────────────────────┘
                │ D-Bus (session bus)
┌───────────────▼───────────────────────────────────────────────────┐
│  BlueCall (this project)                                          │
│    • consumes org.pipewire.Telephony (Manager/AG/Call objects)    │
│    • calls Answer()/Hangup() on Call objects                      │
│    • monitors the org.pipewire audio graph for mic mute           │
│    • exports StatusNotifierItem + dbusmenu (tray)                 │
│    • consumes org.freedesktop.Notifications                       │
│    • GTK4 UI: floating pill + settings window                     │
└───────────────────────────────────────────────────────────────────┘
```

BlueCall deliberately **uses** the Fedora Bluetooth/PipeWire stack instead of
re-implementing HFP (no raw RFCOMM, no custom AT command handling, no bundled
daemons). It never talks to KDE Connect, ADB, or the network.

## 2. PipeWire Telephony D-Bus API

The native PipeWire Bluetooth backend owns `org.pipewire.Telephony` on the
session bus and exports an `org.freedesktop.DBus.ObjectManager` at
`/org/pipewire/Telephony`:

| Interface | Objects | Notes |
|---|---|---|
| `org.pipewire.Telephony.Manager` | root | `SupportedCodecs`, `HasHfp`, `HasHsp` |
| `org.pipewire.Telephony.AudioGateway` | one per connected phone | device identification |
| `org.pipewire.Telephony.Call` | one per call | properties `State`, `LineIdentification`, `Name`; methods `Answer()`, `Hangup()` |

Call states used by BlueCall: `incoming`, `waiting`, `dialing`, `alerting`,
`active`, `held`, `disconnected`.

BlueCall is fully event driven:

1. `GetManagedObjects` on (re)appearance → full state.
2. `InterfacesAdded` / `InterfacesRemoved` → call/AG lifecycle.
3. `PropertiesChanged` → call state transitions.
4. `NameOwnerChanged` on `org.pipewire.Telephony` → service restarts.

There is **no polling** anywhere in the core.

## 3. HFP status model

| Condition | Detection |
|---|---|
| Bluetooth unavailable | `org.bluez` missing or no `Adapter1` |
| Phone not paired | no `Device1` advertising Hands-Free UUIDs (`111e/111f/1108`) |
| Phone paired, not connected | `Device1.Connected == false` |
| Paired but calls profile down | device connected, but no `AudioGateway` object |
| Ready | `AudioGateway` present + telephony service up |

The telephony `AudioGateway` object is the authoritative "HFP is connected"
signal — BlueZ `Connected` alone only means *some* profile is up.

## 4. Microphone mute

PipeWire's telephony API offers no mute method, so mute is performed on the
audio graph via D-Bus:

- `org.pipewire` exports every global; each object implements
  `org.freedesktop.DBus.Properties` with a single `props` dict.
- The **uplink** node is the bluez5 device's `Audio/Source` node
  (`bluez_input.<mac>.N`) — laptop microphone audio sent to the phone.
- Mute = `Properties.Set("props", {"mute": true})` on that node, followed by a
  `Get` read-back.

Identification rules (conservative by design):

1. node `media.class == "Audio/Source"`, and
2. the node name embeds the phone MAC, **or** its owning bluez5 device does.

If no node passes these rules, the mute button is disabled and diagnostics
report the problem — BlueCall would rather not mute than mute the wrong
device. The laptop's global microphone and the downlink (speaker) node are
never touched.

State handling (pure logic in `src/mute.rs`, unit tested):

- The pre-call mute state of the node is remembered; when the last live call
  ends it is restored.
- Bluetooth reconnect recreates the node; the desired mute state is re-applied
  to the new node automatically.
- The pill's mute icon always reflects the **verified actual** node state.

## 5. Process & threading model

```
main thread ─── GTK4 main loop (pill window, settings window, event dispatch)
                ▲ AppEvent stream (glib channel)
background ──── tokio runtime (2 threads)
                │  orchestrator task  (tokio::select over all channels)
                │  telephony/bluez/audio/notify watcher tasks
                │  tray service task (StatusNotifierItem + dbusmenu servers)
```

- Only one async runtime (tokio); GTK runs its own main loop (a requirement of
  the toolkit). Events cross via `glib::MainContext::channel`.
- A reconnect wrapper restarts the whole core if the session bus dies
  (e.g. during logout/login) and stops only on explicit quit.
- Single-instance guard: a Unix socket in `XDG_RUNTIME_DIR`.
- Idle CPU use is zero: everything is D-Bus signal driven. The only timers are
  a 1 Hz call-duration tick *while a call is active* and the tray's 5 s retry
  *while no StatusNotifierWatcher host exists*.

## 6. UI

- **Incoming pill**: avatar (initials, deterministic hue), caller name,
  number/subtitle, decline + answer buttons. Slide+fade entrance over ~240 ms.
- **Active pill**: same layout, mute toggle + end call, live MM:SS timer.
- **Ended**: brief "Call ended" state, then hides (~1.6 s).
- Placement: top centre (or top right), configurable offset.
- **Wayland (KWin)**: `gtk4-layer-shell` is `dlopen`ed at runtime — no build
  dependency; the overlay sits on the `top` layer, keyboard mode `on-demand`
  (never steals focus), monitor chosen under the pointer.
  Without the library BlueCall shows desktop notifications instead of
  pretending a plain GTK window can float.
- **X11**: undecorated, non-focusable, dock-type-hint window positioned via
  geometry on the monitor under the pointer.
- Notifications: one per call (dedup by call object path), never-expiring,
  closed on answer/decline; Answer/Decline actions wired to the call.

## 7. Tray (StatusNotifierItem)

Implemented directly over zbus (no libappindicator):

- claims `org.kde.StatusNotifierItem-<pid>-1`,
- serves `org.kde.StatusNotifierItem` at `/StatusNotifierItem` (icon, tooltip,
  `Menu → /MenuBar`, pixmap fallback),
- registers with `org.kde.StatusNotifierWatcher`, re-registers when Plasma
  restarts (signal-driven, with a slow retry only while unregistered),
- serves `com.canonical.dbusmenu` at `/MenuBar` with the canonical layout
  signature `(u(ia{sv}av))`, item properties, and `Event()` handling.

## 8. Simulator & tests

`src/sim.rs` implements the *server* side of both `org.pipewire.Telephony`
and the `org.pipewire` audio graph (including mute writes). The
`bluecall-sim` binary uses it against a **private** bus (it refuses the real
user bus), and `tests/integration.rs` runs the real orchestrator + real
watcher code against the real simulator over a real D-Bus session bus
(spawned with `dbus-run-session`) asserting the full flow:

incoming → pill+notification → Answer() → active → mute (node actually muted)
→ unmute → Hangup() → ended → hide → service restart recovery → duplicate
event suppression.

Unit tests cover the call state machine, duplicate-event filtering, mute
transitions, tray menu layout, config round-trip, MAC/UUID parsing, notification
redaction, and autostart file generation.

## 9. Autostart

`systemd` user unit (`graphical-session.target`), enabled/disabled through
the systemd D-Bus user manager from the settings toggle. If the user manager
is unreachable, BlueCall falls back to an XDG autostart `.desktop` file. The
app always runs as the normal user.
