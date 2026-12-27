import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

// The list of groups with everything that can be done to them.
ColumnLayout {
    id: panel

    readonly property var v: Store.v
    readonly property int count: v.groups.length

    spacing: 6

    Label { text: "Groups"; font.bold: true }

    Repeater {
        // A plain number keeps the delegates, and with them the focus, while names change.
        model: panel.count
        delegate: RowLayout {
            id: entry
            required property int index
            readonly property var group: panel.v.groups[index] ?? { "name": "", "problem": false }

            Layout.fillWidth: true
            spacing: 4

            component Mark: Rectangle {
                implicitWidth: 8
                implicitHeight: 8
                radius: 4
            }

            ItemDelegate {
                Layout.fillWidth: true
                // An ampersand would mark a keyboard shortcut.
                text: (entry.index + 1) + "  " + (entry.group.name.replace(/&/g, "&&") || "(no name)")
                highlighted: panel.v.group === entry.index
                onClicked: Store.send("select_group", { "index": entry.index })
                ToolTip.visible: hovered && (active.visible || entry.group.problem)
                ToolTip.delay: 600
                ToolTip.text: entry.group.problem ? "Has settings that are not valid" : "Active on the device"
            }
            Mark { visible: entry.group.problem; color: "#da4453" }
            Mark {
                id: active
                visible: panel.v.connected && panel.v.activeGroup === entry.index
                color: "#27ae60"
            }
        }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 2

        component Tool: ToolButton {
            property string tip
            font.bold: true
            Accessible.name: tip
            ToolTip.visible: hovered
            ToolTip.delay: 600
            ToolTip.text: tip
        }

        Tool {
            id: addButton
            text: "+"
            tip: panel.count < Store.choices.maxGroups ? "Add a group" : "The K40 has room for " + Store.choices.maxGroups + " groups"
            enabled: panel.count < Store.choices.maxGroups
            onClicked: addMenu.popup(addButton, 0, addButton.height)

            Menu {
                id: addMenu
                MenuItem {
                    text: "Empty group"
                    onTriggered: Store.send("add_group")
                }
                MenuSeparator {}
                Repeater {
                    model: Store.choices.groupPresets
                    delegate: MenuItem {
                        required property int index
                        required property string modelData
                        text: modelData.replace(/&/g, "&&")
                        onTriggered: Store.send("add_group", { "preset": index })
                    }
                }
            }
        }
        Tool {
            text: "−"
            tip: "Remove this group"
            enabled: panel.count > 1
            onClicked: Store.send("remove_group", { "index": panel.v.group })
        }
        Item { Layout.fillWidth: true }
        Tool {
            text: "↑"
            tip: "Move up"
            enabled: panel.v.group > 0
            onClicked: Store.send("move_group", { "from": panel.v.group, "to": panel.v.group - 1 })
        }
        Tool {
            text: "↓"
            tip: "Move down"
            enabled: panel.v.group < panel.count - 1
            onClicked: Store.send("move_group", { "from": panel.v.group, "to": panel.v.group + 1 })
        }
    }

    Label { text: "Name"; Layout.topMargin: 6 }
    TextField {
        Layout.fillWidth: true
        text: panel.v.groups[panel.v.group]?.name ?? ""
        maximumLength: Store.choices.maxText
        Accessible.name: "Group name"
        onTextEdited: Store.send("rename_group", { "index": panel.v.group, "name": text })
    }
    ProblemText { text: panel.v.groupProblem }

    Button {
        Layout.fillWidth: true
        text: "Show on the device"
        enabled: panel.v.canActivate
        onClicked: Store.send("activate_group")
    }
}
