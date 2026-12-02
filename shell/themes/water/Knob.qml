import QtQuick
import "../common"

// Water's knob for Speshell's sliders and switches: a drop that stretches along
// its motion and wobbles back, ringed by a ripple while held or hovered.
KnobStage {
    id: root
    animated: true

    // Lags the knob, overshooting a little, so the gap between them is its motion and
    // the wobble after it.
    property real trail: root.travel

    Behavior on trail { SpringAnimation { spring: 6; damping: 0.25 } }

    ShaderEffect {
        anchors.centerIn: parent
        width: root.size * 2
        height: root.size * 2
        property size area: Qt.size(width, height)
        property real size: root.size
        property real stretch: Math.max(-1, Math.min(1, (root.travel - root.trail) / 14))
        property real glow: root.glow
        property real dim: root.checked ? 0 : 1
        property real time: root.time
        property color cWater: root.theme.accent
        property color cLight: root.theme.sky
        property color cFoam: root.theme.text
        property color cDeep: root.theme.crust
        fragmentShader: Qt.resolvedUrl("qsb/Knob.qsb")
    }
}
