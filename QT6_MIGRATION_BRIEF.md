# BlueCall Qt 6 / Qt Quick Recreation Brief

## Mission

Recreate the supplied BlueCall application using **Qt 6 and Qt Quick/QML**, preserving the current product's appearance and user-facing behavior. The supplied GTK4/Rust implementation in `reference/gtk4-rust/` is the source of truth for behavior, protocols, domain logic, packaging expectations and test scenarios. Screenshots in that project are the visual source of truth.

This is a framework migration, not a product redesign.

## Hard requirements

1. Preserve the current visual identity: pure/near-black AMOLED background, subtle borders, rounded surfaces, muted secondary text, restrained accent colors, compact floating call capsule, expanded call card, and the existing dialer layout.
2. Preserve all working functionality: Bluetooth device readiness, HFP telephony integration, incoming/outgoing/waiting calls, answer/decline/hang-up, DTMF tones, mute, audio transfer to phone/laptop, caller identity, contacts, recents, keypad search suggestions, tray/menu actions, settings, autostart, single-instance behavior, CLI controls and diagnostics.
3. Keep the application primarily Rust. Reuse existing domain/backend code wherever practical. Use CXX-Qt or a similarly well-supported Rust↔Qt bridge after evaluating compatibility, maintenance and build implications. QML must not directly implement or duplicate telephony protocol logic.
4. Do not use web services, cloud services, a mandatory local HTTP server, an Android companion app, or any server-side dependency. Communication remains local through the existing BlueZ, D-Bus, PipeWire and OBEX interfaces.
5. Do not remove functionality to make the port easier. Do not simulate success or use mock services in production.
6. Do not alter repository history or overwrite the GTK reference tree. Implement the Qt application in a new clearly separated directory, e.g. `qt6/` or `src-qt/`.
7. Keep the existing GTK application buildable until the Qt replacement passes the full acceptance suite. Avoid deleting or renaming the GTK source.

## Reference project: inspect before coding

Read these files first:
- `reference/gtk4-rust/README.md`
- `reference/gtk4-rust/docs/ARCHITECTURE.md`
- `reference/gtk4-rust/docs/TESTING.md`
- `reference/gtk4-rust/docs/TROUBLESHOOTING.md`
- `reference/gtk4-rust/Cargo.toml`
- all modules under `reference/gtk4-rust/src/core/`, `telephony/`, `bluetooth/`, `audio/`, `pbap/`, `contacts/`, `recents/`, `bus.rs`, `control.rs`, `tray.rs`, `config.rs`, and `cli.rs`
- all supplied screenshots.

Treat the implementation and docs as the canonical behavioral specification. Do not infer undocumented protocol behavior where the source is explicit.

## Suggested architecture

### Rust backend
Retain/reuse the existing Rust subsystems:
- pure call state model, reducer, events, number matching and timers;
- BlueZ device/profile monitoring;
- PipeWire telephony graph discovery, mute and audio-link management;
- D-Bus telephony gateway/call/transport operations;
- PBAP session, vCard parsing, contact cache and call history;
- settings persistence, diagnostics, CLI, autostart and single-instance control;
- tray integration where it remains compatible with Plasma.

Expose a narrow, typed, asynchronous UI-facing API to QML. Keep protocol work off the GUI thread. Deliver state changes through queued Qt signals/properties/models. Ensure QObject lifetime, thread affinity, cancellation and shutdown are explicit. Never call QML objects from backend worker threads.

Evaluate CXX-Qt support for the installed Qt 6 and Rust toolchain, then document the chosen versions. If CXX-Qt cannot safely expose required async types, define a clean message/event bridge rather than blocking the GUI thread.

### Qt 6 front end
Use Qt Quick Controls 2 / QML for the interface and Qt 6 scene graph for rendering. Prefer native Qt Quick components and a small design-token layer over a large third-party theme dependency.

Create distinct UI components for:
- compact floating call capsule;
- expanded incoming/active/waiting call card;
- dialer window with keypad, contact suggestions, recents and contacts tabs;
- settings;
- status/tray integration.

Keep the keypad in a stable, fixed layout region. Dynamic suggestions must never move the keypad. Preserve current button dimensions and typography from the screenshots.

### KDE / Wayland / X11 integration
Investigate Qt Wayland and LayerShellQt for the floating controller. Confirm actual support and limitations on Fedora KDE Plasma. On X11, implement the equivalent positioning, stacking and focus behavior without regressing standard desktops.

The floating capsule/card must:
- remain at the bottom-right with the same inset and spacing as the supplied screenshots;
- avoid stealing focus when calls arrive;
- collapse when clicking outside, while preserving normal desktop pointer interaction;
- clean up every overlay/input surface and release grabs on every termination path;
- never leave an invisible window intercepting mouse input after local or remote hang-up.

Do not assume a generic Qt::Tool/frameless window is sufficient for Wayland layer-shell behavior. Verify compositor protocol requirements.

### Window interaction correctness
The expanded call header must have a dedicated drag region. Settings and Close controls must be independent hit targets and must not be captured by the drag gesture. First-click activation must be reliable.

On call termination, centralize teardown for local hang-up, remote hang-up, Bluetooth loss and telephony service loss. Unmap/destroy stale surfaces, disconnect obsolete event handlers, release pointer/keyboard grabs/captures, clear focus/interaction state and restore desktop input immediately.

## Visual fidelity

Use screenshot comparison against the references. Preserve:
- black background and low-contrast outlines;
- capsule size, placement and compact hierarchy;
- expanded card proportions, avatar, caller name/number, timer, mute/audio-transfer/end-call controls and connection status;
- dialer window size, header, large entered number, suggestion region, keypad grid, call action and bottom navigation;
- contacts and recents layouts.

Do not add gradients, bright backgrounds, excessive shadows, decorative illustrations, new animations or gratuitous UI elements. Keep current design unless a behavior or platform requirement makes a minimal adjustment necessary.

## Build and packaging

Target Fedora 45 x86_64 first, but keep the project portable across supported Fedora versions.
- Provide reproducible CMake/qmake (prefer CMake) and Cargo build instructions.
- Package Qt runtime dependencies correctly for RPM distribution.
- Keep desktop entry, icon, autostart, tray, CLI and diagnostic commands working.
- Avoid bundling duplicate Qt libraries unnecessarily.
- Keep release builds stripped and optimized.
- Do not require network access at runtime.
- CI must build and test both the preserved GTK reference and the new Qt implementation during migration.

## Testing and acceptance

Port or reproduce the existing tests. Do not weaken assertions merely to pass.
- Call-state reducer and transition tests.
- D-Bus telephony simulation: discover gateway, incoming/outgoing/waiting calls, answer/decline/hang-up, multi-call operations, DTMF, transfer, service-loss recovery.
- BlueZ monitor tests.
- PipeWire graph, mute, suspend/resume, link creation/removal tests.
- PBAP sessions, vCard parsing, contacts and history.
- single-instance and CLI control tests.
- settings and persistence tests.
- QML component tests and screenshot tests.
- X11 and Wayland tests where practical; explicitly test KWin/Plasma rather than assuming sway coverage proves KWin.
- real Fedora KDE + Android hardware checklist.

Mandatory UI regression checks:
1. Expand an active call, end locally, then immediately click elsewhere on the desktop. No click may be swallowed.
2. Repeat with remote hang-up and Bluetooth/telephony service loss.
3. Click Settings and Close repeatedly. Each must work on the first click and must not initiate dragging.
4. Drag only the non-interactive header region. Window dragging must still work.
5. Enter digits that yield zero, one and many suggestions; delete digits. The keypad must remain at exactly the same vertical position and retain its existing dimensions.
6. Collapse by clicking outside; underlying desktop clicks must work normally.
7. Incoming calls must not steal focus from the user's active application.

## Migration phases

1. Audit the reference code and produce a subsystem/API mapping. Identify which Rust modules can be reused unchanged and which need a Qt bridge.
2. Create the Qt 6 application skeleton and build pipeline without changing the GTK tree.
3. Integrate the Rust backend behind a typed bridge; prove real D-Bus and PipeWire interactions before porting the full UI.
4. Implement visual components incrementally, matching screenshots.
5. Port tray, floating windows, KDE/Wayland layer-shell, X11 behavior and CLI/single-instance controls.
6. Port tests, add the required regression tests and perform hardware testing.
7. Compare GTK and Qt versions feature by feature; only then propose making Qt the default application.

## Required deliverables

- Qt 6/QML implementation in a separate directory.
- Reusable Rust backend and typed UI bridge.
- Build scripts and Fedora RPM packaging.
- Automated test suite and CI workflow.
- Screenshot comparison evidence.
- `QT6_MIGRATION_NOTES.md` containing architecture decisions, dependency versions, supported Wayland/X11 behavior and known limitations.
- A feature parity checklist mapping every GTK feature/test to its Qt counterpart.
- No removal of GTK reference code during this phase.

## Final instruction

First inspect the full reference project. Then implement a faithful Qt 6 migration with the same working functionality and visual design. Do not make unrelated changes, simplify features away, change the product identity, or claim hardware/compositor support without testing it.
