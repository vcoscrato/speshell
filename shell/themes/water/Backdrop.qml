import QtQuick
import "../common"

// Water backdrop: the panel seen from under water, with light shafts and
// caustics near the surface, deepening below, and bubbles rising. Drawn once.
BackdropStage {
    id: root

    property color cDeep: root.theme.crust
    property color cText: root.theme.text
    property color cLight: root.theme.sky
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
