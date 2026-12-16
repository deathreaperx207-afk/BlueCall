# Arena AI handoff: BlueCall Qt 6 migration

Target branch: `qt6-migration-prep`

Read `QT6_MIGRATION_BRIEF.md` before changing code.

## Source-of-truth requirement

The full, current GTK4/Rust source project is the user-supplied archive `finalprompt(1).zip`. It must be attached to the Arena AI task as an input. The repository branch was created as a clean migration-preparation branch and currently contains the migration brief, not a verified full extraction of that ZIP. Do not treat the older prototype on `latest-2026-12-16` as the authoritative implementation.

After the archive is attached, inspect it and extract the project into `reference/gtk4-rust/` without modifying the original files. Keep the source as a read-only reference. Record the archive SHA-256 and an inventory of extracted files.

## Work rules

1. Audit the GTK source and current runtime behavior before editing.
2. Build the Qt 6 / Qt Quick / QML implementation in a new `qt6/` directory.
3. Preserve the GTK project as a reference. Do not replace it or change the default branch.
4. Reuse the existing Rust telephony, Bluetooth HFP, PipeWire, D-Bus, PBAP, call state, and device logic wherever technically sound. Use a maintained Rust/Qt integration approach and document the selected bridge.
5. Recreate the supplied AMOLED-black design accurately: floating call capsule, expanded call window, dialer, suggestions, contacts, recents, settings, and call controls.
6. Preserve the three required interaction fixes in the migration brief: reliable input cleanup when calls end, separate header drag and button hit regions, and a vertically fixed keypad when suggestions change.
7. Verify behavior on Fedora KDE Plasma with Wayland and X11 where supported. Separate automated results from real Bluetooth/HFP hardware results.

Do not claim that the source archive is in this branch until it has actually been extracted and committed.