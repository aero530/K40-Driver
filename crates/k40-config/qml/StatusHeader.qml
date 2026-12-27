import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import org.k40.config

// Device state in one line.
RowLayout {
    id: header

    readonly property var v: Store.v
    readonly property string device: {
        switch (v.daemon) {
        case "running":
            if (!v.connected)
                return "K40 not connected"
            switch (v.transport) {
            case "usb": return "Connected via USB"
            case "bluetooth": return "Connected via Bluetooth"
            default: return "Connected"
            }
        case "starting": return "Starting the driver…"
        case "unknown": return "Looking for the driver…"
        default: return "Driver not running"
        }
    }

    spacing: 24

    component Fact: RowLayout {
        property alias name: nameLabel.text
        property alias value: valueLabel.text
        visible: header.v.connected && value !== ""
        spacing: 6
        Label { id: nameLabel; opacity: 0.7 }
        Label { id: valueLabel; textFormat: Text.PlainText }
    }

    RowLayout {
        spacing: 8
        Rectangle {
            implicitWidth: 10
            implicitHeight: 10
            radius: 5
            color: header.v.connected ? "#27ae60" : header.v.daemon === "running" ? "#f67400" : "#da4453"
        }
        Label { text: header.device; font.bold: true }
    }
    Fact {
        name: "Battery"
        value: header.v.battery === null ? "unknown" : header.v.battery + "%"
    }
    Fact { name: "Active group"; value: header.v.activeGroupName ?? "" }
    Fact { name: "Firmware"; value: header.v.firmware }
    Item { Layout.fillWidth: true }
}
