import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import BlueCall

Item {
    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 14
        anchors.rightMargin: 14
        anchors.topMargin: 10
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            Label { Layout.fillWidth: true; text: "Contacts"; color: "#d9d9d9"; font.pixelSize: 13 }
            ToolButton {
                text: "↻"; implicitWidth: 32; implicitHeight: 32
                enabled: bluecall.backendReady
                Accessible.name: "Refresh contacts"
                onClicked: bluecall.refreshContacts()
                contentItem: Text { text: parent.text; color: "#aaaaaa"; font.pixelSize: 20; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                background: Rectangle { color: parent.down ? "#202020" : "transparent"; radius: 16 }
            }
        }
        TextField {
            Layout.fillWidth: true
            placeholderText: "⌕  Search name or number"
            color: "#ededed"
            placeholderTextColor: "#858585"
            leftPadding: 14
            onTextChanged: bluecall.setContactQuery(text)
            background: Rectangle { radius: 15; color: "#111111"; border.color: "#1b1b1b" }
        }
        ListView {
            id: contactRows
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 6
            model: bluecall.contacts
            delegate: Item {
                required property var modelData
                width: contactRows.width
                height: 50
                RowLayout {
                    anchors.fill: parent
                    spacing: 10
                    Rectangle {
                        width: 38; height: 38; radius: 19; color: "#273243"
                        Label { anchors.centerIn: parent; text: modelData.initials || "•"; color: "#eeeeee"; font.pixelSize: 11 }
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2
                        Label { Layout.fillWidth: true; text: modelData.name; color: "#ededed"; font.pixelSize: 12; elide: Text.ElideRight }
                        Label { Layout.fillWidth: true; text: modelData.number; color: "#888888"; font.pixelSize: 10; elide: Text.ElideRight }
                    }
                    RoundAction {
                        implicitWidth: 38; implicitHeight: 38
                        text: "☎"; surface: "#08bd85"; foreground: "#ffffff"
                        enabled: bluecall.callReady && modelData.number.length > 0
                        onClicked: bluecall.dial(modelData.number)
                        Accessible.name: "Call " + modelData.name
                    }
                }
            }
            Label {
                anchors.centerIn: parent
                visible: contactRows.count === 0
                text: bluecall.contactsLoading ? "Loading contacts…" : "Contacts will appear after they are synchronized from your phone."
                color: "#777777"; font.pixelSize: 12; wrapMode: Text.Wrap
                width: parent.width - 32; horizontalAlignment: Text.AlignHCenter
            }
        }
    }
}
