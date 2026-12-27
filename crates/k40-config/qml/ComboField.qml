import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

// A key combination such as "ctrl+shift+z": typed, recorded, or put together.
ColumnLayout {
    id: field

    property string combo
    // Only the text and the recorder.
    property bool compact: false
    signal edited(string combo)

    readonly property var parts: combo.split("+").map(p => p.trim()).filter(p => p !== "")

    function toggle(modifier, on) {
        const rest = parts.filter(p => p.toLowerCase() !== modifier)
        const order = ["ctrl", "shift", "alt", "super"]
        const mods = order.filter(m => m === modifier ? on : rest.some(p => p.toLowerCase() === m))
        edited(mods.concat(rest.filter(p => !order.includes(p.toLowerCase()))).join("+"))
    }

    spacing: 6

    RowLayout {
        Layout.fillWidth: true
        TextField {
            Layout.fillWidth: true
            text: field.combo
            placeholderText: "ctrl+shift+z"
            Accessible.name: "Key combination"
            onTextEdited: field.edited(text)
        }
        RecordButton { onRecorded: combo => field.edited(combo) }
    }
    Flow {
        Layout.fillWidth: true
        visible: !field.compact
        spacing: 6
        Repeater {
            model: [["ctrl", "Ctrl"], ["shift", "Shift"], ["alt", "Alt"], ["super", "Meta"]]
            CheckBox {
                required property var modelData
                text: modelData[1]
                checked: field.parts.some(p => p.toLowerCase() === modelData[0])
                onToggled: field.toggle(modelData[0], checked)
            }
        }
    }
    ComboBox {
        Layout.fillWidth: true
        visible: !field.compact
        model: ["Add a key by name…"].concat(Store.choices.keys)
        Accessible.name: "Add a key by name"
        onActivated: index => {
            if (index > 0 && !field.parts.includes(Store.choices.keys[index - 1]))
                field.edited(field.parts.concat(Store.choices.keys[index - 1]).join("+"))
            currentIndex = 0
        }
    }
}
