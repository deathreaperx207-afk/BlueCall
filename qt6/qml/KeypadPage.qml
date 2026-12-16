import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import BlueCall

Item {
    id: page
    property string number: ""
    property var suggestionRows: bluecall.suggestions
    onNumberChanged: bluecall.setDialerInput(number)

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 18
        anchors.rightMargin: 18
        anchors.topMargin: 2
        anchors.bottomMargin: 5
        spacing: 0

        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: 81
            RowLayout {
                anchors.fill: parent
                spacing: 4
                Label {
                    Layout.fillWidth: true
                    text: page.number.length ? page.number : ""
                    color: "#f4f4f4"
                    font.pixelSize: 30
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideLeft
                }
                ToolButton {
                    text: "⌫"
                    enabled: page.number.length > 0
                    implicitWidth: 40
                    onClicked: page.number = page.number.slice(0, -1)
                    onPressAndHold: page.number = ""
                    Accessible.name: "Delete number"
                    contentItem: Text { text: parent.text; color: parent.enabled ? "#a0a0a0" : "#343434"; font.pixelSize: 19; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
                    background: Rectangle { color: parent.down ? "#202020" : "transparent"; radius: 20 }
                }
            }
        }

        // Fixed reservation: suggestions are independent of keypad geometry.
        Item {
            id: suggestionViewport
            Layout.fillWidth: true
            Layout.preferredHeight: 76
            clip: true
            ListView {
                anchors.fill: parent
                model: page.suggestionRows
                spacing: 2
                boundsBehavior: Flickable.StopAtBounds
                delegate: Item {
                    required property var modelData
                    width: ListView.view.width
                    height: 34
                    RowLayout {
                        anchors.fill: parent
                        spacing: 10
                        Rectangle {
                            width: 28; height: 28; radius: 14; color: "#222c3b"
                            Label { anchors.centerIn: parent; text: modelData.initials || "·"; color: "#d7dce4"; font.pixelSize: 10 }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Label { text: modelData.name || ""; color: "#e3e3e3"; font.pixelSize: 12; elide: Text.ElideRight }
                            Label { text: modelData.number || ""; color: "#858585"; font.pixelSize: 10 }
                        }
                    }
                }
            }
        }

        Item { Layout.fillHeight: true; Layout.minimumHeight: 4 }

        GridLayout {
            id: keypadGrid
            Layout.alignment: Qt.AlignHCenter
            columns: 3
            rowSpacing: 7
            columnSpacing: 8
            Repeater {
                model: [
                    { number: "1", letters: "" }, { number: "2", letters: "ABC" }, { number: "3", letters: "DEF" },
                    { number: "4", letters: "GHI" }, { number: "5", letters: "JKL" }, { number: "6", letters: "MNO" },
                    { number: "7", letters: "PQRS" }, { number: "8", letters: "TUV" }, { number: "9", letters: "WXYZ" },
                    { number: "*", letters: "" }, { number: "0", letters: "+" }, { number: "#", letters: "" }
                ]
                delegate: Item {
                    required property var modelData
                    width: 94
                    height: 53
                    Rectangle {
                        anchors.fill: parent
                        radius: height / 2
                        color: digitArea.pressed ? "#262626" : "#151515"
                        border.width: 1
                        border.color: "#1c1c1c"
                        Column {
                            anchors.centerIn: parent
                            spacing: 0
                            Text { anchors.horizontalCenter: parent.horizontalCenter; text: modelData.number; color: "#f2f2f2"; font.pixelSize: 22 }
                            Text { anchors.horizontalCenter: parent.horizontalCenter; text: modelData.letters; color: "#777777"; font.pixelSize: 9; font.letterSpacing: 0.6 }
                        }
                    }
                    TapHandler {
                        id: digitArea
                        onTapped: {
                            if (bluecall.callActive) bluecall.sendDtmf(modelData.number)
                            else page.number += modelData.number
                        }
                        onLongPressed: if (modelData.number === "0") page.number += "+"
                    }
                }
            }
        }

        Item { Layout.fillHeight: true; Layout.minimumHeight: 8 }

        RoundAction {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 56
            Layout.preferredHeight: 56
            text: "☎"
            surface: "#08bd85"
            pressedSurface: "#069c70"
            foreground: "#ffffff"
            enabled: bluecall.callReady && page.number.length > 0
            Accessible.name: "Place call"
            onClicked: bluecall.dial(page.number)
        }
        Item { Layout.preferredHeight: 7 }
    }
}
