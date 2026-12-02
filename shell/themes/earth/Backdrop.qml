import QtQuick
import "../common"

// Earth backdrop: the panel as a cut through layered rock, cracked here
// and there, with pebbles in it. Drawn once.
BackdropStage {
    id: root

    property color cDeep: root.theme.crust
    property color cText: root.theme.text
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
