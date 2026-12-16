# BlueCall Qt Quick migration preview

This is an in-progress Qt 6/QML migration, not a replacement for the GTK application yet. It connects the Qt UI to the preserved Rust call-state and Bluetooth/HFP/PipeWire/PBAP actors through an in-process static-library bridge; it does not simulate devices, callers, contacts or call state. Keep the GTK BlueCall package installed until desktop and phone-hardware acceptance is complete.

## Verified RPM and startup fix

The latest full build and Fedora RPM install/smoke-test passed in [GitHub Actions run 49879570845](https://github.com/deathreaperx207-afk/BlueCall/actions/runs/49879570845). Download the `bluecall-qt-fedora-rpm` artifact from that run. It contains the rebuilt Fedora 45 RPM and source RPM; artifacts are retained for seven days. The clean Fedora test installed the RPM, confirmed `/usr/bin/bluecall` links to `/usr/bin/bluecall-qt`, ran the CLI as an unprivileged user, verified session and system D-Bus access, and launched the application offscreen for 12 seconds. The app reported one QML root object and no QML load warnings/errors. Fedora 45's Qt base package was Qt 6.12.1.

The reported keypad startup failure was fixed by moving the letter label's spacing to `font.letterSpacing`. The startup test also exposed and fixed missing `import BlueCall` declarations in QML files using the module-local `RoundAction` component. The keypad styling and dimensions remain guarded by the source regression test. This is a headless QML startup check, not a human visual-rendering, compositor, or hardware call test.

### Download, install, and launch

From a machine with GitHub CLI access:

```sh
gh run download 49879570845 --name bluecall-qt-fedora-rpm
rpm_file="$(find . -type f -name 'bluecall-qt-preview-*.rpm' ! -name '*.src.rpm' | head -n 1)"
sudo dnf install "$rpm_file"
bluecall
```

`bluecall-qt` remains installed and usable as the original executable name. Run both commands as your normal desktop user in a logged-in session; do not run the GUI as root. CLI checks include `bluecall --version` and `bluecall --help`.

## Build and tests (Fedora)

Install Qt 6.5+, Rust/Cargo 1.93+, PipeWire 1.4+ development packages, and CMake (`qt6-qtbase-devel`, `qt6-qtdeclarative-devel`, `qt6-qtquickcontrols2-devel`, `pipewire-devel`, `cargo`, `rust`, `clang`, `cmake`, `gcc-c++`), then:

```sh
cmake -S qt6 -B qt6/build -DCMAKE_BUILD_TYPE=Release
cmake --build qt6/build --parallel
ctest --test-dir qt6/build --output-on-failure
```

The Rust backend crate at `backend/` compiles the preserved non-GTK actors into an in-process static library with a small typed-command/snapshot C ABI. The Fedora RPM recipe is `qt6/packaging/rpm/bluecall-qt.spec`; the CI build script is `qt6/packaging/rpm/build-rpm.sh`.

## Known limitations

Full settings parity, KDE Wayland layer-shell/positioning, X11 placement, visual desktop integration, Bluetooth discovery/HFP, live PipeWire routing, PBAP phone synchronization, and real incoming/outgoing call behavior have not passed acceptance testing. The smoke test exercises D-Bus availability/connectivity and QML startup only. See [`QT6_MIGRATION_NOTES.md`](QT6_MIGRATION_NOTES.md) for architecture, test scope, and the subsystem reuse map.
