pragma ComponentBehavior: Bound
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Greetd
import Quickshell.Wayland
import qs.components
import qs.core
import qs.lock
import qs.themes
import "core/Shell.js" as Shell

// Speshell's login screen, greetd's greeter: greeter/hyprland.lua runs it. It wears the
// theme the user last had, which speshell-greeter-theme copies out of their home, and
// starts the session picked, remembering the user and session for next time.
ShellRoot {
    id: root

    // No reload when a file changes, as a package upgrade writes them all.
    settings.watchFiles: false

    readonly property string stateDir: "/var/lib/speshell"
    // { name, label } for each person's account.
    property var users: []
    // { id, name, command, desktop } for each Wayland session, and whether sessions.sh
    // has listed them yet.
    property var sessions: []
    property bool sessionsRead: false
    property string user: ""
    property string session: ""
    // What was picked last time, until the accounts and sessions are known.
    property var remembered: ({})
    // The user's theme: { theme, effects, colors, wallpaper }.
    property var theme: null
    readonly property string effectsDir: {
        if (!root.theme)
            return Quickshell.shellDir + "/themes/cosmos";
        const name = root.theme.effects !== undefined ? root.theme.effects : (root.theme.theme || "cosmos");
        return /^[A-Za-z0-9_-]+$/.test(name) ? Quickshell.shellDir + "/themes/" + name : "";
    }
    property string draft: ""
    // Where greetd's conversation is, as LockService's: "idle", waiting for the password;
    // "checking", at work; "prompt", PAM asked something more and waits for what's typed;
    // "starting", the session is ready and the gate plays its exit; "launching", greetd
    // starts the session.
    property string phase: "idle"
    property string prompt: ""
    property bool promptVisible: false
    // The password typed before the session started, for PAM's first question.
    property string answer: ""
    property string message: ""
    property bool messageIsError: false
    property int failures: 0

    readonly property var current: root.sessions.find(entry => entry.id === root.session) || null
    // Why no one can log in, once the accounts and the sessions are read; "" while they
    // load, or when there is someone to log in and something to start.
    readonly property string unavailable: !passwd.loaded || !root.sessionsRead ? ""
        : root.users.length === 0 ? "No account here can log in."
        : root.sessions.length === 0 ? "No Wayland session is installed."
        : ""

    function pickDefaults() {
        if (root.users.length > 0 && !root.users.some(entry => entry.name === root.user))
            root.user = (root.users.find(entry => entry.name === root.remembered.user) || root.users[0]).name;
        if (root.sessions.length > 0 && !root.current)
            root.session = (root.sessions.find(entry => entry.id === root.remembered.session)
                || root.sessions.find(entry => entry.id === "hyprland") || root.sessions[0]).id;
    }

    // Sends what's typed: the password, which starts a session, or the answer PAM waits for.
    function submit() {
        if ((root.phase !== "idle" && root.phase !== "prompt") || root.draft === "" || root.user === "" || !root.current)
            return;
        root.message = "";
        root.messageIsError = false;
        if (root.phase === "prompt") {
            Greetd.respond(root.draft);
        } else {
            root.answer = root.draft;
            Greetd.createSession(root.user);
        }
        root.draft = "";
        root.phase = "checking";
    }

    // Drops the conversation, as when another account is picked.
    function reset() {
        if (Greetd.state !== GreetdState.Inactive)
            Greetd.cancelSession();
        root.phase = "idle";
        root.answer = "";
        root.draft = "";
        root.message = "";
    }

    function fail(text) {
        root.reset();
        root.failures++;
        root.message = text;
        root.messageIsError = true;
    }

    // People's accounts: a regular uid and a shell to log in with.
    function readUsers(text) {
        root.users = String(text).split("\n").map(line => line.split(":")).filter(fields => {
            const uid = Number(fields[2]);
            return fields.length >= 7 && uid >= 1000 && uid < 60000 && !/(nologin|false)$/.test(fields[6]);
        }).map(fields => ({ name: fields[0], label: fields[4].split(",")[0].trim() || fields[0] }));
        root.pickDefaults();
    }

    // A desktop entry's Exec as arguments, by the spec's quoting: spaces split words,
    // double quotes keep one together, a backslash in them takes the next character as
    // it is, and field codes, as %f, go.
    function execArguments(value) {
        const text = String(value).replace(/\\([snrt\\])/g, (match, c) =>
            ({ s: " ", n: "\n", r: "\r", t: "\t", "\\": "\\" })[c]);
        const words = [];
        // The word being read, or null between words.
        let word = null;
        let quoted = false;
        for (let i = 0; i < text.length; i++) {
            const c = text[i];
            if (!quoted && (c === " " || c === "\t")) {
                if (word !== null)
                    words.push(word);
                word = null;
            } else if (c === "\"") {
                quoted = !quoted;
                word = word || "";
            } else if (quoted && c === "\\" && i + 1 < text.length) {
                i++;
                word += text[i];
            } else {
                word = (word || "") + c;
            }
        }
        if (word !== null)
            words.push(word);
        return words.filter(entry => !/^%[A-Za-z]$/.test(entry)).map(entry => entry.replace(/%%/g, "%"));
    }

    // `file\tpath` lines, each followed by its entry's keys.
    function readSessions(text) {
        const found = [];
        let entry = null;
        for (const line of String(text).split("\n")) {
            const file = line.match(/^file\t.*\/([^/]+)\.desktop$/);
            if (file) {
                entry = { id: file[1], name: file[1], command: [], desktop: "", hidden: false };
                found.push(entry);
                continue;
            }
            const pair = line.match(/^([A-Za-z]+)=(.*)$/);
            if (!entry || !pair)
                continue;
            if (pair[1] === "Name")
                entry.name = pair[2];
            else if (pair[1] === "Exec")
                entry.command = root.execArguments(pair[2]);
            else if (pair[1] === "DesktopNames")
                entry.desktop = pair[2].replace(/;$/, "").replace(/;/g, ":");
            else if ((pair[1] === "NoDisplay" || pair[1] === "Hidden") && pair[2] === "true")
                entry.hidden = true;
        }
        root.sessions = found.filter(entry => !entry.hidden && entry.command.length > 0);
        root.sessionsRead = true;
        root.pickDefaults();
    }

    // Once the first screen's gate has left.
    function launch() {
        if (root.phase !== "starting")
            return;
        root.phase = "launching";
        const entry = root.current;
        stateFile.setText(JSON.stringify({ user: root.user, session: root.session }));
        Greetd.launch(entry.command, [
            "XDG_SESSION_TYPE=wayland",
            "XDG_SESSION_DESKTOP=" + entry.id,
            "XDG_CURRENT_DESKTOP=" + (entry.desktop || entry.id)
        ], true);
    }

    Binding {
        target: Theme
        property: "paletteOverride"
        value: root.theme ? root.theme.colors : null
    }

    // The theme's effects from the shipped themes; bypasses ThemeService so the login
    // screen starts none of the desktop's services.
    Binding {
        target: EffectsService
        property: "effectsDir"
        value: root.effectsDir
    }

    Connections {
        target: Greetd

        function onAuthMessage(message, error, responseRequired, echoResponse) {
            if (!responseRequired) {
                // Each line PAM says this time stays, as faillock's lockout and its wait.
                if (message !== "") {
                    root.message = root.message !== "" ? root.message + "\n" + message : message;
                    root.messageIsError = root.messageIsError || error;
                }
                return;
            }
            // The password answers the first question; any other waits for the user.
            if (root.answer !== "") {
                Greetd.respond(root.answer);
                root.answer = "";
                return;
            }
            root.prompt = message.replace(/:\s*$/, "");
            root.promptVisible = echoResponse;
            root.phase = "prompt";
        }

        function onAuthFailure(message) {
            // What PAM said, as faillock's lockout, outranks greetd's "Authentication failure".
            root.fail(root.message !== "" ? root.message : message !== "" ? message : "Wrong password");
        }

        function onReadyToLaunch() { root.phase = "starting"; }

        function onError(error) {
            root.fail("Could not log in: " + error);
        }
    }

    FileView {
        id: passwd
        path: "/etc/passwd"
        onLoaded: root.readUsers(text())
    }

    FileView {
        id: stateFile

        path: root.stateDir + "/greeter/state.json"
        printErrors: false
        // Written before the greeter quits to start the session.
        blockWrites: true
        atomicWrites: true
        onLoaded: {
            try {
                root.remembered = JSON.parse(text()) || {};
            } catch (error) {
                root.remembered = {};
            }
            root.pickDefaults();
        }
    }

    FileView {
        path: root.user !== "" ? root.stateDir + "/theme/" + root.user + "/theme.json" : ""
        printErrors: false
        onLoaded: {
            try {
                root.theme = JSON.parse(text());
            } catch (error) {
                root.theme = null;
            }
        }
        onLoadFailed: root.theme = null
    }

    Process {
        running: true
        command: Shell.script("greeter/sessions.sh")
        stdout: StdioCollector {
            onStreamFinished: root.readSessions(text)
        }
    }

    Variants {
        model: Quickshell.screens

        ModalWindow {
            id: window

            required property var modelData
            // The credentials show on one screen, which has the keyboard.
            readonly property bool primary: window.modelData === HyprlandService.focusedScreen()

            targetScreen: window.modelData
            color: Theme.crust
            focusable: window.primary
            takesKeyboard: window.primary

            WlrLayershell.namespace: "speshell-greeter"

            Gate {
                anchors.fill: parent
                wallpaper: root.theme ? root.theme.wallpaper || "" : ""
                failures: root.failures
                footnote: HyprlandService.keyboardLayouts > 1 ? HyprlandService.keyboardLayout : ""
                leaving: root.phase === "starting" || root.phase === "launching"
                onDeparted: if (window.primary) root.launch()

                Item {
                    visible: window.primary
                    width: parent.width
                    height: Math.max(people.height, name.implicitHeight)

                    SelectMenu {
                        id: people
                        anchors.horizontalCenter: parent.horizontalCenter
                        visible: root.users.length > 1
                        maxWidth: parent.width
                        options: root.users.map(entry => ({ value: entry.name, label: entry.label }))
                        currentValue: root.user
                        onValueSelected: value => {
                            root.user = value;
                            root.reset();
                        }
                    }

                    Label {
                        id: name
                        visible: !people.visible
                        role: "title"
                        width: parent.width
                        horizontalAlignment: Text.AlignHCenter
                        elide: Text.ElideRight
                        text: (root.users.find(entry => entry.name === root.user) || { label: "" }).label
                    }
                }

                GatePassword {
                    visible: window.primary
                    draft: root.draft
                    phase: root.phase
                    prompt: root.prompt
                    promptVisible: root.promptVisible
                    checkingText: "Logging in…"
                    message: root.unavailable || root.message
                    messageIsError: root.unavailable !== "" || root.messageIsError
                    onDraftEdited: text => root.draft = text
                    onAccepted: root.submit()
                }

                Item {
                    visible: window.primary
                    width: parent.width
                    height: Theme.controlHeight

                    SelectMenu {
                        anchors.left: parent.left
                        anchors.verticalCenter: parent.verticalCenter
                        visible: root.sessions.length > 1
                        options: root.sessions.map(entry => ({ value: entry.id, label: entry.name }))
                        currentValue: root.session
                        onValueSelected: value => root.session = value
                    }

                    Row {
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter

                        IconButton {
                            iconName: "sleep"
                            tooltipText: "Sleep"
                            onClicked: Quickshell.execDetached(["systemctl", "suspend"])
                        }

                        IconButton {
                            iconName: "restart"
                            tooltipText: "Restart"
                            onClicked: Quickshell.execDetached(["systemctl", "reboot"])
                        }

                        IconButton {
                            iconName: "power"
                            tooltipText: "Power off"
                            onClicked: Quickshell.execDetached(["systemctl", "poweroff"])
                        }
                    }
                }
            }
        }
    }
}
