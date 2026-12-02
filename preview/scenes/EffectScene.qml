import QtQuick
import Quickshell

// What the effect scenes share: a screen-sized stage on the harness's `previewTime`, the
// effects in EFFECTS_DIR as EffectsService loads them (each part a <Part>.qml there, by
// name), and `swatch`, Theme.qml's color names from THEME_INI's [Colors].
Item {
    id: root
    width: 1920
    height: 1080
    property real previewTime: 0

    readonly property var swatch: themeIni.colors
    readonly property var effects: {
        const parts = ({});
        for (const part of ["launcherTransition", "wallpaperTransition", "backdrop", "interactions", "knob", "clock"]) {
            parts[part] = null;
            const component = Qt.createComponent("file://" + Quickshell.env("EFFECTS_DIR") + "/" + part.charAt(0).toUpperCase() + part.substring(1) + ".qml");
            if (component.status === Component.Ready)
                parts[part] = component;
            else if (/\.qml:\d+:/.test(component.errorString()))
                console.error(component.errorString());
        }
        return parts;
    }

    ThemePalette { id: themeIni }
}
