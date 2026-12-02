import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.bar
import qs.clock
import qs.components
import qs.core
import qs.launcher
import qs.notifications
import qs.themes
import qs.tools

// Renders Speshell's real bar offscreen over the theme's wallpaper, once with nothing
// open (`bar`) and once with each panel in SHOTS open, the launcher (`launcher`), the
// theme gallery at its themes (`themes`) or the theme's wallpapers (`wallpapers`), or the
// OSD (`osd`) at the level SHOT_OSD names (`output`, `input`, `brightness`, `keyboard`)
// or, for anything else, at a state, three toasts (`toasts`), or dictation's card while it
// listens (`dictation`) and with its text (`dictated`).
// shot.sh copies this file to the root of a copy of the tree, so `qs.*` and the shipped
// themes resolve. For each shot it saves OUT/<name>.png and logs the area to keep as
// "crop <name> x y w h".
//
// A timer and a screen recording run throughout, so the bar's chips and the panels
// that show them have something to show. shot.sh passes SHOTS (space-separated) and OUT,
// and picks the theme in the data directory it gives; the other env options are in
// preview/README.md.
ShellRoot {
    id: shell

    readonly property string out: Quickshell.env("OUT") || "/tmp"
    property var shots: []
    property int index: -1
    property var bar: null
    property var launcher: null
    property var gallery: null
    property var osd: null
    property var toasts: null
    // The toasts' list, moved into the scene.
    property Item toastList: null
    // The OSD's card, moved into the scene.
    property Item osdCard: null
    property var dictation: null
    // Dictation's card, moved into the scene.
    property Item dictationCard: null
    property int waits: 0

    function create(path, properties) {
        const component = Qt.createComponent(path);
        if (component.status !== Component.Ready) {
            console.error(component.errorString());
            Qt.quit();
            return null;
        }
        // Never mapped: its content draws into the grabbed scene instead.
        const window = component.createObject(scene, Object.assign({
            visible: false,
            implicitWidth: scene.width,
            implicitHeight: scene.height
        }, properties));
        for (const child of window.contentItem.children.slice())
            child.parent = scene;
        return window;
    }

    function start() {
        TimerService.start(25 * 60, "Tea");
        // Published, so the tools' look at the processes leaves it.
        ActivityService.published = [ActivityService.entry({
            id: "screen-recording", state: "active", label: "Recording", iconName: "screen-recording",
            tone: "error", startedAt: Date.now() - 78000, actions: [{ id: "stop", label: "Stop and save" }]
        })];
        if (Quickshell.env("SHOT_SAMPLES") === "1")
            shell.fillSamples();
        shell.bar = shell.create("bar/Bar.qml", { modelData: Quickshell.screens[0] });
        // The playing track's cover is someone else's art; SHOT_MEDIA=1 keeps it.
        if (Quickshell.env("SHOT_MEDIA") !== "1")
            shell.find(scene, item => "coverButton" in item).visible = false;
        const asked = (Quickshell.env("SHOTS") || "").split(" ").filter(name => name !== "");
        shell.shots = ["bar"].concat(asked.length > 0 ? asked
            : Object.keys(PanelService.panels).filter(panel => PanelService.isSupported(panel)).concat(["launcher", "osd"]));
        shell.advance();
    }

    // Made-up notifications, so the panel shows its list rather than its empty state.
    function fillSamples() {
        const minutes = count => new Date(Date.now() - count * 60000);
        NotificationService.notificationHistory = [
            { id: 1, appName: "Firefox", appIcon: "firefox", summary: "Download complete",
                body: "speshell-0.3.tar.gz finished downloading.", urgency: 1, time: minutes(2) },
            { id: 2, appName: "Calendar", appIcon: "org.gnome.Calendar", summary: "Standup in 10 minutes",
                body: "Weekly sync with the team, room 2 or the usual call link.", urgency: 1, time: minutes(14) },
            { id: 3, appName: "Battery", appIcon: "", summary: "Battery low",
                body: "15% left. Plug in soon.", urgency: 2, time: minutes(48) },
            { id: 4, appName: "Signal", appIcon: "signal-desktop", summary: "Ana",
                body: "Are we still on for tonight? I can bring the board games if you want, or we just talk.",
                urgency: 1, time: minutes(95) },
            { id: 5, appName: "Thunderbird", appIcon: "thunderbird", summary: "3 new messages",
                body: "", urgency: 1, time: minutes(240) }
        ];
    }

    function advance() {
        shell.index++;
        if (shell.index >= shell.shots.length) {
            Qt.quit();
            return;
        }
        const name = shell.shots[shell.index];
        shell.bar.closeDropdown();
        if (name === "launcher") {
            // Shown first, as the launcher's keybinding does, so the service searches.
            LauncherService.shown = true;
            shell.launcher = shell.create("launcher/LauncherOverlay.qml", { phase: "open" });
            LauncherService.setQuery(Quickshell.env("SHOT_QUERY") || "");
        } else if (name === "themes" || name === "wallpapers") {
            shell.gallery = shell.create("themes/ThemeGallery.qml", {});
            ThemeService.openGallery(name);
            typing.restart();
        } else if (name === "osd") {
            shell.showOsd();
        } else if (name === "toasts") {
            shell.showToasts();
        } else if (name === "dictation" || name === "dictated") {
            shell.showDictation(name === "dictated");
        } else if (name !== "bar") {
            const button = shell.bar.buttonFor(name);
            // The weather's button shows once the forecast arrives.
            if (PanelService.isSupported(name) && !button && shell.waits < 10) {
                shell.waits++;
                shell.index--;
                retry.restart();
                return;
            }
            shell.waits = 0;
            if (!button) {
                console.warn("shot: no panel", name, "here");
                Qt.callLater(shell.advance);
                return;
            }
            shell.bar.toggleDropdown(name, button, null);
        }
        settle.restart();
    }

    // The OSD where it shows on a screen: centered, above the bottom edge.
    function showOsd() {
        const before = scene.children.length;
        shell.osd = shell.create("notifications/OsdWindow.qml", {});
        shell.osdCard = scene.children.slice(before).find(item => shell.find(item, child => "pinnedContent" in child));
        const level = Quickshell.env("SHOT_OSD") || "output";
        if (["output", "input", "brightness", "keyboard"].includes(level))
            OsdService.showLevel(level);
        else
            OsdService.show("airplane", "Airplane mode on", "");
        const card = shell.osdCard;
        const body = shell.find(card, item => "pinnedContent" in item);
        card.anchors.fill = undefined;
        card.width = Qt.binding(() => body.implicitWidth + Theme.panelPadding * 2);
        card.height = Qt.binding(() => body.implicitHeight + Theme.panelPadding * 2);
        card.x = Qt.binding(() => (scene.width - card.width) / 2);
        card.y = Qt.binding(() => scene.height - Theme.osdMargin - card.height);
    }

    // Dictation's card where it docks with the bar at the top: under the bar's right end.
    function showDictation(ready) {
        const before = scene.children.length;
        shell.dictation = shell.create("tools/DictationWindow.qml", {});
        const card = scene.children.slice(before).find(item => shell.find(item, child => "pinnedContent" in child));
        const bar = ConfigService.settings.bar;
        card.x = Qt.binding(() => scene.width - card.width - Math.max(Theme.spacingSmall,
            Math.round(scene.width * (100 - bar.width) / 200)));
        card.y = Qt.binding(() => bar.margin + bar.height + bar.gap + Theme.spacingSmall);
        shell.dictationCard = card;
        if (ready) {
            DictationService.text = "Let's move the review to Thursday afternoon, and I'll send the updated slides before then.";
            DictationService.phase = "ready";
        } else {
            DictationService.settled = "Let's move the review to Thursday afternoon, and I'll send";
            DictationService.pending = "the updated slides";
            DictationService.level = 0.5;
            DictationService.phase = "listening";
        }
    }

    // The toasts where they show on a screen with the bar at the top: in the bottom right
    // corner, the oldest nearest it.
    function showToasts() {
        const before = scene.children.length;
        shell.toasts = shell.create("notifications/NotificationToastWindow.qml", {});
        const list = scene.children.slice(before).find(item => "verticalLayoutDirection" in item);
        list.anchors.fill = undefined;
        list.width = Theme.toastWidth;
        list.height = scene.height / 2;
        list.x = scene.width - list.width - Theme.spacingXL;
        list.y = scene.height - list.height - Theme.spacingXL;
        shell.toastList = list;
        NotificationService.addInternalNotification("shot-saved", "Screenshot saved", "Copied to the clipboard and saved in Pictures.", true);
        NotificationService.addInternalNotification("shot-timer", "Tea is ready", "The 4 minute timer finished.", true);
        NotificationService.addInternalNotification("shot-battery", "Battery low", "15% left. Plug in soon.", true, 2);
    }

    function save(name) {
        // The bar's dropdown: the one item that hosts a panel.
        const dropdown = shell.find(scene, item => "panelItem" in item && "anchorX" in item);
        let area = Qt.rect(0, 0, scene.width, scene.height);
        if (name === "launcher") {
            const width = shell.launcher.paletteWidth + Theme.spacingXL * 2;
            area = Qt.rect((scene.width - width) / 2, 0, width, scene.height * 0.8);
        } else if (name === "toasts") {
            const list = shell.toastList;
            const margin = Theme.spacingLarge;
            area = Qt.rect(list.x - margin, list.y + list.height - list.contentHeight - margin,
                list.width + margin * 2, list.contentHeight + margin * 2);
        } else if (name === "dictation" || name === "dictated") {
            const card = shell.dictationCard;
            const margin = Theme.spacingLarge;
            area = Qt.rect(card.x - margin * 4, 0, scene.width - card.x + margin * 4, card.y + card.height + margin);
        } else if (name === "osd") {
            const card = shell.osdCard;
            const margin = Theme.spacingLarge;
            area = Qt.rect(card.x - margin, card.y - margin, card.width + margin * 2, card.height + margin * 2);
        } else if (dropdown && dropdown.visible) {
            const margin = Theme.spacingLarge;
            const at = dropdown.mapToItem(scene, 0, 0);
            area = Qt.rect(at.x - margin, 0, dropdown.width + margin * 2, at.y + dropdown.height + margin);
        }
        scene.grabToImage(result => {
            result.saveToFile(shell.out + "/" + name + ".png");
            console.log("crop", name, Math.max(0, Math.round(area.x)), Math.round(area.y),
                Math.round(Math.min(area.width, scene.width - area.x)), Math.round(Math.min(area.height, scene.height)));
            if (shell.launcher) {
                LauncherService.shown = false;
                shell.launcher.destroy();
                shell.launcher = null;
            }
            if (shell.toasts) {
                NotificationService.activePopups = [];
                shell.toasts.destroy();
                shell.toasts = null;
                shell.toastList = null;
            }
            if (shell.dictation) {
                DictationService.reset();
                DictationService.phase = "idle";
                shell.dictation.destroy();
                shell.dictation = null;
                shell.dictationCard = null;
            }
            if (shell.osd) {
                shell.osd.destroy();
                shell.osd = null;
                shell.osdCard = null;
            }
            if (shell.gallery) {
                ThemeService.closeGallery();
                shell.gallery.destroy();
                shell.gallery = null;
            }
            shell.advance();
        });
    }

    // The first item under `item` that passes `test`.
    function find(item, test) {
        for (const child of item.children) {
            if (test(child))
                return child;
            const found = shell.find(child, test);
            if (found)
                return found;
        }
        return null;
    }

    // Long enough for the dropdown's entrance and the panel's first data.
    Timer {
        id: settle
        interval: 900
        onTriggered: shell.save(shell.shots[shell.index])
    }

    // Types into the gallery's filter once it shows, as a hand would.
    Timer {
        id: typing
        interval: 300
        onTriggered: shell.find(scene, item => "cursorPosition" in item).text = Quickshell.env("SHOT_QUERY") || ""
    }

    Timer {
        id: retry
        interval: 500
        onTriggered: shell.advance()
    }

    Timer {
        id: begin
        interval: 1500
        onTriggered: shell.start()
    }

    PanelWindow {
        implicitWidth: 1
        implicitHeight: 1
        color: "transparent"
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "speshell-preview-shot"
        anchors { left: true; top: true }
        mask: Region {}

        Item {
            width: 1
            height: 1
            clip: true

            Item {
                id: scene
                width: 1920
                height: 1080

                Rectangle {
                    anchors.fill: parent
                    color: Theme.crust
                }

                // The theme's wallpaper, whether or not Speshell draws it.
                Image {
                    readonly property string path: ThemeService.wallpaperFor(ThemeService.themeId)

                    anchors.fill: parent
                    source: path !== "" ? "file://" + path : ""
                    fillMode: Image.PreserveAspectCrop
                }
            }
        }
    }

    Binding {
        target: Theme
        property: "textScale"
        value: ConfigService.settings.appearance.textScale
    }

    Binding {
        target: Theme
        property: "paletteOverride"
        value: ThemeService.shownColors
    }

    Binding {
        target: EffectsService
        property: "effectsDir"
        value: ThemeService.activeEffectsDir
    }

    Component.onCompleted: {
        ConfigService.load();
        begin.start();
    }
}
