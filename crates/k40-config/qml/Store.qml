pragma Singleton
import QtQuick
import org.k40.config

// The parsed view of the session; everything shown is bound to `v`.
QtObject {
    readonly property var v: JSON.parse(Backend.view)
    readonly property var choices: JSON.parse(Backend.choices)

    readonly property var controlNames: ({
        "outer": "Outer ring", "inner": "Inner dial",
        "previous": "Preset button <", "next": "Preset button >"
    })

    function controlName(control) {
        return controlNames[control] ?? "Key " + control.substring(3)
    }

    function send(cmd, args) {
        Backend.send(JSON.stringify(Object.assign({ "cmd": cmd }, args)))
    }

    // "leftbracket" -> "Leftbracket", "play-pause" -> "Play pause"
    function title(name) {
        const text = name.replace(/-/g, " ")
        return text.charAt(0).toUpperCase() + text.slice(1)
    }
}
