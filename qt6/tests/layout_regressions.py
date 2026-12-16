#!/usr/bin/env python3
"""Source-level guards (not a substitute for runtime/compositor testing)."""
from pathlib import Path
import sys

root = Path(sys.argv[1])
keypad = (root / "qml/KeypadPage.qml").read_text()
capsule = (root / "qml/CallCapsule.qml").read_text()
card = (root / "qml/CallCard.qml").read_text()
controller = (root / "src/appcontroller.cpp").read_text()
backend_manifest = (root / "backend/Cargo.toml").read_text()
backend_lib = (root / "backend/src/lib.rs").read_text()
backend_runtime = (root / "backend/src/runtime.rs").read_text()

checks = {
    "reserved suggestion viewport": "Layout.preferredHeight: 76" in keypad,
    "fixed keypad button dimensions": "width: 94" in keypad and "height: 53" in keypad,
    "keypad typography uses supported font property": "font.letterSpacing: 0.6" in keypad and "; letterSpacing:" not in keypad,
    "QML files using module-local controls import their module": all("import BlueCall" in (root / path).read_text() for path in ("qml/CallCard.qml", "qml/ContactsPage.qml", "qml/KeypadPage.qml", "qml/RecentsPage.qml")),
    "suggestion list clips and scrolls independently": "clip: true" in keypad and "boundsBehavior: Flickable.StopAtBounds" in keypad,
    "floating capsule requires a real call and supported backend": "controller.floatingSupported && controller.callActive" in capsule,
    "expanded call surface hides on call teardown": "if (!callWindow.controller.callActive)" in card and "callWindow.visible = false" in card,
    "no explicit pointer or keyboard grabs": "grabMouse" not in capsule + card and "grabKeyboard" not in capsule + card,
    "independent drag-only header region": "id: dragRegion" in card and "id: settingsButton" in card and "id: closeButton" in card,
    "in-process native bridge": "crate-type = [\"staticlib\"]" in backend_manifest and "bluecall_backend_send" in controller,
    "real backend actor startup (not mocks)": "telephony::spawn" in backend_runtime and "bluetooth::spawn" in backend_runtime and "audio::spawn" in backend_runtime and "sim::" not in backend_runtime,
    "authoritative Rust protocol modules reused": "pub mod telephony" in backend_lib and "pub mod bluetooth" in backend_lib and "pub mod pbap" in backend_lib,
    "single-instance control actor is retained": "control::acquire" in backend_runtime and "control::send" in backend_runtime,
    "native Qt system tray is present": "QSystemTrayIcon" in (root / "src/main.cpp").read_text(),
    "background autostart remains hidden": "bluecall-qt --background" in (root / "backend/src/autostart.rs").read_text() and "if (!bluecallBackground)" in (root / "qml/Main.qml").read_text(),
    "bluecall command alias is installed beside bluecall-qt": "file(CREATE_LINK" in (root / "CMakeLists.txt").read_text() and "%{_bindir}/bluecall" in (root / "packaging/rpm/bluecall-qt.spec").read_text(),
    "RPM installs under the standard prefix and config path": "-DCMAKE_INSTALL_PREFIX=%{_prefix}" in (root / "packaging/rpm/bluecall-qt.spec").read_text() and "${CMAKE_INSTALL_SYSCONFDIR}/xdg/autostart" in (root / "CMakeLists.txt").read_text(),
}
failed = [name for name, passed in checks.items() if not passed]
for name, passed in checks.items():
    print(f"{'PASS' if passed else 'FAIL'} {name}")
if failed:
    raise SystemExit(1)
