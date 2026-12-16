import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 18
        anchors.rightMargin: 18
        anchors.topMargin: 12
        spacing: 15
        Label { text: "Contacts"; color: "#d9d9d9"; font.pixelSize: 13 }
        TextField {
            Layout.fillWidth: true
            placeholderText: "⌕  Search name or number"
            color: "#ededed"
            placeholderTextColor: "#858585"
            leftPadding: 14
            background: Rectangle { radius: 15; color: "#111111"; border.color: "#1b1b1b" }
        }
        Item { Layout.fillHeight: true }
        Label {
            Layout.fillWidth: true
            text: "Contacts are not loaded until a phonebook service is available."
            color: "#777777"
            font.pixelSize: 12
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
        }
        Button {
            Layout.alignment: Qt.AlignHCenter
            text: "Refresh contacts"
            enabled: false
            onClicked: bluecall.refreshContacts()
        }
        Item { Layout.fillHeight: true }
    }
}
