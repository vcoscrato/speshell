import QtQuick
import "../common"
import "Christmas.js" as Christmas

// Christmas backdrop: a winter pine night. Low down, snow-laden firs at two depths on a
// far snowfield, one hung with a string of warm lights, and a snow bank along the
// bottom; a few still snowflakes in the air. Drawn once.
BackdropStage {
    id: root

    property color cDeep: root.theme.crust
    property color cIce: Christmas.ice(root.theme)
    property color cSnow: Christmas.snow(root.theme)
    property color cSnowShade: Christmas.snowShade(root.theme)
    property color cGold: Christmas.gold(root.theme)
    property color cGlow: Christmas.glow(root.theme)
    property color cBerry: Christmas.berry(root.theme)
    fragmentShader: Qt.resolvedUrl("qsb/Backdrop.qsb")
}
