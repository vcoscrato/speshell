import QtQuick
import "../common"

// Cosmos backdrop: a faint nebula lane across the panel, star dust
// thickest along it, and a few glints. Drawn once.
BackdropStage {
    id: root

    property color cDeep: root.theme.crust
    property color cText: root.theme.text
    property color cAccent: root.theme.accent
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
