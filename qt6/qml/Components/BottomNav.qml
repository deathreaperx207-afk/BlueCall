import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Rectangle {
    id: nav
    property string activePage: "keypad"
    signal selected(string page)
    color: "#000000"
    border.color: "#1c1c1c"
    border.width: 1
    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        spacing: 4
        Repeater {
            model: [
                { page: "keypad", glyph: "▦", caption: "Keypad" },
                { page: "recents", glyph: "◷", caption: "Recents" },
                { page: "contacts", glyph: "♙", caption: "Contacts" }
            ]
            delegate: Item {
                required property var modelData
                Layout.fillWidth: true
                Layout.fillHeight: true
                Rectangle {
                    anchors.fill: parent
                    anchors.margins: 2
                    radius: 12
                    color: nav.activePage === modelData.page ? "#151515" : "transparent"
                }
                Column {
                    anchors.centerIn: parent
                    spacing: 1
                    Text { anchors.horizontalCenter: parent.horizontalCenter; text: modelData.glyph; color: "#aaaaaa"; font.pixelSize: 17 }
                    Text { anchors.horizontalCenter: parent.horizontalCenter; text: modelData.caption; color: "#929292"; font.pixelSize: 10 }
                }
                TapHandler { onTapped: nav.selected(modelData.page) }
            }
        }
    }
}
