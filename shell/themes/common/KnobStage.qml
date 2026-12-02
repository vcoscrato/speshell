import QtQuick
import "Colors.js" as Colors

// A knob's API, its square `size`, hover/press `glow`, and an optional EffectClock
// that ticks only while `animated` and glowing.
Item {
    id: root

    // ── Speshell effects API: knob ──────────────────────────
    property var theme: Colors.fallback
    property bool pressed: false
    property bool hovered: false
    property bool checked: true
    property real travel: 0

    readonly property real size: Math.min(width, height)
    property real glow: root.pressed || root.hovered ? 1 : 0
    property bool animated: false
    readonly property real time: clockLoader.item ? clockLoader.item.clock : 0

    Behavior on glow { NumberAnimation { duration: 150 } }

    Loader {
        id: clockLoader
        active: root.animated && root.glow > 0 && root.checked
        sourceComponent: Component { EffectClock {} }
    }
}
