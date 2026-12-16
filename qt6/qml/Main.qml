import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
import BlueCall

ApplicationWindow {
    id: root
    width: 400; height: 660; visible: true
    title: "BlueCall"
    color: "#000000"
    property string digits: ""
    property string page: "Keypad"
    property bool cardOpen: false
    property bool incoming: false
    property string callerName: "Unknown caller"
    property string statusLine: "Bluetooth phone companion"

    header: ToolBar {
        background: Rectangle { color: "#000000" }
        RowLayout {
            anchors.fill: parent; anchors.leftMargin: 22; anchors.rightMargin: 14
            Text { text: "BlueCall"; color: "#f3f3f3"; font.pixelSize: 19; font.weight: Font.Medium; Layout.fillWidth: true }
            ToolButton { text: "⋮"; onClicked: menu.open(); contentItem: Text { text: parent.text; color: "#aaa"; font.pixelSize: 24; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter } }
        }
        Menu { id: menu; MenuItem { text: "Settings"; onTriggered: root.page = "Settings" } MenuItem { text: "Close"; onTriggered: root.close() } }
    }

    ColumnLayout {
        anchors.fill: parent; anchors.leftMargin: 24; anchors.rightMargin: 24; anchors.topMargin: 8; anchors.bottomMargin: 14; spacing: 0
        Text { text: root.statusLine; color: "#696969"; font.pixelSize: 12; Layout.fillWidth: true; horizontalAlignment: Text.AlignHCenter; Layout.bottomMargin: 6 }
        Item {
            id: entryArea; Layout.fillWidth: true; height: 54
            Text { anchors.centerIn: parent; text: root.digits || "Enter a number"; color: root.digits ? "#f4f4f4" : "#565656"; font.pixelSize: root.digits ? 29 : 17; font.weight: Font.Light; elide: Text.ElideRight; width: parent.width - 52; horizontalAlignment: Text.AlignHCenter }
            ToolButton { anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter; text: "⌫"; visible: root.digits.length > 0; onClicked: root.digits = root.digits.slice(0, -1); contentItem: Text { text: parent.text; color: "#999"; font.pixelSize: 22; horizontalAlignment: Text.AlignHCenter } }
        }
        // Fixed-height suggestions slot: suggestions can change without moving the keypad.
        Item {
            id: suggestionSlot; Layout.fillWidth: true; height: 72; clip: true
            ListView {
                anchors.fill: parent; model: root.digits.length > 2 ? [] : []
                boundsBehavior: Flickable.StopAtBounds; clip: true
                delegate: Item { width: suggestionSlot.width; height: 46 }
            }
        }
        Item { Layout.fillHeight: true; Layout.minimumHeight: 8 }
        Keypad {
            id: keypad; Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: 248; Layout.preferredHeight: 224
            onDigitPressed: value => root.digits += value
        }
        Item { height: 12 }
        Rectangle {
            Layout.alignment: Qt.AlignHCenter; width: 174; height: 52; radius: 26
            color: "#208448"
            Text { anchors.centerIn: parent; text: "Call"; color: "white"; font.pixelSize: 15; font.weight: Font.Medium }
            MouseArea { anchors.fill: parent; onClicked: { if (root.digits.length) root.statusLine = "Call request requires the Rust telephony bridge" } }
        }
        Item { height: 12 }
        Rectangle { Layout.fillWidth: true; height: 1; color: "#202020" }
        RowLayout {
            Layout.fillWidth: true; height: 52
            Repeater {
                model: ["Keypad", "Recents", "Contacts", "Settings"]
                delegate: Item {
                    Layout.fillWidth: true; height: 52
                    Column { anchors.centerIn: parent; spacing: 2
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: ["▦", "◷", "♙", "⚙"][index]; color: root.page === modelData ? "#eee" : "#707070"; font.pixelSize: 18 }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: modelData; color: root.page === modelData ? "#eee" : "#707070"; font.pixelSize: 10 }
                    }
                    MouseArea { anchors.fill: parent; onClicked: root.page = modelData }
                }
            }
        }
    }

    CallCapsule {
        id: capsule
        visible: false
        caller: root.callerName
        subtitle: root.incoming ? "Incoming call" : "Active call · 00:00"
        onExpandRequested: { root.cardOpen = true; callCard.visible = true }
        onHangupRequested: root.statusLine = "Hang-up requires the Rust telephony bridge"
    }
    CallCard {
        id: callCard; visible: false; x: 28; y: 80
        caller: root.callerName; number: root.digits; incoming: root.incoming
        onCloseRequested: { visible = false; root.cardOpen = false }
        onSettingsRequested: { root.page = "Settings"; visible = false }
        onHangupRequested: { root.statusLine = "Hang-up requires the Rust telephony bridge"; visible = false; root.cardOpen = false }
        onDeclineRequested: { root.statusLine = "Decline requires the Rust telephony bridge"; visible = false; root.cardOpen = false }
        onAnswerRequested: root.statusLine = "Answer requires the Rust telephony bridge"
    }
}
