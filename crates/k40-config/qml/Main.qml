import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

ApplicationWindow {
    id: window

    readonly property var v: Store.v
    property bool closing: false

    width: 1120
    height: 760
    minimumWidth: 900
    minimumHeight: 560
    visible: true
    title: v.dirty ? "K40 Configuration *" : "K40 Configuration"

    Component.onCompleted: Backend.start()
    // The file may have been edited by hand in the meantime.
    onActiveChanged: if (active) Store.send("refresh")

    onClosing: close => {
        if (v.dirty && !closing) {
            close.accepted = false
            closeDialog.open()
        }
    }
    function quit() {
        closing = true
        close()
    }

    Connections {
        target: Backend
        function onApplied() {
            if (closeDialog.applying)
                window.quit()
        }
    }
    onVChanged: {
        // A failed apply: stay, so that the reason can be read.
        if (closeDialog.applying && !v.applying && v.dirty)
            closeDialog.applying = false
        if (v.conflict && !conflictDialog.visible)
            conflictDialog.open()
    }

    Shortcut { sequences: [StandardKey.Save]; onActivated: Store.send("apply") }

    header: Pane {
        padding: 12
        StatusHeader { anchors.fill: parent }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 12
        spacing: 12

        Banner {
            visible: window.v.daemon === "stopped" || window.v.daemon === "starting"
            text: "The driver (k40d) is not running, so the K40 does nothing and its configuration cannot be " + (window.v.loaded ? "saved." : "loaded.")
            Button {
                text: window.v.daemon === "starting" ? "Starting…" : "Start the driver"
                enabled: window.v.daemon === "stopped"
                onClicked: Store.send("start_daemon")
            }
        }
        Banner {
            visible: window.v.daemon === "no-bus"
            error: true
            text: "There is no D-Bus session to reach the driver through: " + window.v.error
        }
        Banner {
            visible: window.v.error !== "" && window.v.daemon !== "no-bus"
            error: true
            text: window.v.error
            Button { text: "Dismiss"; onClicked: Store.send("dismiss_error") }
        }
        Banner {
            visible: window.v.loadError !== ""
            error: true
            text: "The configuration file cannot be read:\n" + window.v.loadError
            Button { text: "Start over from the defaults"; onClicked: Store.send("use_defaults") }
        }
        Banner {
            visible: window.v.configError !== "" && window.v.loadError === ""
            text: "The driver is not using the saved configuration because parts of it are not valid. Correct them and apply."
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: window.v.loaded
            spacing: 16

            ScrollView {
                id: left
                Layout.preferredWidth: 220
                Layout.fillHeight: true
                contentWidth: availableWidth
                ColumnLayout {
                    width: left.availableWidth
                    spacing: 20
                    GroupPanel { Layout.fillWidth: true }
                    SettingsPanel { Layout.fillWidth: true }
                }
            }
            DeviceView {
                Layout.fillWidth: true
                Layout.fillHeight: true
            }
            ScrollView {
                id: right
                Layout.preferredWidth: 380
                Layout.fillHeight: true
                contentWidth: availableWidth
                BindingEditor { width: right.availableWidth }
            }
        }
        Item {
            Layout.fillHeight: true
            visible: !window.v.loaded
        }
    }

    footer: Pane {
        padding: 12
        visible: window.v.loaded
        RowLayout {
            anchors.fill: parent
            spacing: 8

            Button {
                readonly property var first: window.v.problems[0]
                visible: window.v.problems.length > 0
                flat: true
                icon.name: "dialog-warning"
                text: window.v.problems.length === 1 ? "1 problem" : window.v.problems.length + " problems"
                ToolTip.visible: hovered
                ToolTip.text: window.v.problems.map(p => p.text).join("\n")
                onClicked: {
                    if (first.group !== null)
                        Store.send("select_group", { "index": first.group })
                    if (first.control !== null)
                        Store.send("select", { "control": first.control })
                }
            }
            Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: window.v.problems.length > 0 ? window.v.problems[0].text.replace(/\s*\n\s*/g, " ")
                    : window.v.applying ? "Applying…"
                    : window.v.dirty ? "Unsaved changes" : ""
            }
            Button {
                text: "Revert"
                icon.name: "document-revert"
                enabled: window.v.dirty && !window.v.applying
                onClicked: Store.send("revert")
            }
            Button {
                text: "Apply"
                icon.name: "dialog-ok-apply"
                enabled: window.v.dirty && !window.v.applying && window.v.daemon === "running"
                onClicked: Store.send("apply")
            }
        }
    }

    component Question: Dialog {
        default property alias message: label.text
        anchors.centerIn: Overlay.overlay
        modal: true
        width: 440
        contentItem: Label { id: label; wrapMode: Text.Wrap }
    }

    Question {
        id: closeDialog
        property bool applying: false
        title: "Unsaved changes"
        message: "Apply the changes before closing?"
        footer: DialogButtonBox {
            Button {
                text: "Apply"
                enabled: window.v.daemon === "running"
                onClicked: {
                    closeDialog.applying = true
                    closeDialog.close()
                    Store.send("apply")
                }
            }
            Button { text: "Discard"; onClicked: window.quit() }
            Button { text: "Cancel"; onClicked: closeDialog.close() }
        }
    }
    Question {
        id: conflictDialog
        title: "Changed elsewhere"
        message: "The configuration was changed outside this window since it was loaded. Which version should be kept?"
        closePolicy: Popup.NoAutoClose
        // Closed without an answer.
        onClosed: if (window.v.conflict) Store.send("dismiss_conflict")
        footer: DialogButtonBox {
            Button {
                text: "Mine"
                onClicked: { conflictDialog.close(); Store.send("apply", { "overwrite": true }) }
            }
            Button {
                text: "The other"
                onClicked: { conflictDialog.close(); Store.send("take_theirs") }
            }
            Button {
                text: "Cancel"
                onClicked: conflictDialog.close()
            }
        }
    }

    Debug { target: window }
}
