import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

// Edits the action of one slot: a key, a preset button, or one direction of a dial.
ColumnLayout {
    id: editor

    required property string slot
    readonly property var info: Store.v.slots[slot] ?? { "action": { "kind": "none" }, "problem": "" }
    readonly property var action: info.action
    readonly property string kind: action.kind

    // The kinds of action, with what each starts out as.
    readonly property var kinds: [
        { "text": "Nothing", "action": { "kind": "none" } },
        { "text": "Key combination", "action": { "kind": "key", "combo": "" } },
        { "text": "Macro", "action": { "kind": "macro", "steps": [""] } },
        { "text": "Mouse button", "action": { "kind": "mouse", "button": "left" } },
        { "text": "Scroll", "action": { "kind": "scroll", "direction": "down", "amount": 1, "with": "" } },
        { "text": "Media key", "action": { "kind": "media", "name": "play-pause" } },
        { "text": "Switch group", "action": { "kind": "group", "target": "next" } }
    ]

    function set(action) {
        Store.send("set_action", { "slot": slot, "action": action })
    }
    function change(field, value) {
        set(Object.assign({}, action, { [field]: value }))
    }

    spacing: 6

    component Choice: ComboBox {
        required property var values
        required property var value
        signal chosen(var value)
        Layout.fillWidth: true
        currentIndex: values.indexOf(value)
        onActivated: index => chosen(values[index])
    }

    ComboBox {
        Layout.fillWidth: true
        model: editor.kinds
        textRole: "text"
        displayText: currentIndex < 0 ? "Not editable here" : currentText
        currentIndex: editor.kinds.findIndex(k => k.action.kind === editor.kind)
        Accessible.name: "Action"
        onActivated: index => {
            if (editor.kinds[index].action.kind !== editor.kind)
                editor.set(editor.kinds[index].action)
        }
    }

    ComboField {
        Layout.fillWidth: true
        visible: editor.kind === "key"
        combo: editor.action.combo ?? ""
        onEdited: combo => editor.change("combo", combo)
    }
    MacroEditor {
        Layout.fillWidth: true
        visible: editor.kind === "macro"
        steps: editor.action.steps ?? []
        onEdited: steps => editor.change("steps", steps)
    }
    Choice {
        visible: editor.kind === "mouse"
        values: Store.choices.mouse
        model: values.map(Store.title)
        value: editor.action.button ?? null
        Accessible.name: "Mouse button"
        onChosen: value => editor.change("button", value)
    }
    RowLayout {
        visible: editor.kind === "scroll"
        Choice {
            values: ["up", "down", "left", "right"]
            model: values.map(Store.title)
            value: editor.action.direction ?? null
            Accessible.name: "Scroll direction"
            onChosen: value => editor.change("direction", value)
        }
        Label { text: "Amount" }
        SpinBox {
            from: 1
            to: 100
            editable: true
            value: editor.action.amount ?? 1
            Accessible.name: "Scroll amount"
            onValueModified: editor.change("amount", value)
        }
    }
    RowLayout {
        id: holding
        // Keys held while the wheel turns, as in Ctrl+scroll.
        readonly property var names: ["ctrl", "shift", "alt", "super"]
        readonly property var titles: ["Ctrl", "Shift", "Alt", "Meta"]
        readonly property var held: (editor.action.with ?? "").split("+").map(k => k.trim()).filter(k => k)

        visible: editor.kind === "scroll"
        Label { text: "Holding" }
        Repeater {
            model: holding.names
            delegate: CheckBox {
                required property int index
                required property string modelData
                text: holding.titles[index]
                checked: holding.held.includes(modelData)
                onToggled: {
                    const others = holding.held.filter(k => k !== modelData)
                    const wanted = checked ? others.concat(modelData) : others
                    // These four in a fixed order, then whatever else the file had.
                    const sorted = holding.names.filter(k => wanted.includes(k))
                        .concat(wanted.filter(k => !holding.names.includes(k)))
                    editor.change("with", sorted.join("+"))
                }
            }
        }
    }
    Choice {
        visible: editor.kind === "media"
        values: Store.choices.media
        model: values.map(Store.title)
        value: editor.action.name ?? null
        Accessible.name: "Media key"
        onChosen: value => editor.change("name", value)
    }
    Choice {
        visible: editor.kind === "group"
        values: ["next", "previous"].concat(Store.v.groups.map((g, i) => i + 1))
        model: ["Next group", "Previous group"].concat(Store.v.groups.map((g, i) => "Group " + (i + 1) + ": " + g.name))
        value: editor.action.target ?? null
        Accessible.name: "Group"
        onChosen: value => editor.change("target", value)
    }
    Label {
        Layout.fillWidth: true
        visible: editor.kind === "other"
        text: editor.info.summary ?? ""
        textFormat: Text.PlainText
        wrapMode: Text.Wrap
    }
    ProblemText { text: editor.info.problem }
}
