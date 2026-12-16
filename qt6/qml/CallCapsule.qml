import QtQuick
import QtQuick.Controls
import QtQuick.Window

Window {
    id: capsule
    required property var controller
    property bool expanded: false
    signal settingsRequested()
    width: 312
    height: 72
    visible: controller.backendReady && controller.floatingSupported && controller.callActive && !expanded
    color: "transparent"
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
    x: Screen.width - width - 22
    y: Screen.height - height - 24
    title: "BlueCall call controller"

    function showIfNeeded() {
        // No visibility/input surface exists until the backend reports a real call.
    }

    Connections {
        target: capsule.controller
        function onCallChanged() {
            if (!capsule.controller.callActive) {
                capsule.expanded = false
                card.visible = false
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: 24
        color: "#111111"
        border.color: "#303030"
        border.width: 1
        Row {
            anchors.fill: parent
            anchors.leftMargin: 12
            anchors.rightMargin: 10
            spacing: 9
            Rectangle {
                anchors.verticalCenter: parent.verticalCenter
                width: 38; height: 38; radius: 19; color: "#263141"
                Text { anchors.centerIn: parent; text: capsule.controller.callerName.length ? capsule.controller.callerName.slice(0, 1).toUpperCase() : "•"; color: "#e9edf4"; font.pixelSize: 15 }
            }
            Column {
                anchors.verticalCenter: parent.verticalCenter
                width: 126
                spacing: 4
                Text { width: parent.width; text: capsule.controller.callerName || capsule.controller.callerNumber; color: "#f1f1f1"; font.pixelSize: 13; elide: Text.ElideRight }
                Text { text: capsule.controller.incomingCall ? "Incoming call" : (capsule.controller.callPhase === "dialing" ? "Calling…" : "Connected · " + capsule.controller.callDuration); color: "#929292"; font.pixelSize: 10 }
            }
            ToolButton {
                anchors.verticalCenter: parent.verticalCenter
                text: capsule.controller.incomingCall ? "✓" : "⌃"
                implicitWidth: 34; implicitHeight: 38
                Accessible.name: capsule.controller.incomingCall ? "Answer" : "Expand call"
                enabled: capsule.controller.backendReady
                onClicked: {
                    if (capsule.controller.incomingCall) capsule.controller.answer()
                    else { capsule.expanded = true; card.visible = true; capsule.controller.setCallExpanded(true) }
                }
                contentItem: Text { text: parent.text; color: "#ffffff"; font.pixelSize: 18; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                background: Rectangle { color: capsule.controller.incomingCall ? (parent.down ? "#07966d" : "#08bd85") : (parent.down ? "#222222" : "transparent"); radius: 18 }
            }
            ToolButton {
                anchors.verticalCenter: parent.verticalCenter
                text: "×"
                implicitWidth: 34; implicitHeight: 38
                Accessible.name: capsule.controller.incomingCall ? "Decline" : "Hang up"
                enabled: capsule.controller.backendReady
                onClicked: capsule.controller.incomingCall ? capsule.controller.decline() : capsule.controller.hangUp()
                contentItem: Text { text: parent.text; color: "#ffffff"; font.pixelSize: 22; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                background: Rectangle { color: parent.down ? "#b73748" : "#e8485d"; radius: 18 }
            }
        }
    }

    CallCard {
        id: card
        controller: capsule.controller
        visible: false
        onClosed: { capsule.expanded = false; card.visible = false; capsule.controller.setCallExpanded(false) }
        onSettingsRequested: capsule.settingsRequested()
    }
}
