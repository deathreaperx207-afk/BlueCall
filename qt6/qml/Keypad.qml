import QtQuick
import QtQuick.Controls

Grid {
    id: keypad
    columns: 3
    spacing: 10
    property color surface: "#171717"
    property color foreground: "#f4f4f4"
    signal digitPressed(string value)
    Repeater {
        model: ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"]
        delegate: Item {
            width: 76; height: 68
            Rectangle {
                anchors.fill: parent
                radius: 34
                color: mouse.pressed ? "#303030" : keypad.surface
                border.color: "#292929"; border.width: 1
                Text {
                    anchors.centerIn: parent
                    text: modelData
                    color: keypad.foreground
                    font.pixelSize: 25
                    font.weight: Font.Light
                }
                MouseArea {
                    id: mouse; anchors.fill: parent
                    onClicked: keypad.digitPressed(modelData)
                }
            }
        }
    }
}
