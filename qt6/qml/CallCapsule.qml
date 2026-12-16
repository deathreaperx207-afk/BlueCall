import QtQuick
import QtQuick.Controls
import QtQuick.Window

Window {
    id: capsule
    width: 312; height: 76
    color: "transparent"
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
    property string caller: "No active call"
    property string subtitle: ""
    property bool inCall: false
    signal expandRequested()
    signal hangupRequested()
    Rectangle {
        anchors.fill: parent; radius: 24
        color: "#080808"; border.color: "#292929"; border.width: 1
    }
    MouseArea { anchors.fill: parent; z: 1; onClicked: capsule.expandRequested() }
    Row {
        z: 2
        anchors.fill: parent; anchors.leftMargin: 14; anchors.rightMargin: 12
        spacing: 12
        Rectangle {
            width: 46; height: 46; radius: 23; anchors.verticalCenter: parent.verticalCenter
            color: "#1e1e1e"
            Text { anchors.centerIn: parent; text: "●"; color: "#aaa"; font.pixelSize: 18 }
        }
        Column {
            width: 176; anchors.verticalCenter: parent.verticalCenter; spacing: 4
            Text { text: capsule.caller; color: "#f4f4f4"; font.pixelSize: 14; font.weight: Font.Medium; elide: Text.ElideRight; width: parent.width }
            Text { text: capsule.subtitle; color: "#999"; font.pixelSize: 11; elide: Text.ElideRight; width: parent.width }
        }
        Rectangle {
            width: 42; height: 42; radius: 21; anchors.verticalCenter: parent.verticalCenter
            color: "#b52f38"
            Text { anchors.centerIn: parent; text: "×"; color: "white"; font.pixelSize: 24 }
            MouseArea { anchors.fill: parent; onClicked: capsule.hangupRequested() }
        }
    }
}
