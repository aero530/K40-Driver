import QtQuick
import QtQuick.Templates as T
import QtQuick.Controls
import org.k40.config

// One clickable part of the device drawing.
T.AbstractButton {
    id: control

    required property string name
    property bool active: false
    property bool round: false
    property bool problem: false
    property string tip
    property real radius: round ? width / 2 : 8
    readonly property bool selected: Store.v.control === name

    text: ""
    Accessible.name: Store.controlName(name) + ", " + tip
    onClicked: Store.send("select", { "control": name })

    containmentMask: round ? circle : null
    QtObject {
        id: circle
        function contains(point: point): bool {
            const r = control.width / 2
            return Math.hypot(point.x - r, point.y - r) <= r
        }
    }

    SystemPalette { id: pal }

    background: Rectangle {
        radius: control.radius
        color: control.active ? pal.highlight
             : control.hovered ? Qt.tint(pal.button, Qt.alpha(pal.highlight, 0.2)) : pal.button
        border.width: control.selected || control.visualFocus ? 3 : 1
        border.color: control.selected || control.visualFocus ? pal.highlight : Qt.alpha(pal.windowText, 0.35)
        Behavior on color { ColorAnimation { duration: 80 } }
    }

    Rectangle {
        visible: control.problem
        width: 10; height: 10; radius: 5
        color: "#da4453"
        x: control.round ? control.width / 2 - 5 : control.width - 14
        y: control.round ? 8 : 4
    }

    ToolTip.visible: hovered && tip !== ""
    ToolTip.delay: 500
    ToolTip.text: tip
}
