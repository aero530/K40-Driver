import QtQuick
import org.k40.config

// Carries out --send and --screenshot.
Item {
    id: debug

    required property Window target
    readonly property var options: JSON.parse(Backend.debug)
    readonly property bool ready: Store.v.loaded || Store.v.daemon === "stopped" || Store.v.loadError !== ""
    property bool started: false

    // Later, since `ready` changes in the middle of an update of the view.
    onReadyChanged: Qt.callLater(begin)
    Component.onCompleted: Qt.callLater(begin)

    function begin() {
        if (!ready || started)
            return
        started = true
        for (const command of options.send)
            Backend.send(command)
        if (options.screenshot)
            shoot.start()
    }

    // Time for the daemon to answer and for the layout to settle.
    Timer {
        id: shoot
        interval: 1500
        onTriggered: {
            const saved = Backend.saveScreenshot(debug.target, debug.options.screenshot)
            if (!saved)
                console.error("cannot save " + debug.options.screenshot)
            Qt.exit(saved ? 0 : 1)
        }
    }
}
