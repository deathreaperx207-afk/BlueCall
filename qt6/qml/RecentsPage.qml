import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 18
        anchors.rightMargin: 18
        anchors.topMargin: 12
        spacing: 14
        Label { text: "Recents"; color: "#d9d9d9"; font.pixelSize: 13 }
        TextField {
            Layout.fillWidth: true
            placeholderText: "⌕  Search calls"
            color: "#ededed"
            placeholderTextColor: "#858585"
            leftPadding: 14
            background: Rectangle { radius: 15; color: "#111111"; border.color: "#1b1b1b" }
        }
        RowLayout {
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: ["All", "Incoming", "Outgoing", "Missed"]
                delegate: Button {
                    required property string modelData
                    Layout.fillWidth: true
                    text: modelData
                    padding: 7
                    background: Rectangle { radius: 15; color: parent.down ? "#252525" : "#111111" }
                    contentItem: Text { text: parent.text; color: "#a8a8a8"; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    enabled: false
                }
            }
        }
        Item { Layout.fillHeight: true }
        Label {
            Layout.fillWidth: true
            text: "Call history will appear when the Rust backend is connected."
            color: "#777777"
            font.pixelSize: 12
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
        }
        Item { Layout.fillHeight: true }
    }
}
