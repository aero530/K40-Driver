import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// A message across the window, with buttons as children.
Rectangle {
    id: banner

    property string text
    property bool error: false
    default property alias actions: buttons.data
    readonly property color accent: error ? "#da4453" : "#3daee9"

    Layout.fillWidth: true
    implicitHeight: row.implicitHeight + 16
    color: Qt.alpha(accent, 0.15)
    border.color: Qt.alpha(accent, 0.6)
    radius: 4

    RowLayout {
        id: row
        anchors.fill: parent
        anchors.margins: 8
        spacing: 12

        Label {
            Layout.fillWidth: true
            text: banner.text
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            maximumLineCount: 8
            elide: Text.ElideRight
        }
        RowLayout {
            id: buttons
            spacing: 6
        }
    }
}
