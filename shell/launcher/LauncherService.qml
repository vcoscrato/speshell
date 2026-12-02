pragma Singleton
import QtQuick
import Quickshell
import Quickshell.Io
import qs.clipboard
import qs.core
import qs.display
import qs.themes
import "AppProvider.js" as AppProvider
import "CalculatorProvider.js" as CalculatorProvider
import "BangProvider.js" as BangProvider
import "../core/Shell.js" as Shell

// The launcher's state and results: apps, open windows and apps hidden in the tray,
// the calculator, bangs, web searches, its own commands (the theme gallery,
// mirroring, applying and updating the system), and what activating each does. Launch
// counts order the apps. Results are searched only while it shows.
Singleton {
    id: root

    property bool shown: false
    property string query: ""
    property var results: []
    property var appIndex: []
    // Launches by app id, as { count }.
    property var usage: ({})
    readonly property string usagePath: ConfigService.dataDir !== ""
        ? ConfigService.dataDir + "/launcher-usage.json"
        : ""
    readonly property var launcherConfig: ConfigService.settings.launcher

    function open() {
        root.shown = true;
    }

    // Open windows and apps hidden in the tray, as buildExtraIndex() items, each above
    // its app; windows last focused first.
    function windowItems() {
        const items = WindowService.windows.map((window, order) => {
            const name = window.entry ? window.entry.name : window.appClass;
            const where = window.special ? "Scratchpad" : "Workspace " + window.workspaceName;
            return {
                id: window.entry ? window.entry.id : "window:" + window.appClass,
                title: name,
                detail: window.title,
                keywords: window.appClass,
                bonus: 1 + 1 / (order + 1),
                result: {
                    id: "window:" + window.address,
                    kind: "window",
                    title: window.title || name,
                    subtitle: window.title !== "" ? name + "  ·  " + where : where,
                    iconName: "apps",
                    iconSource: window.entry ? window.entry.icon : window.appClass,
                    badge: "WINDOW",
                    activatable: true,
                    payload: { window: window }
                }
            };
        });
        return items.concat(WindowService.hiddenApps.map(entry => ({
            id: entry.id,
            title: entry.name,
            detail: "",
            bonus: 1,
            result: {
                id: "hidden:" + entry.id,
                kind: "window",
                title: entry.name,
                subtitle: "Hidden in the tray",
                iconName: "apps",
                iconSource: entry.icon,
                badge: "WINDOW",
                activatable: true,
                payload: { entry: entry }
            }
        })));
    }

    function close() {
        root.shown = false;
    }

    function toggle() {
        root.shown = !root.shown;
    }

    function setQuery(value) {
        const next = String(value || "");
        if (root.query === next)
            return;
        root.query = next;
        root.rebuild();
    }

    function rebuildAppIndex() {
        const entries = DesktopEntries.applications && DesktopEntries.applications.values
            ? DesktopEntries.applications.values
            : [];
        root.appIndex = AppProvider.buildIndex(entries);
        root.rebuild();
    }

    function calculatorResults(calculation) {
        if (!calculation.candidate)
            return [];
        if (!calculation.ok) {
            return [{
                id: "calculator:error",
                kind: "error",
                title: "Invalid expression",
                subtitle: calculation.error,
                iconName: "alert",
                iconSource: "",
                badge: "CALC",
                activatable: false,
                payload: ({})
            }];
        }
        return [{
            id: "calculator:" + calculation.expression,
            kind: "calculator",
            title: calculation.result,
            subtitle: calculation.expression + "  ·  Enter to copy",
            iconName: "calculator",
            iconSource: "",
            badge: "CALC",
            activatable: true,
            payload: { text: calculation.result }
        }];
    }

    // The launcher's own actions that apply right now.
    function commandResults() {
        const commands = [BangProvider.commandResult("theme", "Themes", "Pick a theme, then its wallpaper", "palette",
            "wallpaper background color scheme palette appearance speshell"),
            BangProvider.commandResult("apply", "Apply system", "Bring this machine to what its modules declare", "check",
                "speshell modules packages install services dotfiles config sync pacman paru"),
            BangProvider.commandResult("update", "Update system", "Update every package, then apply your modules", "refresh",
                "speshell upgrade packages pacman paru aur")];
        // Only when there is another wallpaper to pick.
        if (ThemeService.wallpaperEnabled
                && ThemeService.wallpapers.filter(wallpaper => wallpaper.theme === ThemeService.themeId).length > 1)
            commands.push(BangProvider.commandResult("wallpaper", "Wallpapers", "Pick another wallpaper of " + ThemeService.theme.name,
                "photo", "background picture image appearance"));
        if (!HyprlandService.running || !DisplayService.canMirror)
            return commands;
        return commands.concat([DisplayService.mirrored
            ? BangProvider.commandResult("mirror", "Stop mirroring", "Extend the displays again", "display", "display monitor screen")
            : BangProvider.commandResult("mirror", "Mirror displays", "Show this display on all of them", "display", "display monitor screen")]);
    }

    function rebuild() {
        if (!root.shown)
            return;
        const trimmed = root.query.trim();
        if (trimmed.indexOf("!") === 0) {
            root.results = BangProvider.bangResults(root.query.replace(/^\s+/, ""), root.launcherConfig, root.commandResults());
            return;
        }
        if (trimmed.indexOf("?") === 0) {
            root.results = BangProvider.searchResult(trimmed, root.launcherConfig);
            return;
        }

        const calculation = CalculatorProvider.evaluate(trimmed);
        if (calculation.candidate) {
            root.results = root.calculatorResults(calculation);
            return;
        }
        const extras = root.commandResults().map(command => {
            return { id: command.id, title: command.title, keywords: command.bang + " " + command.keywords, result: command };
        });
        const apps = AppProvider.search(root.appIndex.concat(AppProvider.buildExtraIndex(
            extras.concat(root.windowItems()))), trimmed, root.usage, 100);
        root.results = apps.length === 0 && trimmed !== ""
            ? BangProvider.searchResult("?" + trimmed, root.launcherConfig)
            : apps;
    }

    // Onto the file's counts, which reading waits for the first time.
    function recordLaunch(appId) {
        if (!appId)
            return;
        const next = root.parseUsage(usageFile.text());
        next[appId] = { count: AppProvider.usageCount(next, appId) + 1 };
        root.usage = next;
        usageFile.setText(JSON.stringify(next));
    }

    function complete(result) {
        if (result && result.completion)
            root.setQuery(result.completion);
    }

    function activate(result) {
        if (!result || result.activatable === false)
            return false;
        if (result.completeOnActivate) {
            root.complete(result);
            return false;
        }
        const payload = result.payload || ({});
        if (result.kind === "app" && payload.entry) {
            root.recordLaunch(payload.appId);
            WindowService.launch(payload.entry);
            return true;
        }
        if (result.kind === "window") {
            if (payload.window)
                WorkspaceService.focusWindow(payload.window);
            else
                WindowService.show(payload.entry, false);
            return true;
        }
        if (result.kind === "calculator") {
            ClipboardService.copyText(payload.text || "");
            return true;
        }
        if (result.kind === "command" && payload.command === "mirror") {
            DisplayService.toggleMirror();
            return true;
        }
        if (result.kind === "command" && payload.command === "theme") {
            ThemeService.openGallery();
            return true;
        }
        // In a terminal, which stays for the result: `speshell system` asks as pacman and sudo do.
        if (result.kind === "command" && (payload.command === "apply" || payload.command === "update")) {
            const engine = Shell.localPath(Qt.resolvedUrl("../system/speshell-system"));
            Quickshell.execDetached(Shell.appCommand("speshell-system", Shell.terminalCommand([engine, payload.command, "--hold"])));
            return true;
        }
        if (result.kind === "command" && payload.command === "wallpaper") {
            ThemeService.openGallery("wallpapers");
            return true;
        }
        if (result.kind === "web" && payload.url) {
            WindowService.open(payload.url);
            return true;
        }
        return false;
    }

    function emptyMessage() {
        const trimmed = root.query.trim();
        if (trimmed.indexOf("?") === 0)
            return "Type a web search after ?";
        if (trimmed.indexOf("!") === 0)
            return "No matching commands";
        return "No applications found";
    }

    function parseUsage(text) {
        try {
            const parsed = JSON.parse(text || "{}");
            return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : ({});
        } catch (usageError) {
            return ({});
        }
    }

    FileView {
        id: usageFile
        path: root.usagePath
        blockLoading: true
        blockWrites: true
        atomicWrites: true
        printErrors: false
        onLoaded: root.usage = root.parseUsage(usageFile.text())
    }

    Component.onCompleted: root.rebuildAppIndex()

    onUsageChanged: root.rebuild()
    // Searched again for each opening, from the state of things now. Window titles aren't
    // followed as they change, so they are read again too.
    onShownChanged: {
        if (!root.shown)
            return;
        WorkspaceService.refresh();
        root.rebuild();
    }

    Connections {
        target: WindowService
        function onWindowsChanged() { root.rebuild(); }
        function onHiddenAppsChanged() { root.rebuild(); }
    }

    Connections {
        target: ThemeService
        function onWallpapersChanged() { root.rebuild(); }
        function onThemeIdChanged() { root.rebuild(); }
        function onThemesChanged() { root.rebuild(); }
    }

    Connections {
        target: DesktopEntries
        function onApplicationsChanged() { root.rebuildAppIndex(); }
    }

    Connections {
        target: DesktopEntries.applications
        function onValuesChanged() { root.rebuildAppIndex(); }
    }

    Connections {
        target: ConfigService
        function onSettingsChanged() { root.rebuild(); }
    }
}
