import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// What is wrong with the field above. Takes no space if nothing is.
Label {
    Layout.fillWidth: true
    visible: text !== ""
    wrapMode: Text.Wrap
    color: "#da4453"
    textFormat: Text.PlainText
}
