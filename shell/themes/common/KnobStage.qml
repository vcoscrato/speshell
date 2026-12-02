import QtQuick
import "Colors.js" as Colors

// A knob's API, and `size`, the side of the thumb's square.
Item {
    // ── Speshell effects API: knob ──────────────────────────
    property var theme: Colors.fallback
    property bool pressed: false
    property bool hovered: false
    property bool checked: true
    property real travel: 0

    readonly property real size: Math.min(width, height)
}
