"""Source-level regression checks for invariants that can be checked without Qt."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]


class LayoutContract(unittest.TestCase):
    def test_suggestion_region_is_fixed_and_keypad_dimensions_are_fixed(self):
        main = (ROOT / "qml/Main.qml").read_text()
        keypad = (ROOT / "qml/Keypad.qml").read_text()
        self.assertIn("height: 72", main)
        self.assertIn("Layout.preferredWidth: 248", main)
        self.assertIn("Layout.preferredHeight: 224", main)
        self.assertIn("width: 76; height: 68", keypad)
        self.assertIn("columns: 3", keypad)

    def test_card_controls_are_independent_from_drag_area(self):
        card = (ROOT / "qml/CallCard.qml").read_text()
        self.assertIn("id: dragArea", card)
        self.assertIn("onClicked: card.settingsRequested()", card)
        self.assertIn("onClicked: card.closeRequested()", card)
        self.assertNotIn("anchors.fill: parent\n                    onClicked: card.settingsRequested", card)

    def test_call_surface_does_not_use_an_invisible_fullscreen_overlay(self):
        capsule = (ROOT / "qml/CallCapsule.qml").read_text()
        self.assertIn("width: 312; height: 76", capsule)
        self.assertNotIn("Screen.width", capsule)
        self.assertNotIn("Screen.height", capsule)


if __name__ == "__main__":
    unittest.main()
