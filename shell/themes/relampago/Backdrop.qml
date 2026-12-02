import QtQuick
import "../common"
import "Bolt.js" as Bolt

// Relâmpago backdrop: asphalt, a checkered flag in the corner, pinstripes,
// and a forked bolt. Drawn once.
BackdropStage {
    id: root

    property color cDeep: Bolt.rubber(root.theme)
    property color cText: root.theme.text
    property color cPaint: Bolt.paint(root.theme)
    property color cGlow: Bolt.glow(root.theme)
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
