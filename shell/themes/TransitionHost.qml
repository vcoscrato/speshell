import QtQuick
import qs.components

// The theme's launcher transition round a panel (see themes/README.md), as the launcher
// and the lock and login card host it: it draws over the host and may capture `panel`
// to animate it. Its exit plays once `playing` goes false, and finished() follows: when
// the transition reports its end, 2.5 s at most should it never, or, without one, after
// `bareExit` ms, what the host's own exit takes.
Loader {
    id: root

    property Item panel: null
    // The panel's place in the host.
    property rect panelRect
    property bool playing: false
    property int bareExit: 0
    readonly property bool ready: root.status === Loader.Ready
    // EffectClock runs at this speed and frame rate; a transition left running after
    // transitions are turned off finishes at normal speed.
    readonly property real timeScale: EffectsService.launcherSpeed > 0 ? EffectsService.launcherSpeed : 1
    readonly property int frameRate: EffectsService.frameRate

    signal finished()

    anchors.fill: parent

    onPlayingChanged: {
        if (root.playing)
            bound.stop();
        else
            bound.restart();
    }

    Binding {
        target: root.item
        property: "panel"
        value: root.panel
    }

    Binding {
        target: root.item
        property: "panelRect"
        value: root.panelRect
    }

    Binding {
        target: root.item
        property: "panelRadius"
        value: Theme.surfaceRadius
    }

    Binding {
        target: root.item
        property: "active"
        value: root.playing
    }

    Binding {
        target: root.item
        property: "theme"
        value: Theme
    }

    Connections {
        target: root.item
        ignoreUnknownSignals: true

        // Once an exit; the transition may be gone after finished().
        function onClosingFinished() {
            if (!bound.running)
                return;
            bound.stop();
            root.finished();
        }
    }

    Timer {
        id: bound
        interval: root.ready ? Math.round(2500 / Math.max(0.25, root.timeScale)) : root.bareExit
        onTriggered: root.finished()
    }
}
