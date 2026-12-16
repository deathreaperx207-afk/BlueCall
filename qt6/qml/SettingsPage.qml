import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    ScrollView {
        anchors.fill: parent
        clip: true
        ColumnLayout {
            width: parent.width
            spacing: 18
            anchors.leftMargin: 18
            anchors.rightMargin: 18
            anchors.topMargin: 12
            Label { text: "Settings"; color: "#dedede"; font.pixelSize: 13 }
            Label { text: "Phone"; color: "#858585"; font.pixelSize: 11 }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 3
                Label { text: "Selected phone"; color: "#eeeeee"; font.pixelSize: 13 }
                Label { text: "No Bluetooth service connected"; color: "#808080"; font.pixelSize: 11 }
            }
            Label { text: "Status"; color: "#858585"; font.pixelSize: 11 }
            Repeater {
                model: ["Bluetooth", "HFP", "PBAP", "Telephony", "Call audio"]
                delegate: RowLayout {
                    required property string modelData
                    Layout.fillWidth: true
                    Label { Layout.fillWidth: true; text: modelData; color: "#dedede"; font.pixelSize: 12 }
                    Label { text: "Unavailable"; color: "#777777"; font.pixelSize: 11 }
                }
            }
            Label { text: "Floating call controller"; color: "#858585"; font.pixelSize: 11; Layout.topMargin: 4 }
            Label {
                Layout.fillWidth: true
                text: "A non-blocking, call-scoped surface is planned. It is hidden unless a real backend call is active."
                color: "#b5b5b5"
                font.pixelSize: 11
                wrapMode: Text.Wrap
            }
            Label { text: "Backend"; color: "#858585"; font.pixelSize: 11; Layout.topMargin: 4 }
            Label {
                Layout.fillWidth: true
                text: "The imported Rust GTK project remains authoritative and unchanged. Qt currently presents the migrated screen structure only; no telephony actions are simulated."
                color: "#9c9c9c"
                font.pixelSize: 11
                wrapMode: Text.Wrap
            }
        }
    }
}
