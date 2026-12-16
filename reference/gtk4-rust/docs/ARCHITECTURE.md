# BlueCall architecture

BlueCall is one process with three layers:

```
                         ┌──────────────────────────────────────────────┐
                         │                GTK main thread               │
  tray click, buttons ──▶│  app.rs (shell)                              │
                         │    Event ─▶ core::reducer::reduce ─▶ Effects │
                         │    AppState (single owner)                   │
                         │    ui::overlay (controller)  ui::dialer      │
                         └───────▲──────────────────────────┬───────────┘
                           Event │ (async channel)          │ commands
        ┌────────────────────────┴───────────┐   ┌──────────▼───────────┐
        │ Tokio runtime (2 threads): D-Bus   │   │ PipeWire thread      │
        │  telephony  bluetooth  pbap  tray  │   │  audio (graph, mute, │
        │  notifications  portal  power      │   │  routing, release)   │
        │  control (single instance)         │   └──────────────────────┘
        └────────────────────────────────────┘
```

- **Core** (`src/core`) is pure: models, events, effects and the reducer. It
  does no I/O and never blocks, which is why a call action is never delayed
  by rendering or animation, and why the whole call logic is unit-tested
  without D-Bus.
- **Service actors** each own one external interface and translate between
  it and plain `Event`s / commands. They never touch application state.
- **UI** renders `AppState` through selectors (`core::state`) and reports
  user input as `Event`s. The two windows share nothing but the state: the
  floating controller cannot open the dialer and the dialer does not depend
  on the controller.

Everything is event-driven. After the initial enumeration at startup there
is no polling of BlueZ, the telephony service or PipeWire; the only timers
are the once-per-second call timer while a call is shown, UI animation frame
ticks while something animates, and reconnect backoff while a service is
away.

## Source layout

```
src/
  main.rs            command line entry point
  cli.rs             argument parsing
  app.rs             shell: owns AppState, runs reducer, dispatches effects
  control.rs         single instance + remote control on the session bus
  bus.rs             supervised D-Bus connections (reconnect with backoff)
  config.rs          settings (user file layered over /etc/bluecall)
  autostart.rs       XDG autostart entry handling
  diagnostics.rs     `bluecall --diagnose` and the settings-page summary
  logging.rs error.rs
  core/              pure domain logic
    model.rs           calls, gateways, phones, transport states
    event.rs           Event (inputs) and Effect (outputs)
    reducer.rs         the state machine
    state.rs           AppState and the selectors the UI reads
    number.rs          number normalisation, matching, validation
    backoff.rs time.rs
  telephony/         PipeWire native telephony (HFP)
    api.rs             interface names, signatures, property parsing
    mod.rs             discovery, signal handling, call control, transport
  bluetooth/         BlueZ: adapters, paired phones, connection state (read-only)
  audio/             PipeWire graph
    graph.rs           pure graph model: HFP node identification, routing rules
    pod.rs             SPA pod encoding/decoding for mute, volume, card profile
    mod.rs             PipeWire thread: registry, mute, links, audio release
  pbap/              Phone Book Access Profile
    client.rs          obexd client (CreateSession, Select, PullAll, ...)
    vcard.rs           vCard 2.1 / 3.0 / 4.0 reader
    cache.rs           optional on-disk cache
    mod.rs             actor: loads contacts and history on demand
  contacts/          contact model, in-memory store, search, caller matching
  recents/           call-history records, filters, merging
  tray.rs            StatusNotifierItem + menu
  notifications.rs   org.freedesktop.Notifications fallback
  portal.rs          reduced-motion setting from the XDG settings portal
  power.rs           suspend / resume from logind
  ui/
    overlay.rs         floating call controller (pill + card)
    placement.rs       pure placement geometry
    workarea.rs        X11 work area (_NET_WORKAREA)
    platform.rs        X11 window hints GTK 4 no longer exposes
    anim.rs            springs and easing
    dialer.rs keypad.rs recents_view.rs contacts_view.rs settings_view.rs
    theme.rs widgets.rs icons.rs
  sim/               simulated services (only with `--features sim` / tests)
tests/               integration tests against simulated D-Bus services
packaging/           spec, desktop entries, icons, defaults, diagnose script
scripts/             build-rpm, build-portable, install, uninstall, dev-sim
```

## Calls: HFP through PipeWire's telephony service

With the phone paired and *Phone calls* enabled, WirePlumber loads PipeWire's
Bluetooth plugin, whose native HFP backend plays the Hands-Free role (the
phone is the Audio Gateway). That backend publishes
`org.pipewire.Telephony` on the **session bus**. BlueCall is a client of it
and uses only what PipeWire's `telephony.c` implements:

| Object | Interface | Used members |
|---|---|---|
| `/org/pipewire/Telephony` | `org.freedesktop.DBus.ObjectManager` | `GetManagedObjects`, `InterfacesAdded/Removed` (gateways) |
| gateway | `org.freedesktop.DBus.ObjectManager` | same, for the gateway's calls |
| gateway | `org.pipewire.Telephony.AudioGateway1` | `Dial(s)`, `HangupAll()`, `HoldAndAnswer()`, `SendTones(s)` (`ReleaseAndAnswer()` is wired in the actor but has no button) |
| gateway | `org.pipewire.Telephony.AudioGatewayTransport1` | properties `State`, `Codec`, `RejectSCO`; `Activate()` |
| call | `org.pipewire.Telephony.Call1` | `Answer()`, `Hangup()`; properties `State`, `LineIdentification`, `IncomingLine`, `Name`, `Multiparty` |

Flow (`telephony/mod.rs`):

1. Subscribe to `InterfacesAdded`, `InterfacesRemoved` and
   `PropertiesChanged` for the service **before** enumerating, so nothing is
   missed in between.
2. `GetManagedObjects` on the manager for gateways, then on each gateway for
   its calls. This is the only enumeration; afterwards the actor follows
   signals. It keeps each object's full property set so a
   `PropertiesChanged` payload (changed keys only) becomes a complete model.
3. Call states map directly: `incoming`, `waiting`, `dialing`, `alerting`,
   `active`, `held`, `disconnected`.
4. Commands (`Answer`, `Hangup`, `HangupAll`, `Dial`, `SendTones`,
   `HoldAndAnswer`) are plain method calls; failures come back as events and
   are shown to the user.
5. When the service's bus name loses its owner (PipeWire or WirePlumber
   restarted) all gateways and calls are dropped, and re-discovered when the
   name returns. A lost bus connection is re-established with backoff by
   `bus.rs`.

The gateway's object is matched to the BlueZ device through the Bluetooth
address, so *Ready* is only reported when the selected phone's gateway
object really exists.

The call timer starts from the moment a call's state becomes `active`
(never when dialling starts) and uses a monotonic clock.

### Caller identity

`core::state` resolves the label in this order: the `Name` property from
HFP; a contact from the in-memory store whose number matches
`LineIdentification` (numbers are compared by their normalised significant
digits, see `core/number.rs`); the number itself; *Unknown caller*.

## Call audio: the PipeWire graph

`audio/mod.rs` runs a PipeWire main loop on its own thread and mirrors the
registry (nodes, ports, links, node `Props`) into the pure `audio::graph`
model.

- **Finding the phone's nodes.** Nodes are classified by the properties
  PipeWire and WirePlumber set on Bluetooth nodes (`api.bluez5.address`,
  `api.bluez5.profile`, `factory.name`, `media.class`, `bluez5.loopback`).
  No node id or exact node name is assumed.
- **Mute.** The *uplink* node is the one that consumes microphone audio and
  sends it to the phone. Mute sets the `mute` property in that node's
  `Props` param and the button shows the value PipeWire reports back. If no
  uplink node exists the control is disabled with an explanation; the
  laptop's microphone device itself is never muted.
- **Routing check.** A call counts as "routed through this laptop" when
  something feeds the uplink node and the phone's downlink reaches a
  playback device. With *Manage call audio links* enabled (default),
  BlueCall creates the two missing links itself if WirePlumber has not, and
  removes only the links it created.
- BlueCall never opens a capture or playback stream and therefore never
  sees audio samples.

### Transfer between laptop and phone

Transfer uses the transport interface of the gateway plus the profile of the
phone's Bluetooth card in PipeWire; the call itself is not touched (no
`Hangup`, no disconnect, no unpairing):

- **To phone:** set `RejectSCO = true` (so the phone's attempts to reopen
  the audio link are refused) and make PipeWire close the SCO link. The
  transport interface has no method for that (`Activate()` only opens the
  link, `RejectSCO` only refuses new ones), and suspending the phone's HFP
  nodes does not do it either: PipeWire keeps the link of a phone open for
  as long as the card profile that owns those nodes (`audio-gateway`) is
  active. The link is released when the card leaves that profile, so the
  audio thread sets the card's `Profile` to `off` and straight back to the
  profile that was active. Both requests are sent together and with
  `save = false`: the card is never left off, and the session manager does
  not store either as the user's choice. With the link closed the phone
  routes the call to its own earpiece, and the profile returns without
  nodes until the link is opened again.
- **To laptop:** set `RejectSCO = false` and call `Activate()`; PipeWire
  recreates the nodes when the link is up.
- **When the call ends** after its audio was moved to the phone (or after
  an attempt that failed), `RejectSCO` is set back to `false` so the next
  call gets its audio on the laptop.

`RejectSCO` changes are not signalled by PipeWire, so the value is read back
after it is set. The interface shows the new route only after the transport
`State` property has actually changed (`idle` for the phone, `active` for
the laptop); if that does not happen within a timeout the previous route is
kept and the failure is shown. When the gateway has no transport interface
the control is disabled with the reason.

## Contacts and call history: PBAP through obexd

`pbap/client.rs` talks to BlueZ's `org.bluez.obex` on the session bus:

1. `org.bluez.obex.Client1.CreateSession(address, {"Target": "pbap"})`
2. `org.bluez.obex.PhonebookAccess1.Select("int", phonebook)` with `pb`
   (contacts), `ich`, `och`, `mch`, `cch` (incoming, outgoing, missed,
   combined history)
3. `PullAll(targetfile, filters)` and then following the returned
   `org.bluez.obex.Transfer1` object's `Status` until `complete` or `error`
   (the client also implements `GetSize`, `List`, `Pull` and `Search`; the
   application does not call them – it downloads once and searches locally)
4. `Client1.RemoveSession`

obexd writes the vCards into a file in BlueCall's private directory under
`$XDG_RUNTIME_DIR` (mode `0700`); it is read once and deleted. `vcard.rs`
parses vCard 2.1, 3.0 and 4.0 including quoted-printable and base64 data,
folded lines, multiple numbers and embedded photos; photo URLs are ignored
so nothing is ever fetched from a network.

Contacts live in `contacts::Store` (in memory). Call history is requested
when the Recents tab opens and cached in memory. Only if the user enables
*Keep contacts between sessions* does `pbap/cache.rs` write JSON to
`~/.cache/bluecall` (directory `0700`, files `0600`, no photos).

An authorisation failure (the phone refusing or the user declining the
prompt) is reported as "access denied" with instructions, not as an empty
list.

## Bluetooth state: BlueZ (read-only)

`bluetooth/mod.rs` reads `org.bluez` on the system bus through its
ObjectManager and `PropertiesChanged`: adapters (`Powered`), devices
(`Paired`, `Connected`, `UUIDs`, `Alias`, `Icon`). A device counts as a
phone when it offers the HFP (or HSP) Audio Gateway UUID, or, while BlueZ
has not resolved its UUIDs yet, when its icon is `phone`. BlueCall never
calls a method that changes Bluetooth state.

The status shown to the user is derived in `core::state` from BlueZ, the
telephony service and PBAP together; see the table in the README.

## The floating call controller

`ui/overlay.rs` builds one small window with two faces, the pill and the
card, and animates between them with a spring (`ui/anim.rs`).

- **Wayland:** a `zwlr_layer_shell_v1` surface (via gtk4-layer-shell) on the
  overlay layer, anchored to the chosen corner with the configured margins,
  keyboard interactivity `none` (it can never take focus) and an exclusive
  zone of 0, which makes the compositor keep it inside the area that panels
  leave free. While the card is expanded, a second transparent full-screen
  layer surface underneath catches the click that collapses it.
- **X11:** an undecorated window with the notification window type,
  always-on-top, skip-taskbar/pager and a zero user time so the window
  manager does not focus it (`ui/platform.rs`). Its position comes from
  `ui/placement.rs` using `_NET_WORKAREA` (`ui/workarea.rs`), falling back
  to the monitor geometry minus the *Panel height* setting.
- If neither is possible, the incoming call is shown as a desktop
  notification with Answer / Decline actions instead.

The window is hidden (unmapped) whenever there is no call, so no empty
surface is ever left on screen. Buttons dispatch their `Event` immediately;
the animation only follows. With reduced motion (from the desktop through
the settings portal, or forced in the settings) state changes are applied
without animation.

## The dialer

`ui/dialer.rs` is a regular fixed-size window (400 × 660) with a view stack
and bottom navigation. It is built at startup but stays unmapped until an
explicit request presents it: the tray icon, the tray menu, or the remote
control (`control.rs`). No call event opens it.

## Background operation and recovery

- Started by the autostart entry with `--background`; no window is created
  at startup.
- `control.rs` owns `io.github.bluecall.BlueCall` on the session bus: a
  second start exits (or asks the first to open the dialer when started
  explicitly).
- `bus.rs` supervises both bus connections and reconnects with exponential
  backoff (`core/backoff.rs`). Actors wait on the handle and re-run their
  discovery on a new connection.
- Restarts of the telephony service and of BlueZ are followed through
  `NameOwnerChanged`: their objects are dropped when the name loses its
  owner and discovered again when it returns. obexd sessions and
  notifications are created per request, so a restarted obexd or
  notification server is simply used by the next request, and the tray item
  registers again when the tray host comes back.
- The PipeWire thread reconnects with backoff when the daemon goes away.
- `power.rs` listens for logind's `PrepareForSleep`; on resume every actor
  refreshes its view, since signals may have been missed while asleep.

## Simulation (development only)

`src/sim` contains in-process stand-ins for the telephony service, BlueZ and
obexd that implement the same D-Bus interfaces. They are compiled only with
`--features sim` and for tests. The release build does not contain them:
`bluecall --simulate` then exits with an error, and the RPM build checks
this. `scripts/dev-sim.sh` runs a scripted scenario in a private D-Bus
session (and a private Xvfb or headless sway), which is how the screenshots
in this repository were made.
