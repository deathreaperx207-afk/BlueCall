# BlueCall Qt 6 migration notes — implementation status

## Status

**Migration is not complete.** The in-process Rust static-library bridge and Qt controller exchange typed tagged commands and serialized snapshots. The bridge starts the preserved BlueZ, HFP, PipeWire, PBAP, notification, power and portal actors and routes user call/contact commands through the original reducer. GitHub Actions run `49837622330` successfully compiled the Rust backend and Qt app, ran backend/source regression tests, smoke-tested `--version`/`--help`, and built a Fedora 45 RPM/SRPM. The `bluecall-qt-linux-x86_64` and `bluecall-qt-fedora-rpm` artifacts are retained for seven days. This is build-level verification only, not hardware or desktop acceptance, and the migration must not yet be treated as a replacement for GTK BlueCall. It contains no simulated caller, device, contact, history or call state.

## Source provenance

`../reference/gtk4-rust/` contains the complete supplied source tree. The source archive SHA-256 is `38b36fd2e9d830c7e405daa31cc013e56d37fab7297ef5988313d1c72c2842b9`. The imported source, Cargo manifest/lock, scripts, packaging, tests and all screenshot trees are retained. See `reference/gtk4-rust/IMPORT_SOURCE_ARCHIVE.md` and `SOURCE_FILE_INVENTORY.tsv`. The archive's prebuilt RPM was excluded; its RPM spec and all source packaging inputs were kept.

## Architecture decisions / current implementation

- **UI:** Qt 6.5+ Qt Quick/QML in `qt6/qml/`, with the Basic Controls style, black canvas, restrained charcoal surfaces, green call action and portrait dialer proportions matching the supplied screenshot sets.
- **UI-to-backend API:** `src/AppController` is a Qt-thread QObject facade. It queues tagged commands through a narrow C ABI and polls a JSON snapshot on a 250 ms Qt timer. Rust owns call state and all async/service work; QML never calls D-Bus or PipeWire. The C ABI uses `serde`-validated action objects rather than exposing Rust layouts or QObject pointers. It is an in-process static library, not a daemon.
- **Rust reuse:** `backend/src/lib.rs` points at the original source modules for call state, BlueZ, telephony, PipeWire, PBAP, contacts, recents, D-Bus utilities, settings, notifications, power and portal events. The in-process backend applies the original reducer and dispatches its effects to the original actors. GTK-owned `app.rs`, UI and tray modules are excluded. `Cargo.lock` is a reduced lock graph based on the authoritative archive lock; builds use `cargo build --locked`.
- **Bridge decision:** CXX-Qt was not selected because no Rust/Qt toolchain was available to verify ABI and async/thread-affinity compatibility. The current alternative is a small same-process C ABI, with queued Tokio commands and snapshots; it adds no external service. It still requires ABI/runtime test coverage and a decision on snapshot notification vs. a CXX-Qt signal bridge; the Fedora 45 RPM build now passes in CI. No claim is made that CXX-Qt was benchmarked or tested.
- **Floating windows:** `CallCapsule.qml` and `CallCard.qml` are call-scoped `Qt.Tool` surfaces with no global mouse/keyboard grabs; their visibility derives from real backend state. The expanded header has a dedicated drag region which does not overlap Settings or Close. Call teardown hides the expanded window. This is a source-level safe default, not proof of compositor behavior.
- **KDE:** LayerShellQt/wlroots layer-shell integration and X11 placement/work-area support are not implemented or tested. Generic frameless Qt windows cannot be treated as proof of Wayland positioning, stacking, or click-outside-collapse support. The current capsule's `Screen` coordinates are a prototype and are not guaranteed on Wayland.
- **Keypad:** The suggestion viewport is reserved at a fixed 76 logical pixels; suggestions scroll and clip inside that viewport. Key buttons remain 94×53 logical pixels. The QML source guard verifies those invariants, but Qt runtime geometry has not yet been measured.

## Build and test

The GitHub Actions workflow at `.github/workflows/qt6-build.yml` provisions Qt 6.9, Rust 1.93, ICU compatibility and PipeWire development dependencies on Ubuntu 24.04, builds the Qt executable and Rust static library, runs Cargo/source tests, and builds/uploads a Fedora 45 RPM and SRPM. Artifacts are retained for seven days. Cargo resolves and persists a corrected backend lockfile on this branch before the build. The Fedora RPM recipe now builds successfully in the GitHub Fedora 45 container; downloading/installing the RPM and testing its desktop integration remain outstanding. For a local build on Fedora with Qt 6.5+ installed, use:

```sh
cmake -S qt6 -B qt6/build -DCMAKE_BUILD_TYPE=Release
cmake --build qt6/build --parallel
ctest --test-dir qt6/build --output-on-failure
```

The source-level regression guard can run independently:

```sh
python3 qt6/tests/layout_regressions.py qt6
```

Local verification in this sandbox remains blocked (the Qt SDK and Rust toolchain are not installed locally), but GitHub run `49837622330` successfully configured CMake, compiled the Rust static library and C++/QML executable, passed CTest including Cargo backend tests and source layout regressions, ran the CLI version/help smoke tests, and built the Fedora 45 RPM/SRPM. No RPM installation test, live D-Bus simulation, GTK-vs-Qt screenshot comparison, Wayland/X11 interaction/compositor behavior, PipeWire device test, Bluetooth test or phone hardware acceptance ran. Those results remain unverified.

## Subsystem mapping / parity checklist

| Existing GTK capability | Reuse path / Qt counterpart | Status |
|---|---|---|
| Reducer, calls, transitions, timers, number matching | Original `core/` behind in-process Rust runtime | Compiled in CI; runtime behavior not hardware-tested |
| BlueZ discovery and paired-device monitor | Original `bluetooth/` actor | Compiled in CI; Bluetooth hardware not tested |
| PipeWire graph, mute, links, audio hand-off | Original `audio/` actor | Compiled in CI; live graph not tested |
| HFP call control, call waiting, DTMF, transport | Original `telephony/` actor | Compiled in CI; not simulated or hardware-tested |
| PBAP contact and history synchronization | Original `pbap/`, `contacts/`, `recents/` | Compiled in CI; phone synchronization not tested |
| Local control bus / single-instance | Original `control.rs`; Qt CLI remote calls | Compiled in CI; no multi-process test |
| Tray / autostart / settings persistence | Qt `QSystemTrayIcon`, XDG autostart adapter, original `config.rs` | Compiled in CI; not desktop-tested |
| Capsule / expanded call card | `CallCapsule.qml`, `CallCard.qml` | Compiled in CI; compositor placement/interaction unverified |
| Keypad, recents, contacts, settings | QML pages and controller models | Compiled in CI; connected to snapshots; feature parity/details incomplete |
| KDE Wayland, X11 fallback | Qt tool surfaces / display capability guard | Wayland LayerShellQt missing; X11 positioning is unverified and basic |
| Fedora RPM / desktop entry / icon | `packaging/` | Fedora 45 RPM/SRPM built in CI; install/runtime not tested |

## Acceptance suite not yet performed

All real functionality acceptance items remain open, including Bluetooth discovery/HFP, incoming/outgoing calls, audio routing/transfer, mute, remote hang-up, PBAP contacts/history, suggestions, tray, single instance, desktop click-through after call teardown, Settings/Close first-click interaction, header dragging, stable keypad coordinates, KDE Wayland and X11, and real hardware. See the source project's testing matrix at `reference/gtk4-rust/docs/TESTING.md` and preserve every test when wiring the bridge.
