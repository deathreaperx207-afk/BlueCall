import QtQuick
import QtQuick.Controls

Rectangle {
    id: card
    width: 348; height: 432; radius: 28
    color: "#080808"; border.color: "#292929"; border.width: 1
    property string caller: "Unknown caller"
    property string number: ""
    property string duration: "00:00"
    property bool incoming: false
    signal closeRequested()
    signal settingsRequested()
    signal answerRequested()
    signal declineRequested()
    signal hangupRequested()
    signal muteRequested()
    signal routeRequested()
    Column {
        anchors.fill: parent; anchors.margins: 20; spacing: 14
        Row {
            width: parent.width; height: 34
            Item { id: dragArea; width: parent.width - 76; height: 34
                Text { anchors.verticalCenter: parent.verticalCenter; text: "BlueCall"; color: "#777"; font.pixelSize: 12; font.letterSpacing: 1 }
                MouseArea {
                    anchors.fill: parent; property point start
                    onPressed: start = Qt.point(mouse.x, mouse.y)
                    onPositionChanged: if (pressed) { card.x += mouse.x - start.x; card.y += mouse.y - start.y }
                }
            }
            ToolButton { width: 38; height: 34; text: "⚙"; onClicked: card.settingsRequested(); contentItem: Text { text: parent.text; color: "#aaa"; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; font.pixelSize: 16 } }
            ToolButton { width: 38; height: 34; text: "×"; onClicked: card.closeRequested(); contentItem: Text { text: parent.text; color: "#aaa"; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter; font.pixelSize: 22 } }
        }
        Item { width: 1; height: 8 }
        Rectangle { width: 76; height: 76; radius: 38; anchors.horizontalCenter: parent.horizontalCenter; color: "#1b1b1b"
            Text { anchors.centerIn: parent; text: "●"; color: "#888"; font.pixelSize: 28 }
        }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: card.caller; color: "#f5f5f5"; font.pixelSize: 23; font.weight: Font.Medium; elide: Text.ElideRight }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: card.number; color: "#888"; font.pixelSize: 13 }
        Text { width: parent.width; horizontalAlignment: Text.AlignHCenter; text: card.incoming ? "Incoming call" : card.duration; color: "#b3b3b3"; font.pixelSize: 13 }
        Item { width: 1; height: 5 }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter; spacing: 26
            Repeater {
                model: [{label:"Mute", icon:"◖"}, {label:"Audio", icon:"⌁"}]
                delegate: Column {
                    spacing: 6
                    Rectangle { width: 54; height: 54; radius: 27; color: "#1b1b1b"; border.color: "#303030"
                        Text { anchors.centerIn: parent; text: modelData.icon; color: "#eee"; font.pixelSize: 21 }
                        MouseArea { anchors.fill: parent; onClicked: index === 0 ? card.muteRequested() : card.routeRequested() }
                    }
                    Text { anchors.horizontalCenter: parent.horizontalCenter; text: modelData.label; color: "#888"; font.pixelSize: 11 }
                }
            }
        }
        Row {
            anchors.horizontalCenter: parent.horizontalCenter; spacing: 18
            Rectangle { width: 130; height: 52; radius: 26; color: "#b52f38"
                Text { anchors.centerIn: parent; text: card.incoming ? "Decline" : "End call"; color: "white"; font.pixelSize: 14 }
                MouseArea { anchors.fill: parent; onClicked: card.incoming ? card.declineRequested() : card.hangupRequested() }
            }
            Rectangle { visible: card.incoming; width: 130; height: 52; radius: 26; color: "#25874a"
                Text { anchors.centerIn: parent; text: "Answer"; color: "white"; font.pixelSize: 14 }
                MouseArea { anchors.fill: parent; onClicked: card.answerRequested() }
            }
        }
    }
}
