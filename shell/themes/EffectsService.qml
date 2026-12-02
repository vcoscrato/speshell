pragma Singleton
import QtQuick
import Quickshell
import "ThemeProvider.js" as ThemeProvider

// Loads the active theme's effects: the parts its folder holds, or the folder of the
// theme its theme.ini names with `effects`. Each part is optional, a <Part>.qml: the
// launcher and wallpaper transitions, the backdrop of Speshell's surfaces, effects on
// its controls, a knob for its sliders and switches, and a clock face.
// See themes/README.md.
Singleton {
    id: root

    // The parts, by the name they go by here; each is <Part>.qml in the folder.
    readonly property var parts: ["launcherTransition", "wallpaperTransition", "backdrop", "interactions", "knob", "clock"]

    // Effects by directory, each loaded once and kept: the active theme's, and
    // those the theme gallery previews. A transition from the last active ones may still
    // be playing, such as the launcher's exit after picking a theme.
    readonly property var loaded: ({})
    // Bound by shell.qml (and greeter.qml / shot.qml), so EffectsService itself pulls
    // in no desktop services on the login screen.
    property string effectsDir: ""
    readonly property var current: root.effectsIn(root.effectsDir)

    // Power saver turns every moving part off; the still backdrop and clock face stay.
    property bool enabled: true

    // Speeds from config, one per kind of effect: a multiple of normal speed; 0 turns
    // that kind off. Hosts pass them on as `timeScale`, which EffectClock follows.
    property real launcherSpeed: 1
    property real wallpaperSpeed: 1
    property real controlsSpeed: 1
    // Frames per second of effects, passed on as `frameRate`: 0 ticks with every frame
    // the display shows. Balanced halves them on battery.
    property int frameRate: 60

    signal loadFailed(string dir, var errors)

    readonly property Component launcherTransition: root.enabled && root.launcherSpeed > 0
        ? root.optional("launcherTransition") : null
    readonly property Component wallpaperTransition: root.enabled && root.wallpaperSpeed > 0
        ? root.optional("wallpaperTransition") : null
    // Still, so it stays with every effect off.
    readonly property Component backdrop: root.optional("backdrop")
    readonly property Component interactions: root.enabled && root.controlsSpeed > 0
        ? root.optional("interactions") : null
    // The thumb of sliders and switches; moved only by the hand, so it stays with
    // control effects off. Power saver uses the plain thumb, which never animates.
    readonly property Component knob: root.enabled ? root.optional("knob") : null
    // The clock panel's face. It stays in power saver, told to keep still.
    readonly property Component clock: root.optional("clock")

    // Controls report the user's hand on them here; InteractionsLayer passes these on
    // to the effects' interactions. `knob` is the thumb that moved `dx` px or was let go,
    // `target` what was picked, `pointer` the MouseArea clicked to pick it (null from the
    // keyboard), and `control` the switch turned on or off.
    signal knobMoved(Item knob, real dx)
    signal knobReleased(Item knob)
    signal picked(Item target, Item pointer)
    signal switched(Item control, bool on)

    // Tells a knob that follows the pointer (it declares `pointer`) where the pointer is
    // over its control, given by `area`'s `mouse`, in the knob's own coordinates.
    // Untyped, since qmllint only knows a Loader's item as a QObject.
    function pointKnob(knobItem, area, mouse) {
        if (knobItem && "pointer" in knobItem)
            knobItem.pointer = area.mapToItem(knobItem, mouse.x, mouse.y);
    }

    // Tells a knob on a switch that asks (it declares `switchArea`) the whole switch, as
    // `area` returns it in the knob's own coordinates, kept up to date as it moves.
    function placeKnobOnSwitch(knobItem, area) {
        if (knobItem && "switchArea" in knobItem)
            knobItem.switchArea = Qt.binding(area);
    }

    // The wallpaper transition of the effects in `dir`, as wallpaperTransition is the
    // active ones'.
    function wallpaperTransitionIn(dir) {
        const effects = root.enabled && root.wallpaperSpeed > 0 ? root.effectsIn(dir) : null;
        return effects ? effects.wallpaperTransition || null : null;
    }

    function optional(name) {
        return root.current && root.current[name] || null;
    }

    // The parts in `dir` by name, each a Component, or null for one that isn't there,
    // which fails with no line number, or that fails to load; those are reported together.
    function create(dir) {
        const effects = ({});
        const errors = [];
        for (const part of root.parts) {
            effects[part] = null;
            const component = Qt.createComponent(ThemeProvider.fileUrl(dir + "/" + part.charAt(0).toUpperCase() + part.substring(1) + ".qml"));
            if (component.status === Component.Ready)
                effects[part] = component;
            else if (/\.qml:\d+:/.test(component.errorString()))
                errors.push(component.errorString().trim());
        }
        if (errors.length > 0)
            root.loadFailed(dir, errors);
        return effects;
    }

    // The effects in `dir`, loaded the first time they are asked for, so a wallpaper change
    // sees its new effects' transition at once. null for none.
    function effectsIn(dir) {
        if (dir === "")
            return null;
        // Filled in place, so reading it from a binding does not loop.
        if (!(dir in root.loaded))
            root.loaded[dir] = root.create(dir);
        return root.loaded[dir];
    }
}
