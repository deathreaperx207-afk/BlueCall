# BlueCall Qt Quick migration preview

This directory is an in-progress Qt 6/QML migration. It connects the QML controller to the preserved Rust call-state and Bluetooth/HFP/PipeWire/PBAP actors through an in-process static-library bridge; it does not simulate devices, callers, contacts or call state. The GitHub Actions runner has successfully compiled the Qt application and Rust backend and passed the backend/source regression tests. It has not passed hardware or desktop acceptance: full settings parity, KDE Wayland layer-shell, and several desktop integrations remain incomplete. Keep the original GTK/Rust app at `../reference/gtk4-rust/` installed until the migration passes the acceptance suite.

Latest successful build and Fedora RPM package: [GitHub Actions run 49837622330](https://github.com/deathreaperx207-afk/BlueCall/actions/runs/49837622330). Download `bluecall-qt-fedora-rpm` for the Fedora 45 RPM and source RPM, or `bluecall-qt-linux-x86_64` for the raw Ubuntu executable. Artifacts are retained for 7 days.

See [`QT6_MIGRATION_NOTES.md`](QT6_MIGRATION_NOTES.md) for architecture, known limitations, test status and the backend reuse map.

## Build the migration preview (Fedora)

Install Qt 6.5+, Rust/Cargo 1.93+, PipeWire 1.4+ development packages, and CMake (`qt6-qtbase-devel`, `qt6-qtdeclarative-devel`, `qt6-qtquickcontrols2-devel`, `pipewire-devel`, `cargo`, `rust`, `clang`, `cmake`, `gcc-c++`), then:

```sh
cmake -S qt6 -B qt6/build -DCMAKE_BUILD_TYPE=Release
cmake --build qt6/build --parallel
ctest --test-dir qt6/build --output-on-failure
```

The Rust backend crate at `backend/` compiles the preserved non-GTK actors into an in-process static library with a small typed-command/snapshot C ABI. Build and bridge testing are still required before the RPM can be considered a usable application. Single-instance control, CLI remote commands, a native tray menu, background startup and an XDG autostart setting are present in source, but remain unbuilt and untested.

When an instance is running, the partial CLI surface is `bluecall-qt --toggle-dialer`, `--show-dialer [keypad|recents|contacts|settings]`, `--settings`, `--quit`, and `--version`. `--diagnose` is not ported yet. A KDE StatusNotifier tray icon provides Open, Settings, Start on login, and Quit actions. These paths are source-implemented but still untested here.

The GitHub workflow also builds the Fedora 45 **migration preview** RPM. Download the `bluecall-qt-fedora-rpm` artifact from the latest successful run, unzip it, and install the binary RPM (not the `.src.rpm`) with `sudo dnf install ./path/to/bluecall-qt-preview-*.rpm`. The local build script is `qt6/packaging/rpm/build-rpm.sh`; it requires `rpm-build` and the Qt/Rust/PipeWire development packages. This preview has not passed desktop or phone hardware acceptance; do not replace the GTK package yet.
