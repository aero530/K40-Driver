import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

// Everything about the selected control.
ColumnLayout {
    id: editor

    readonly property string control: Store.v.control
    readonly property bool isKey: control.startsWith("key")
    readonly property bool isDial: control === "outer" || control === "inner"
    readonly property var info: Store.v.slots[control] ?? { "label": "", "labelProblem": "" }

    spacing: 6

    Label {
        text: Store.controlName(editor.control)
        font.bold: true
        font.pointSize: Application.font.pointSize * 1.3
    }
    Label {
        Layout.fillWidth: true
        Layout.bottomMargin: 6
        opacity: 0.7
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        text: editor.isKey || editor.isDial
            ? "In group “" + (Store.v.groups[Store.v.group]?.name ?? "") + "”"
            : "The preset buttons do the same in every group."
    }

    Label { visible: editor.isKey; text: "Label on the screen" }
    TextField {
        Layout.fillWidth: true
        visible: editor.isKey
        text: editor.info.label
        maximumLength: Store.choices.maxText
        Accessible.name: "Label"
        onTextEdited: Store.send("set_label", { "key": Number(editor.control.substring(3)), "label": text })
    }
    ProblemText { text: editor.isKey ? editor.info.labelProblem : "" }

    // Ready-made pairs of actions for a dial; picking one fills in both directions.
    Label { visible: editor.isDial; text: "Function" }
    ComboBox {
        id: dialFunction
        readonly property var functions: Store.choices.dialFunctions
        readonly property var current: editor.isDial ? Store.v.dialFunctions[editor.control] : null

        Layout.fillWidth: true
        Layout.bottomMargin: 6
        visible: editor.isDial
        model: functions.map(f => f.section + ": " + f.name)
        currentIndex: current ?? -1
        displayText: currentIndex < 0 ? "Custom" : currentText
        Accessible.name: "Dial function"
        onActivated: index => Store.send("set_dial_function", { "dial": editor.control, "function": index })
    }

    Label {
        Layout.topMargin: editor.isKey ? 6 : 0
        text: editor.isDial ? "Clockwise" : "Action"
    }
    ActionEditor {
        Layout.fillWidth: true
        slot: editor.isDial ? editor.control + "_cw" : editor.control
    }
    Label {
        Layout.topMargin: 12
        visible: editor.isDial
        text: "Counter-clockwise"
    }
    ActionEditor {
        Layout.fillWidth: true
        visible: editor.isDial
        slot: editor.isDial ? editor.control + "_ccw" : editor.control
    }
    Item { Layout.fillHeight: true }
}
