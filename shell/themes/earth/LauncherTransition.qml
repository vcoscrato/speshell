import QtQuick
import "Stone.js" as Stone
import "../common/Colors.js" as Colors
import "../common"

// Earth launcher transition: the ground cracks open below the launcher and the
// launcher punches up out of it as a stone slab, flinging rock chips and dust; it
// lands with a jolt that cracks it, and its stone breaks off from there outward to
// leave the panel.
// Boulders rise after it and hover around the launcher while it is open. Closing
// drops them, pulls the stone back over the panel, and sinks the slab back into the
// ground.
LauncherStage {
    id: root

    // ── Choreography (seconds) ──────────────────────────────
    enterTime: 1.0
    exitTime: 0.7
    tailTime: 0.25

    readonly property real ground: panelRect.y + panelRect.height
    readonly property real depth: panelRect.height + 24
    readonly property real pad: 30

    function span(x, a, b) { return Math.max(0, Math.min(1, (x - a) / (b - a))); }
    // Overshoots slightly before settling, like a slab punched up.
    function backOut(x) { const c = 1.9; return 1 + (c + 1) * Math.pow(x - 1, 3) + c * Math.pow(x - 1, 2); }

    // Entrance: the ground cracks (0-0.1), the slab punches up and overshoots
    // (0.08-0.37), lands with a jolt that cracks it (0.37-0.5), and its shell breaks
    // off from where it landed outward (0.42-1). Exit: the chunks fly back (0-0.25),
    // then it sinks, slowly at first (0.22-0.85).
    readonly property real rise: leave > 0
        ? Math.pow(span(leave, 0.22, 0.85), 2) * depth
        : (1 - backOut(span(enter, 0.08, 0.37))) * depth
    readonly property real cracks: leave > 0 ? 1 : span(enter, 0.37, 0.5)
    readonly property real crumble: leave > 0 ? 1 - span(leave, 0, 0.25) : span(enter, 0.42, 1)
    // A short sideways jolt on landing.
    readonly property real jolt: leave > 0 ? 0 : 4 * Math.sin(span(enter, 0.37, 0.5) * Math.PI * 4) * (1 - span(enter, 0.37, 0.5))
    readonly property real crackOpen: leave > 0
        ? Math.min(span(leave, 0.15, 0.3), 1 - span(leave, 0.88, 1))
        : Math.min(span(enter, 0, 0.1), 1 - span(enter, 0.48, 0.75))
    readonly property real crackLen: (panelRect.width / 2 + 40) * (leave > 0 ? 1 : span(enter, 0, 0.14))
    readonly property real burstAt: 0.08
    property real burst: -1
    // Boulders: rise once the slab has landed, drop first when it closes.
    readonly property real lift: span(enter, 0.4, 1)
    readonly property real fall: span(leave, 0, 0.55)
    readonly property real dust: leave > 0 ? span(leave, 0.22, 1) : span(enter, 0.08, 1)

    // The slab's stone: one ramp of the theme's neutrals, warmed a little.
    readonly property color slabLight: Stone.tone(root.theme, "subtextBright", 0.2)
    readonly property color slabMid: Colors.mix(Colors.mix(root.theme.surface2, root.theme.subtext, 0.42), root.theme.peach, 0.12)
    readonly property color slabDark: Stone.tone(root.theme, "cardHover", 0.12)

    // The burst's age, from when the slab starts up.
    onAdvanced: dt => {
        if (root.active && root.leave === 0 && root.enter >= root.burstAt)
            root.burst = root.burst < 0 ? 0 : root.burst + dt;
    }

    // ── The panel as a rising slab; otherwise the real panel shows ──
    // It covers only what shows of the slab: from just above its top down to the
    // ground line.
    ShaderEffect {
        id: slab
        visible: root.capturing && root.panel !== null
        x: root.panelRect.x - root.pad
        y: Math.min(root.ground, root.panelRect.y + root.rise - root.pad)
        width: root.panelRect.width + 2 * root.pad
        height: root.ground + 1 - y
        // Four rows for the slab and four for each crumb, two from each of 42 columns
        // (LauncherTransition.glsl).
        property real rows: 4 * (1 + 2 * 42)
        mesh: GridMesh {
            resolution: Qt.size(1, slab.rows - 1)
        }
        property var source: root.panelTexture
        property rect rect: Qt.rect(x, y, width, height)
        property rect panel: root.panelRect
        property real radius: root.panelRadius
        property real ground: root.ground
        property point offset: Qt.point(root.jolt, root.rise)
        property real cracks: root.cracks
        property real crumble: root.crumble
        property color cLight: root.slabLight
        property color cMid: root.slabMid
        property color cDark: root.slabDark
        property color cEdge: Stone.tone(root.theme, "crust", 0.1)
        vertexShader: Qt.resolvedUrl("qsb/LauncherTransition.vert.qsb")
        fragmentShader: Qt.resolvedUrl("qsb/LauncherTransition.qsb")
    }

    // Crack, dust, and chips stay in a band around the ground line: the chips rise
    // at most 146 px and reach 16 px past their middles.
    ShaderEffect {
        id: groundBand
        x: root.panelRect.x - 260
        y: root.ground - 170
        width: root.panelRect.width + 520
        height: 250
        visible: root.capturing || root.dust < 1
        // Four rows for the band of the crack and dust and four for each of 14 chips
        // (LauncherTransition.ground.glsl).
        property real rows: 4 * (1 + 14)
        mesh: GridMesh {
            resolution: Qt.size(1, groundBand.rows - 1)
        }
        property rect rect: Qt.rect(x, y, width, height)
        property point origin: Qt.point(root.panelRect.x + root.panelRect.width / 2, root.ground)
        property real crackLen: root.crackLen
        property real crackOpen: root.crackOpen
        property real burst: root.leave > 0 ? -1 : root.burst
        property real dust: root.dust
        property real spread: root.panelRect.width / 2
        property color cDust: Colors.mix(root.slabMid, root.slabLight, 0.55)
        property color cDustShade: root.slabMid
        property color cRock: root.slabMid
        property color cDark: Stone.tone(root.theme, "bg", 0.1)
        vertexShader: Qt.resolvedUrl("qsb/LauncherTransition.ground.vert.qsb")
        fragmentShader: Qt.resolvedUrl("qsb/LauncherTransition.ground.qsb")
    }

    Boulders {
        readonly property real margin: 240
        visible: root.lift > 0 && root.fall < 1
        x: root.panelRect.x - margin
        y: root.panelRect.y - margin
        width: root.panelRect.width + 2 * margin
        height: root.panelRect.height + 2 * margin
        time: root.clock.simTime
        panel: root.panelRect
        ground: root.ground
        lift: root.lift
        fall: root.fall
        cLight: root.slabLight
        cMid: root.slabMid
        cDark: root.slabDark
        cEdge: Stone.tone(root.theme, "crust", 0.1)
    }
}
