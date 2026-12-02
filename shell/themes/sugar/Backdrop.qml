import QtQuick
import "../common"
import "Sugar.js" as Sugar

// Sugar backdrop: dark chocolate drizzled with cream, and
// a piped shell border of frosting along the bottom. Drawn once.
BackdropStage {
    id: root

    property color cInk: Sugar.ink(root.theme)
    property color cCream: Sugar.cream(root.theme)
    property color cFrost: Sugar.frosting(root.theme)
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
