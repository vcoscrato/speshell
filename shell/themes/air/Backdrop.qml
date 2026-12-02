import QtQuick
import "../common"

// Air backdrop: two banks of cloud, threads of wind curling across the
// panel, and a few leaves caught in them. Drawn once.
BackdropStage {
    id: root

    property color cDeep: root.theme.crust
    property color cText: root.theme.text
    property color cAccent: root.theme.accent
    property color cLeafBack: root.theme.peach
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
