import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import BlueCall

ApplicationWindow {
    id: root
    width: 372
    height: 650
    minimumWidth: 348
    minimumHeight: 600
    visible: bluecall.dialerVisible
    title: "BlueCall"
    color: "#000000"

    property string currentPage: bluecall.currentTab
    property string query: ""
    property string toastText: ""

    Component.onCompleted: if (!bluecallBackground) bluecall.setTab(root.currentPage)
    onCurrentPageChanged: { root.show(); root.raise() }
    Connections {
        target: bluecall
        function onActionRejected(reason) {
            root.toastText = reason
            toastTimer.restart()
        }
    }
    Timer { id: toastTimer; interval: 2600; onTriggered: root.toastText = "" }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 63
            color: "#000000"
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 16
                anchors.rightMargin: 14
                spacing: 8
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 1
                    Label { text: "BlueCall"; color: "#f4f4f4"; font.pixelSize: 16; font.weight: Font.DemiBold }
                    Label { text: "· " + bluecall.connectionStatus; color: "#8a8a8a"; font.pixelSize: 11; elide: Text.ElideRight }
                }
                ToolButton {
                    text: "☷"; font.pixelSize: 20; implicitWidth: 40; implicitHeight: 40
                    onClicked: bluecall.setTab("settings")
                    Accessible.name: "Settings"
                    background: Rectangle { color: parent.down ? "#202020" : "transparent"; radius: 20 }
                    contentItem: Text { text: parent.text; color: "#aaaaaa"; font: parent.font; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                }
                ToolButton {
                    text: "×"; font.pixelSize: 24; implicitWidth: 36; implicitHeight: 40
                    onClicked: bluecall.hideDialer()
                    Accessible.name: "Close"
                    background: Rectangle { color: parent.down ? "#202020" : "transparent"; radius: 20 }
                    contentItem: Text { text: parent.text; color: "#aaaaaa"; font: parent.font; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 32
            visible: !bluecall.backendReady
            color: "#101010"
            Label {
                anchors.centerIn: parent
                text: "Backend integration pending — call controls are unavailable"
                color: "#898989"
                font.pixelSize: 10
                elide: Text.ElideRight
                width: parent.width - 20
                horizontalAlignment: Text.AlignHCenter
            }
        }

        Loader {
            id: pageLoader
            Layout.fillWidth: true
            Layout.fillHeight: true
            sourceComponent: root.currentPage === "keypad" ? keypadPage :
                             root.currentPage === "recents" ? recentsPage :
                             root.currentPage === "contacts" ? contactsPage : settingsPage
        }

        BottomNav {
            Layout.fillWidth: true
            Layout.preferredHeight: 66
            activePage: root.currentPage === "settings" ? "keypad" : root.currentPage
            onSelected: function(page) { bluecall.setTab(page) }
        }
    }

    Component { id: keypadPage; KeypadPage { } }
    Component { id: recentsPage; RecentsPage { } }
    Component { id: contactsPage; ContactsPage { } }
    Component { id: settingsPage; SettingsPage { } }

    Rectangle {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 76
        visible: root.toastText.length > 0
        z: 5
        width: Math.min(parent.width - 36, 320)
        height: 38
        radius: 18
        color: "#292929"
        Label { anchors.centerIn: parent; width: parent.width - 24; text: root.toastText; color: "#eeeeee"; font.pixelSize: 11; horizontalAlignment: Text.AlignHCenter; elide: Text.ElideRight }
    }

    CallCapsule {
        id: capsule
        controller: bluecall
        onSettingsRequested: { root.currentPage = "settings"; root.show(); root.raise() }
    }
}
