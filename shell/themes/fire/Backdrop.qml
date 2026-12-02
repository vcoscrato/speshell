import QtQuick
import "../common"

// Fire backdrop: banked heat glowing up from the bottom edge in flame
// tongues, embers rising off it, and smoke darkening the top. Drawn once.
BackdropStage {
    id: root

    property color cDeep: root.theme.crust
    property color cAccent: root.theme.accent
    property color cEmber: root.theme.peach
    property color cFlame: root.theme.error
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
