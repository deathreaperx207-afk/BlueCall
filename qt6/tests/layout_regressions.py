#!/usr/bin/env python3
"""Source-level guards for critical layout/lifecycle contracts.

These checks are not a substitute for Qt Quick Test or compositor interaction
runs; they run on development hosts that do not have Qt installed.
"""
from pathlib import Path
import sys

root = Path(sys.argv[1])
keypad = (root / "qml/KeypadPage.qml").read_text()
capsule = (root / "qml/CallCapsule.qml").read_text()
card = (root / "qml/CallCard.qml").read_text()
controller = (root / "src/appcontroller.cpp").read_text()

checks = {
    "reserved suggestion viewport": "Layout.preferredHeight: 76" in keypad,
    "fixed keypad button dimensions": "width: 94" in keypad and "height: 53" in keypad,
    "suggestion list clips and scrolls independently": "clip: true" in keypad and "boundsBehavior: Flickable.StopAtBounds" in keypad,
    "call capsule exists only for live backend call": "controller.backendReady && controller.callActive" in capsule,
    "expanded call surface hidden on call teardown": "if (!callWindow.controller.callActive)" in card and "callWindow.visible = false" in card,
    "no explicit pointer or keyboard grabs": "grabMouse" not in capsule + card and "grabKeyboard" not in capsule + card,
    "independent drag-only header region": "id: dragRegion" in card and "id: settingsButton" in card and "id: closeButton" in card,
    "not a simulated backend": "actionRejected(m_connectionStatus)" in controller,
}
failed = [name for name, passed in checks.items() if not passed]
for name, passed in checks.items():
    print(f"{'PASS' if passed else 'FAIL'} {name}")
if failed:
    raise SystemExit(1)
