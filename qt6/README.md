# BlueCall Qt Quick migration preview

This directory is the first Qt 6/QML migration scaffold, **not a working replacement dialer yet**. Call actions are intentionally disabled and no services, contacts or callers are simulated. Keep using the original GTK/Rust app at `../reference/gtk4-rust/` for real calls.

See [`QT6_MIGRATION_NOTES.md`](QT6_MIGRATION_NOTES.md) for architecture, known limitations, test status and the backend reuse map.

## Build UI scaffold (Fedora)

Install Qt 6.5+ development packages and CMake (`qt6-qtbase-devel`, `qt6-qtdeclarative-devel`, `qt6-qtquickcontrols2-devel`, `cmake`, `gcc-c++`), then:

```sh
cmake -S qt6 -B qt6/build -DCMAKE_BUILD_TYPE=Release
cmake --build qt6/build --parallel
ctest --test-dir qt6/build --output-on-failure
```

The Rust backend crate at `backend/` points at the original non-GTK Rust modules. It has not yet been connected to this UI. Build and bridge testing are still required before the RPM can be considered a usable application.

The current RPM recipe is explicitly a **UI preview** package:

```sh
qt6/packaging/rpm/build-rpm.sh
```

It requires `rpm-build` and Qt development packages. Do not replace the GTK package with this preview.
