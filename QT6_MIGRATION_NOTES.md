# Qt 6 migration notes — in progress

## Source reference

The imported, authoritative GTK4/Rust project and source archive provenance are in `reference/gtk4-rust/`. The archive SHA-256, file inventory and excluded prebuilt RPM are documented in `reference/gtk4-rust/IMPORT_SOURCE_ARCHIVE.md`.

## Current implementation

`qt6/` contains a Qt Quick/QML UI prototype with the first dialer, keypad, capsule and call-card components. It is intentionally distinct from the source tree. The Qt frontend now configures, compiles, and passes an offscreen QML instantiation smoke test on GitHub Actions (Ubuntu 24.04); this is a frontend build check, not a complete migration. The UI is not connected to the Rust state machine/service actors and has no real Bluetooth or phone-call actions.

## Subsystem mapping

| Existing subsystem | Candidate Qt migration strategy | Status |
| --- | --- | --- |
| `core/{model,event,reducer,state,number,time,backoff}` | Retain Rust; expose snapshots/events through a typed bridge | Audit complete; bridge not implemented |
| `telephony`, `bluetooth`, `audio`, `pbap` | Reuse the existing async Rust actors without QML protocol duplication | Existing source audited; Qt path not wired |
| `contacts`, `recents`, `config`, `control`, `diagnostics` | Retain Rust domain/persistence; expose UI-facing APIs/models | Not wired |
| `ui/*`, GTK `app.rs`, GTK tray | Replace with Qt Quick components, Qt tray, platform-specific controller windows | QML prototype only |
| GTK shell + single-instance control | Separate GTK-independent Rust backend and GUI shell; preserve single-process ownership | Design work required |

## Bridge decision

No bridge is selected yet. CXX-Qt is the preferred candidate for an in-process Rust/Qt frontend, but it must be verified against the exact Qt SDK, CXX-Qt release, Rust 1.93 minimum from `Cargo.toml`, QObject ownership, Tokio lifecycle, cancellation, and GUI-thread delivery. It is not safe to state compatibility from this environment: Qt and Rust toolchains are absent.

Before adopting CXX-Qt, split GTK-dependent `app.rs` and `ui` from reusable backend modules and compile a minimal binding in CI on supported Fedora. Keep backend I/O on Tokio/PipeWire threads; deliver immutable snapshots and models via queued Qt-thread signals. A local session-bus API is the fallback if in-process binding introduces unacceptable coupling, and must remain within the same app process (no required standalone daemon).

## Platform and parity status

| Area | State |
| --- | --- |
| QML dark visual foundation | Initial component prototype; not screenshot-compared |
| Floating card/capsule cleanup on all termination paths | Not implemented or tested |
| KDE Wayland layer-shell | Not implemented; KWin not tested |
| X11 positioning/stacking | Not implemented or tested |
| D-Bus/BlueZ/PipeWire/PBAP reuse | Not bridged |
| RPM/desktop package | CPack RPM job added for the prototype UI; not yet runner-verified and not a production/full-app RPM |
| Automated Qt/QML tests | 3 source-contract tests pass locally; GitHub Actions CMake build and offscreen QML smoke passed on Ubuntu 24.04 |
| Real Bluetooth/HFP hardware | Not available / not tested |

Do not claim migration completion until every source test and the mandatory input, drag, keypad-layout, platform and real-hardware checks in `QT6_MIGRATION_BRIEF.md` have concrete passing evidence.
