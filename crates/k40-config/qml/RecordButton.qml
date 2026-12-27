import QtQuick
import QtQuick.Controls
import org.k40.config

// Records the next shortcut pressed on the keyboard.
Button {
    id: button

    property string partial
    signal recorded(string combo)

    function feed(event, pressed) {
        event.accepted = true
        if (event.isAutoRepeat)
            return
        const result = JSON.parse(Backend.recordKey(event.nativeScanCode, pressed))
        partial = result.text
        if (result.done) {
            checked = false
            recorded(result.text)
        }
    }

    checkable: true
    icon.name: "media-record"
    text: !checked ? "Record" : partial === "" ? "Press keys…" : partial + "+…"
    onCheckedChanged: {
        partial = ""
        if (checked) {
            Backend.recordStart()
            forceActiveFocus()
        }
    }
    onActiveFocusChanged: if (!activeFocus) checked = false

    Keys.enabled: checked
    // Keeps Ctrl+S and the like from triggering something in this window instead.
    Keys.onShortcutOverride: event => event.accepted = true
    Keys.onPressed: event => feed(event, true)
    Keys.onReleased: event => feed(event, false)

    ToolTip.visible: hovered && !checked
    ToolTip.delay: 600
    ToolTip.text: "Press the shortcut on your keyboard. Shortcuts that the desktop itself uses,\nsuch as Alt+Tab, have to be typed or put together instead."
}
