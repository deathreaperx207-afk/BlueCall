import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import BlueCall

Item {
    id: page
    property string selectedFilter: "All"
    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 14
        anchors.rightMargin: 14
        anchors.topMargin: 10
        spacing: 10
        Label { text: "Recents"; color: "#d9d9d9"; font.pixelSize: 13 }
        TextField {
            Layout.fillWidth: true
            placeholderText: "⌕  Search calls"
            color: "#ededed"
            placeholderTextColor: "#858585"
            leftPadding: 14
            onTextChanged: bluecall.setRecentsQuery(text)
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
                    onClicked: { page.selectedFilter = modelData; bluecall.setRecentsFilter(modelData.toLowerCase()) }
                    background: Rectangle { radius: 15; color: page.selectedFilter === modelData ? "#252525" : "#111111" }
                    contentItem: Text { text: parent.text; color: "#cfcfcf"; font.pixelSize: 10; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                }
            }
        }
        ListView {
            id: recentRows
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 5
            model: bluecall.recents
            delegate: Item {
                required property var modelData
                width: recentRows.width
                height: 48
                RowLayout {
                    anchors.fill: parent
                    spacing: 9
                    Rectangle {
                        width: 36; height: 36; radius: 18; color: modelData.kind === "Missed" ? "#28382f" : "#273243"
                        Label { anchors.centerIn: parent; text: modelData.initials || "•"; color: "#eeeeee"; font.pixelSize: 11 }
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2
                        Label { Layout.fillWidth: true; text: modelData.name; color: "#ededed"; font.pixelSize: 12; elide: Text.ElideRight }
                        Label { Layout.fillWidth: true; text: modelData.kind + " · " + modelData.timestamp; color: modelData.kind === "Missed" ? "#bd6c6c" : "#888888"; font.pixelSize: 10; elide: Text.ElideRight }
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
                visible: recentRows.count === 0
                text: bluecall.recentsLoading ? "Loading call history…" : "Call history will appear after it is read from your phone."
                color: "#777777"; font.pixelSize: 12; wrapMode: Text.Wrap
                width: parent.width - 32; horizontalAlignment: Text.AlignHCenter
            }
        }
    }
}
