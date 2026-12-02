import QtQuick
import Quickshell
import Quickshell.Io
import "../../shell/themes/common/Colors.js" as Colors

// `colors`: the palette as effects receive it, by Theme.qml's names, from the [Colors] of
// the theme.ini at THEME_INI (Cosmos fills the gaps), for scenes that stand in for
// Speshell's own surfaces.
FileView {
    id: file
    path: Quickshell.env("THEME_INI") || ""
    blockLoading: true

    readonly property var colors: {
        // theme.ini's names that Theme.qml calls otherwise.
        const names = { base: "bg", surface0: "card", surface1: "cardHover", overlay0: "overlay",
                        subtext0: "subtext", subtext1: "subtextBright", red: "error", green: "success" };
        const ini = {};
        for (const line of String(file.text()).split("\n")) {
            const m = line.match(/^\s*(\w+)\s*=\s*(#[0-9a-fA-F]{6})/);
            if (m)
                ini[names[m[1]] || m[1]] = Qt.color(m[2]);
        }
        const colors = Object.assign({}, Colors.fallback, ini);
        colors.accent = ini.accent || colors.peach;
        colors.warning = colors.yellow;
        return colors;
    }
}
