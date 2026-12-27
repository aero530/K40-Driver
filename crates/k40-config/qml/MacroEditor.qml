import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// Macro steps: strings are key combinations, numbers are delays in milliseconds.
ColumnLayout {
    id: editor

    property var steps: []
    signal edited(var steps)

    function change(edit) {
        const copy = steps.slice()
        edit(copy)
        edited(copy)
    }

    spacing: 6

    Repeater {
        model: editor.steps.length
        RowLayout {
            id: row
            required property int index
            readonly property var step: editor.steps[index] ?? ""
            readonly property bool delay: typeof step === "number"

            Layout.fillWidth: true
            spacing: 2

            Label { text: (row.index + 1) + "."; Layout.preferredWidth: 20 }
            ComboField {
                visible: !row.delay
                compact: true
                Layout.fillWidth: true
                combo: row.delay ? "" : row.step
                onEdited: combo => editor.change(s => s[row.index] = combo)
            }
            SpinBox {
                visible: row.delay
                Layout.fillWidth: true
                from: 0
                to: 10000
                stepSize: 10
                editable: true
                value: row.delay ? row.step : 0
                textFromValue: value => "Wait " + value + " ms"
                valueFromText: text => parseInt(text.replace(/\D/g, "")) || 0
                onValueModified: editor.change(s => s[row.index] = value)
            }
            ToolButton {
                text: "↑"
                Accessible.name: "Move step up"
                enabled: row.index > 0
                onClicked: editor.change(s => s.splice(row.index - 1, 0, s.splice(row.index, 1)[0]))
            }
            ToolButton {
                text: "×"
                Accessible.name: "Remove step"
                onClicked: editor.change(s => s.splice(row.index, 1))
            }
        }
    }
    RowLayout {
        Button {
            text: "Add shortcut"
            icon.name: "list-add"
            onClicked: editor.change(s => s.push(""))
        }
        Button {
            text: "Add delay"
            icon.name: "list-add"
            onClicked: editor.change(s => s.push(50))
        }
    }
}
