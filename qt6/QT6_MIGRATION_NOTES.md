# BlueCall Qt 6 migration notes — implementation status

## Status

**Migration is not complete.** This commit establishes the source-of-truth import, a Qt Quick screen scaffold, a source-linked Rust backend crate boundary, packaging metadata and layout regression guards. It does not yet connect the Qt process to the Rust actors and must not be installed as a replacement for GTK BlueCall. The UI deliberately reports “Backend integration pending”, disables call actions and contains no simulated caller, device, contact, history or call state.

## Source provenance

`../reference/gtk4-rust/` contains the complete supplied source tree. The source archive SHA-256 is `38b36fd2e9d830c7e405daa31cc013e56d37fab7297ef5988313d1c72c2842b9`. The imported source, Cargo manifest/lock, scripts, packaging, tests and all screenshot trees are retained. See `reference/gtk4-rust/IMPORT_SOURCE_ARCHIVE.md` and `SOURCE_FILE_INVENTORY.tsv`. The archive's prebuilt RPM was excluded; its RPM spec and all source packaging inputs were kept.

## Architecture decisions / current implementation

- **UI:** Qt 6.5+ Qt Quick/QML in `qt6/qml/`, with the Basic Controls style, black canvas, restrained charcoal surfaces, green call action and portrait dialer proportions matching the supplied screenshot sets.
- **UI-to-backend API:** `src/AppController` is a typed property/invokable contract. It currently fails closed; it emits no successful state changes. Connect its commands and state notifications to a real Rust runtime before enabling any action.
- **Rust reuse:** `backend/src/lib.rs` points at the original source modules for call state, BlueZ, telephony, PipeWire, PBAP, contacts, recents, D-Bus utilities, settings, notifications and power events. This avoids copying or rewriting protocol logic and excludes GTK-owned `app.rs`, UI and tray modules. The crate has not yet been built in this environment and is not yet linked to Qt.
- **Bridge evaluation:** CXX-Qt has not been selected or claimed compatible. At implementation time, this sandbox had no `cargo`, `rustc`, CMake, Qt6 pkg-config metadata or `qmake6`, so the actual Rust/Qt toolchain and Qt version could not be queried. The next integration step is to record Fedora's tested Qt and Rust versions, verify current CXX-Qt requirements against them, and then implement a typed queued bridge. Do not introduce an HTTP server or a mandatory separate daemon.
- **Floating windows:** `CallCapsule.qml` and `CallCard.qml` are call-scoped `Qt.Tool` surfaces with no global mouse/keyboard grabs; their visibility derives from real backend state. The expanded header has a dedicated drag region which does not overlap Settings or Close. Call teardown hides the expanded window. This is a source-level safe default, not proof of compositor behavior.
- **KDE:** LayerShellQt/wlroots layer-shell integration and X11 placement/work-area support are not implemented or tested. Generic frameless Qt windows cannot be treated as proof of Wayland positioning, stacking, or click-outside-collapse support. The current capsule's `Screen` coordinates are a prototype and are not guaranteed on Wayland.
- **Keypad:** The suggestion viewport is reserved at a fixed 76 logical pixels; suggestions scroll and clip inside that viewport. Key buttons remain 94×53 logical pixels. The QML source guard verifies those invariants, but Qt runtime geometry has not yet been measured.

## Build and test

The Fedora package and Qt build entry point are scaffolding. On a Fedora host with Qt 6.5+ installed, use:

```sh
cmake -S qt6 -B qt6/build -DCMAKE_BUILD_TYPE=Release
cmake --build qt6/build --parallel
ctest --test-dir qt6/build --output-on-failure
```

The source-level regression guard can run independently:

```sh
python3 qt6/tests/layout_regressions.py qt6
```

No Qt/C++ compile, QML engine launch, RPM build, CXX-Qt compatibility check, D-Bus simulation, GTK-vs-Qt screenshot comparison, Wayland/X11 interaction, PipeWire test, Bluetooth test or phone hardware test ran in this sandbox. Results must remain marked unverified until run on the stated environment.

## Subsystem mapping / parity checklist

| Existing GTK capability | Reuse path / Qt counterpart | Status |
|---|---|---|
| Reducer, calls, transitions, timers, number matching | `backend` imports `core/`; keypad UI | Rust source linked by path; Qt runtime bridge pending |
| BlueZ discovery and paired-device monitor | `backend` imports `bluetooth/` | Not started at runtime |
| PipeWire graph, mute, links, audio hand-off | `backend` imports `audio/` | Not started at runtime |
| HFP call control, call waiting, DTMF, transport | `backend` imports `telephony/` | Not started at runtime |
| PBAP contact and history synchronization | `backend` imports `pbap/`, `contacts/`, `recents/` | Not started at runtime |
| Local control bus / CLI / single-instance | Original `control.rs`, `cli.rs` preserved; Qt equivalent pending | Not ported |
| Tray, autostart, diagnostics, settings persistence | Original modules/docs retained; Qt equivalents pending | Not ported |
| Capsule / expanded call card | `CallCapsule.qml`, `CallCard.qml` | Visual scaffold only; placement/interaction unverified |
| Keypad, recents, contacts, settings | QML pages | Screens scaffolded; backend datasets/actions unavailable |
| KDE Wayland, X11 fallback | LayerShellQt / X11 platform integration | Not implemented or tested |
| Fedora RPM / desktop entry / icon | `packaging/` | Preview packaging scaffold only |

## Acceptance suite not yet performed

All real functionality acceptance items remain open, including Bluetooth discovery/HFP, incoming/outgoing calls, audio routing/transfer, mute, remote hang-up, PBAP contacts/history, suggestions, tray, single instance, desktop click-through after call teardown, Settings/Close first-click interaction, header dragging, stable keypad coordinates, KDE Wayland and X11, and real hardware. See the source project's testing matrix at `reference/gtk4-rust/docs/TESTING.md` and preserve every test when wiring the bridge.
