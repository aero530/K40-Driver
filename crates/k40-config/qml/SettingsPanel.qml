import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

// Settings stored on the device itself.
ColumnLayout {
    id: panel

    readonly property var v: Store.v

    spacing: 6

    component Choice: ComboBox {
        required property var values
        required property var value
        // The device's own value, shown while the configuration leaves it alone.
        required property var current
        signal chosen(var value)
        Layout.fillWidth: true
        // -1 for a value that is not on offer.
        currentIndex: values.indexOf(value)
        displayText: value === null && values.indexOf(current) > 0
            ? model[values.indexOf(current)] + " (current)" : currentText
        onActivated: index => chosen(values[index])
    }

    Label { text: "Device"; font.bold: true }
    Label { text: "Sleep after" }
    Choice {
        model: ["Leave unchanged", "15 minutes", "30 minutes", "60 minutes"]
        values: [null, 15, 30, 60]
        value: panel.v.sleep
        current: panel.v.deviceSleep
        Accessible.name: "Sleep after"
        onChosen: value => Store.send("set_sleep", { "minutes": value })
    }
    ProblemText { text: panel.v.sleepProblem }
    Label { text: "Screen rotation" }
    Choice {
        model: ["Leave unchanged", "Position 1", "Position 2", "Position 3", "Position 4"]
        values: [null, 1, 2, 3, 4]
        value: panel.v.rotation
        current: panel.v.deviceRotation
        Accessible.name: "Screen rotation"
        onChosen: value => Store.send("set_rotation", { "rotation": value })
    }
    ProblemText { text: panel.v.rotationProblem }
}
