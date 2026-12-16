# BlueCall Qt 6 frontend prototype

This directory is the start of the Qt Quick migration, separate from the preserved GTK project in `../reference/gtk4-rust/`.

## Build

On Fedora, install the Qt development packages (`qt6-qtbase-devel`, `qt6-qtdeclarative-devel`, `cmake`, and a C++ compiler), then:

```sh
cmake -S qt6 -B build/qt6 -DCMAKE_BUILD_TYPE=Release
cmake --build build/qt6
```

The current host has no Qt, CMake, Cargo, or Rust compiler available, so this command cannot be run locally. GitHub Actions workflow `.github/workflows/qt6-build.yml` installs Qt 6 development/runtime QML modules and runs the CMake build, source-level checks, and an offscreen QML load smoke test on Ubuntu 24.04. The workflow has passed on the current branch. `build/` output must not be committed.

The CI `--smoke` check verifies only that the frontend QML instantiates and stays alive briefly; it does not test call behavior or Rust integration. CI also creates and uploads a short-lived Fedora RPM of this **prototype frontend** (not a complete BlueCall replacement); the artifact is retained for 14 days on the GitHub Actions run.

## Current scope and limitations

The QML files establish the first visual/component skeleton: black dialer window, fixed-height suggestion slot and keypad geometry, floating capsule, and expanded call card with isolated settings/close buttons and a dedicated draggable header. Screen tabs and some controls are present only as front-end placeholders.

**This is not a functional migration yet.** There is no Rust↔Qt bridge, no Bluetooth or telephony integration, no live suggestions/contacts/recents/settings model, no actual call control, and the capsule/card are not yet wired to real call state. Button handlers deliberately do not claim to perform those operations. No generated screenshot has yet been compared against the GTK screenshots. Wayland layer-shell positioning and X11 placement are also not implemented. Do not use this frontend as a replacement for the working GTK application.

## Intended integration boundary

The source currently combines GTK shell code in `src/app.rs` with the Rust domain and service actors. GTK types appear in the public crate's UI and shell modules. A Qt migration must first split out the I/O-free `core`, then expose a narrow backend-owned API for state snapshots and typed commands while retaining the D-Bus/BlueZ/PipeWire/PBAP actors. UI protocol logic must not be duplicated in QML.

CXX-Qt remains the candidate in-process bridge, but compatibility with the source's Rust 1.93 minimum, a concrete Qt toolchain and its async/thread-affinity requirements has not been verified on this host. Before selecting it, test the actual supported versions and ensure all QObject updates are marshalled to the GUI thread. If this cannot be achieved cleanly, a local session-D-Bus bridge with documented typed methods/signals is the fallback; it must not become a separately installed mandatory server.

A generic Qt frameless window is not sufficient for Wayland layer-shell positioning. The controller must be implemented and verified with KDE's available layer-shell protocol/library, and separately positioned on X11. Until those paths and teardown tests exist, no Plasma behavior is claimed.
