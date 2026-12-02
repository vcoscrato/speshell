pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import qs.power
import "Config.js" as Config
import "Shell.js" as Shell

// config.ini: loads and validates it (Config.js), seeding it from config.example.ini
// on the first run, follows edits made outside Speshell, and writes the panels'
// changes. Read the settings in force from `settings`.
Singleton {
    id: root

    // "loading" until the first load ends, then "valid" or "invalid", kept through the
    // loads that follow until one finds the file fixed: a save that is still wrong leaves
    // the error window as it was, behind the editor.
    property string status: "loading"
    // The settings in force, by section as Config.js builds them: the config.ini last
    // read valid, or the defaults before one is. Read settings here; it never goes null.
    property var settings: Config.defaults()
    property var errors: []
    property string configPath: ""
    property string configDir: ""
    property string dataDir: ""
    // What the last open, copy, or save of config.ini says, as { text, tone }: tone
    // "neutral" with no text, "success", or "error".
    property var feedback: ({ text: "", tone: "neutral" })
    // config.ini's text as last read or written.
    property string sourceText: ""
    readonly property bool valid: root.status === "valid"
    readonly property bool invalid: root.status === "invalid"
    readonly property bool loading: root.status === "loading"
    readonly property string errorReport: root.buildErrorReport()

    function load() {
        loader.request();
    }

    function setFeedback(text, tone) {
        root.feedback = { text: text, tone: tone };
    }

    function clearFeedback() {
        if (root.feedback.text !== "")
            root.setFeedback("", "neutral");
    }

    function fail(message) {
        root.setFeedback(message, "error");
    }

    // config.sh's output: the config and data directories, a line each, then config.ini.
    // Only failing to make the directories leaves them out.
    function finishLoad(output, exitCode, errorText) {
        const lines = output.split("\n");
        if (lines.length >= 3) {
            root.configDir = lines[0];
            root.dataDir = lines[1];
            root.configPath = root.configDir + "/config.ini";
        }
        if (exitCode !== 0) {
            root.errors = [{ path: root.configPath || "$", line: 0,
                message: errorText.trim() || "Could not read the configuration file." }];
            root.status = "invalid";
            return;
        }
        const text = lines.slice(2).join("\n");
        const result = Config.parseAndValidate(text);
        if (!result.ok) {
            root.errors = result.errors;
            root.status = "invalid";
            return;
        }
        root.errors = [];
        root.sourceText = text;
        root.settings = result.config;
        root.status = "valid";
    }

    // Sets `key` in [section] and writes config.ini, keeping the rest of the file;
    // `settings` follows once it is written, before this returns. False when config.ini
    // is invalid or the value is.
    function setProperty(section, key, value) {
        if (!root.valid)
            return false;
        // Onto the file on disk, so edits made outside Speshell are kept.
        let base = root.readConfigFile();
        if (base.trim() === "")
            base = root.sourceText;
        const text = Config.setIniProperty(base, section, key, value);
        const parsed = Config.parseAndValidate(text);
        if (!parsed.ok) {
            root.fail("Could not apply setting: " + (parsed.errors[0] ? parsed.errors[0].message : "invalid configuration"));
            return false;
        }
        if (text === base)
            return true;
        root.clearFeedback();
        configFile.setText(text);
        return true;
    }

    function readConfigFile() {
        if (root.configPath === "")
            return "";
        configFile.reload();
        configFile.waitForJob();
        return configFile.text();
    }

    function applyExternalChange() {
        if (root.loading)
            return;
        if (root.invalid) {
            root.load();
            return;
        }
        const text = root.readConfigFile();
        if (text === root.sourceText || text.trim() === "")
            return;
        const parsed = Config.parseAndValidate(text);
        if (!parsed.ok) {
            root.fail("config.ini has errors, so the previous settings stay active. "
                + root.diagnosticText(parsed.errors[0]));
            return;
        }
        root.sourceText = text;
        root.settings = parsed.config;
        root.clearFeedback();
        console.info("[Speshell] Applied config.ini changes.");
    }

    function diagnosticText(diagnostic) {
        let location = "";
        if (diagnostic.line > 0)
            location = "line " + diagnostic.line;
        else if (diagnostic.path && diagnostic.path !== "$")
            location = diagnostic.path;
        return (location !== "" ? location + ": " : "") + String(diagnostic.message || "Invalid configuration.");
    }

    function buildErrorReport() {
        if (!root.invalid || root.errors.length === 0)
            return "";
        return [
            "Speshell configuration error",
            "Version: " + PowerService.appVersion,
            "File: " + (root.configPath || "~/.config/speshell/config.ini"),
            ""
        ].concat(root.errors.map((error, i) => (i + 1) + ". " + root.diagnosticText(error))).join("\n");
    }

    function openConfig() {
        if (openConfigProc.running)
            return;
        const configHome = Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config");
        root.clearFeedback();
        openConfigProc.command = Shell.appCommand("editor",
            Shell.editFileCommand(root.configPath !== "" ? root.configPath : configHome + "/speshell/config.ini"));
        openConfigProc.running = true;
    }

    function copyErrorReport() {
        if (copyReportProc.running || root.errorReport === "")
            return;
        root.clearFeedback();
        copyReportProc.input = root.errorReport;
        copyReportProc.running = true;
    }

    // A load asked for during one runs again after it, which may have read the file
    // before the change.
    QueuedProcess {
        id: loader
        command: Shell.script("core/config.sh", [Shell.localPath(Qt.resolvedUrl("../config.example.ini"))])
        stdout: StdioCollector { id: loaderOutput }
        stderr: StdioCollector { id: loaderErrors }
        onStarted: root.clearFeedback()
        onExited: exitCode => root.finishLoad(loaderOutput.text, exitCode, loaderErrors.text)
    }

    FileView {
        id: configFile
        path: root.configPath
        blockLoading: true
        // Written at once, so writes never overlap and `settings` follows before
        // setProperty() returns.
        blockWrites: true
        atomicWrites: true
        printErrors: false
        watchChanges: true
        onFileChanged: root.applyExternalChange()
        onSaved: {
            root.sourceText = configFile.text();
            root.settings = Config.parseAndValidate(root.sourceText).config;
        }
        onSaveFailed: root.fail("Could not save settings to config.ini.")
    }

    Process {
        id: openConfigProc
        onExited: exitCode => {
            if (exitCode !== 0)
                root.fail("Could not open the configuration file.");
        }
    }

    // Through ClipboardService's script, so a missing wl-copy fails rather than never starting.
    QueuedProcess {
        id: copyReportProc
        command: Shell.script("clipboard/clipboard.sh", ["text"])
        onExited: exitCode => root.setFeedback(exitCode === 0
            ? "Error report copied." : "Could not copy the report; select the text manually.",
            exitCode === 0 ? "success" : "error")
    }
}
