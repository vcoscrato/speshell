import QtQuick
import "Colors.js" as Colors

// A backdrop's API, and its size and base color as uniforms; the backdrop sets its other
// colors and `fragmentShader`.
ShaderEffect {
    id: root

    // ── Speshell effects API: backdrop ───────────────────────
    property var theme: Colors.fallback

    property size size: Qt.size(width, height)
    property color cBase: root.theme.bg
}
