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
                Label { text: bluecall.selectedPhone; color: "#808080"; font.pixelSize: 11 }
            }
            Label { text: "Status"; color: "#858585"; font.pixelSize: 11 }
            Repeater {
                model: bluecall.statusRows
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    Label { Layout.fillWidth: true; text: modelData.name; color: "#dedede"; font.pixelSize: 12 }
                    Label { text: modelData.value; color: "#888888"; font.pixelSize: 11 }
                }
            }
            Label { text: "Floating call controller"; color: "#858585"; font.pixelSize: 11; Layout.topMargin: 4 }
            Repeater {
                model: [
                    { key: "floating_enabled", title: "Show for calls", detail: "The call pill appears for incoming and active calls" },
                    { key: "collapse_on_outside_click", title: "Collapse outside", detail: "Collapse the expanded card when another area is activated" },
                    { key: "persist_cache", title: "Keep phonebook cache", detail: "Store synchronized contacts and call history locally" },
                    { key: "match_callers_to_contacts", title: "Match callers", detail: "Resolve caller names from synchronized contacts" },
                    { key: "manage_audio_routing", title: "Manage call audio", detail: "Create missing PipeWire call-audio links" },
                    { key: "animations", title: "Animations", detail: "Use subtle interface transitions" },
                    { key: "start_on_login", title: "Start on login", detail: "Launch BlueCall when you sign in" }
                ]
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: 10
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 2
                        Label { text: modelData.title; color: "#e3e3e3"; font.pixelSize: 12 }
                        Label { Layout.fillWidth: true; text: modelData.detail; color: "#7d7d7d"; font.pixelSize: 10; wrapMode: Text.Wrap }
                    }
                    Switch {
                        checked: Boolean(bluecall.settings[modelData.key])
                        onToggled: bluecall.setBooleanSetting(modelData.key, checked)
                    }
                }
            }
        }
    }
}
