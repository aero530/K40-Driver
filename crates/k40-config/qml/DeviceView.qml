import QtQuick
import QtQuick.Controls
import org.k40.config

// Schematic drawing of the K40, scaled to fit. Lights up what is pressed on the real one.
Item {
    id: view

    readonly property var v: Store.v
    property var pressed: ({})

    function slot(id) {
        return v.slots[id] ?? { "summary": "", "label": "", "problem": "", "labelProblem": "" }
    }
    function dialTip(dial) {
        return "clockwise: " + slot(dial + "_cw").summary + "\ncounter-clockwise: " + slot(dial + "_ccw").summary
    }

    Connections {
        target: Backend
        function onButton(control, pressed) {
            view.pressed = Object.assign({}, view.pressed, { [control]: pressed })
        }
        function onDial(dial, direction) {
            (dial === "outer" ? outer : inner).turn(direction === "cw" ? 1 : -1)
        }
    }
    // A release cannot arrive without the daemon.
    readonly property bool connected: v.connected
    onConnectedChanged: if (!connected) pressed = {}

    component Dial: DeviceControl {
        id: dial
        property real angle: 0
        property int direction: 0

        function turn(step) {
            angle += step * 15
            direction = step
            fade.restart()
        }

        round: true
        active: direction !== 0
        tip: view.dialTip(name)
        problem: view.slot(name + "_cw").problem !== "" || view.slot(name + "_ccw").problem !== ""

        Timer { id: fade; interval: 350; onTriggered: dial.direction = 0 }
    }

    // Native rendering looks ragged when scaled.
    component ScaledLabel: Label { renderType: Text.QtRendering }

    SystemPalette { id: pal }

    Item {
        id: body
        width: 460
        height: 610
        anchors.centerIn: parent
        scale: Math.min(1.25, view.width / width, view.height / height)

        Rectangle {
            anchors.fill: parent
            radius: 36
            color: Qt.tint(pal.window, Qt.alpha(pal.windowText, 0.08))
            border.color: Qt.alpha(pal.windowText, 0.35)
        }

        Dial {
            id: outer
            name: "outer"
            width: 220; height: 220
            x: (body.width - width) / 2
            y: 22

            // Notches, so that turning is visible.
            Item {
                anchors.fill: parent
                rotation: outer.angle
                Behavior on rotation { NumberAnimation { duration: 100 } }
                Repeater {
                    model: 24
                    Item {
                        required property int index
                        anchors.fill: parent
                        rotation: index * 15
                        Rectangle {
                            x: parent.width / 2 - 1; y: 6
                            width: 2; height: 10
                            color: Qt.alpha(pal.windowText, 0.3)
                        }
                    }
                }
            }
        }
        Dial {
            id: inner
            name: "inner"
            width: 130; height: 130
            anchors.centerIn: outer

            Item {
                anchors.fill: parent
                rotation: inner.angle
                Behavior on rotation { NumberAnimation { duration: 100 } }
                Rectangle {
                    x: parent.width / 2 - 3; y: 12
                    width: 6; height: 18; radius: 3
                    color: Qt.alpha(pal.windowText, 0.45)
                }
            }
        }
        ScaledLabel {
            anchors.centerIn: inner
            visible: outer.direction !== 0 || inner.direction !== 0
            text: (outer.direction || inner.direction) > 0 ? "↻" : "↺"
            font.pixelSize: 32
        }

        Rectangle {
            id: screen
            x: 98; y: 262
            width: 264; height: 274
            radius: 6
            color: "#15181c"

            ScaledLabel {
                id: groupName
                anchors { top: parent.top; left: parent.left; right: parent.right; margins: 8 }
                height: 20
                horizontalAlignment: Text.AlignHCenter
                elide: Text.ElideRight
                textFormat: Text.PlainText
                color: "#7fc8f0"
                font { pixelSize: 14; bold: true }
                text: view.v.groups[view.v.group]?.name ?? ""
            }
        }

        Repeater {
            model: 8
            Item {
                id: cell
                required property int index
                readonly property bool onLeft: index % 2 === 0
                readonly property string name: "key" + (index + 1)
                readonly property var info: view.slot(name)

                x: 0
                y: screen.y + 38 + Math.floor(index / 2) * 59
                width: body.width
                height: 50

                DeviceControl {
                    id: key
                    name: cell.name
                    x: cell.onLeft ? 22 : cell.width - width - 22
                    width: 66
                    height: parent.height
                    active: view.pressed[cell.name] === true
                    problem: cell.info.problem !== "" || cell.info.labelProblem !== ""
                    tip: cell.info.summary
                    contentItem: ScaledLabel {
                        text: cell.index + 1
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                        color: key.active ? pal.highlightedText : pal.buttonText
                    }
                }
                ScaledLabel {
                    x: cell.onLeft ? screen.x + 8 : screen.x + screen.width / 2 + 4
                    width: screen.width / 2 - 12
                    height: parent.height
                    horizontalAlignment: cell.onLeft ? Text.AlignLeft : Text.AlignRight
                    verticalAlignment: Text.AlignVCenter
                    wrapMode: Text.Wrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                    textFormat: Text.PlainText
                    color: "#e8ecef"
                    font.pixelSize: 14
                    text: cell.info.label
                }
            }
        }

        Repeater {
            model: ["previous", "next"]
            DeviceControl {
                id: preset
                required property string modelData
                name: modelData
                x: name === "previous" ? screen.x : screen.x + screen.width - width
                y: 552
                width: 126; height: 38
                active: view.pressed[name] === true
                problem: view.slot(name).problem !== ""
                tip: view.slot(name).summary
                contentItem: ScaledLabel {
                    text: preset.name === "previous" ? "<" : ">"
                    font.bold: true
                    color: preset.active ? pal.highlightedText : pal.buttonText
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
            }
        }
    }
}
