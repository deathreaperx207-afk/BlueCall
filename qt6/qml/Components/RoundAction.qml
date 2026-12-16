import QtQuick
import QtQuick.Controls

Button {
    id: control
    property color surface: "#171717"
    property color foreground: "#f3f3f3"
    property color pressedSurface: "#303030"
    implicitWidth: 54
    implicitHeight: 54
    padding: 0
    background: Rectangle {
        radius: Math.min(width, height) / 2
        color: control.down ? control.pressedSurface : control.surface
        border.width: 1
        border.color: control.enabled ? "#292929" : "#202020"
    }
    contentItem: Text {
        text: control.text
        color: control.enabled ? control.foreground : "#555555"
        font.pixelSize: 21
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }
}
