import QtQuick
import QtQuick.Controls
import QtQuick.Window
import BlueCall

Window {
    id: callWindow
    required property var controller
    signal closed()
    signal settingsRequested()
    width: 310
    height: 326
    color: "transparent"
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint
    x: Screen.width - width - 22
    y: Screen.height - height - 108
    title: "BlueCall active call"

    Connections {
        target: callWindow.controller
        function onCallChanged() {
            if (!callWindow.controller.callActive) {
                callWindow.visible = false
                callWindow.closed()
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: 23
        color: "#080808"
        border.color: "#292929"
        border.width: 1

        Column {
            anchors.fill: parent
            anchors.margins: 15
            spacing: 9
            Row {
                width: parent.width
                height: 42
                spacing: 2
                // Dedicated drag-only area. No button overlays this hit region.
                Item {
                    id: dragRegion
                    width: parent.width - settingsButton.width - closeButton.width - 4
                    height: parent.height
                    DragHandler {
                        target: null
                        onActiveChanged: if (active) callWindow.startSystemMove()
                    }
                    Accessible.name: "Drag call window"
                }
                ToolButton {
                    id: settingsButton
                    width: 34; height: 38
                    text: "☷"
                    Accessible.name: "Settings"
                    enabled: true
                    onClicked: callWindow.settingsRequested()
                    contentItem: Text { text: parent.text; color: "#969696"; font.pixelSize: 19; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    background: Rectangle { color: parent.down ? "#202020" : "transparent"; radius: 18 }
                }
                ToolButton {
                    id: closeButton
                    width: 34; height: 38
                    text: "×"
                    Accessible.name: "Collapse call window"
                    onClicked: { callWindow.visible = false; callWindow.closed() }
                    contentItem: Text { text: parent.text; color: "#aaaaaa"; font.pixelSize: 22; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    background: Rectangle { color: parent.down ? "#202020" : "transparent"; radius: 18 }
                }
            }

            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                width: 66; height: 66; radius: 33; color: "#273243"
                Text { anchors.centerIn: parent; text: callWindow.controller.callerName.length ? callWindow.controller.callerName.slice(0, 1).toUpperCase() : "•"; color: "#f2f2f2"; font.pixelSize: 23 }
            }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: callWindow.controller.callerName || callWindow.controller.callerNumber || "Unknown caller"
                color: "#f0f0f0"; font.pixelSize: 19; font.weight: Font.Medium; elide: Text.ElideRight
            }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: callWindow.controller.incomingCall ? "Incoming call" : (callWindow.controller.callerNumber || "Connected · " + callWindow.controller.callDuration)
                color: "#929292"; font.pixelSize: 12
            }
            Item { width: 1; height: 3 }
            Row {
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 20
                RoundAction {
                    text: callWindow.controller.muted ? "⊘" : "◖"
                    enabled: callWindow.controller.backendReady && callWindow.controller.muteAvailable
                    onClicked: callWindow.controller.setMuted(!callWindow.controller.muted)
                    Accessible.name: "Mute microphone"
                }
                RoundAction {
                    text: callWindow.controller.audioOnPhone ? "▣" : "⌁"
                    enabled: callWindow.controller.backendReady && callWindow.controller.transferAvailable
                    onClicked: callWindow.controller.transferAudio()
                    Accessible.name: "Transfer audio"
                }
                RoundAction {
                    text: "×"
                    surface: "#d84c4c"
                    pressedSurface: "#ba3c3c"
                    enabled: callWindow.controller.backendReady
                    onClicked: callWindow.controller.hangUp()
                    Accessible.name: "End call"
                }
            }
            Text {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                text: callWindow.controller.audioOnPhone ? "Audio on phone" : "Bluetooth call"
                color: "#7f7f7f"; font.pixelSize: 10
            }
        }
    }
}
