.pragma library

// The local path of a file:// URL.
function localPath(url) {
    return decodeURIComponent(String(url).replace(/^file:\/\//, ""));
}

// A file:// URL for a local path, encoding characters like '#', '?', and '%'.
function fileUrl(path) {
    return path ? "file://" + String(path).split("/").map(encodeURIComponent).join("/") : "";
}

// Where Speshell is: the folder of shell.qml.
function appDir() {
    return localPath(Qt.resolvedUrl("..")).replace(/\/$/, "");
}

// Runs `argv` so the kernel sends it SIGTERM if Speshell dies unexpectedly.
function pdeathsig(argv) {
    return ["setpriv", "--pdeathsig", "TERM", "--"].concat(argv || []);
}

// The command that runs the script at `path` in Speshell, a feature's own (as
// "network/vpn.sh"), with `args`.
function script(path, args) {
    return [appDir() + "/" + path].concat(args || []);
}

// The command that runs `argv` in the user's terminal emulator; it exits 127 when
// there is none.
function terminalCommand(argv) {
    return script("core/terminal.sh", argv);
}

// The command that runs `argv` as an app of its own, in a systemd scope named for
// `name` (its desktop entry, or what it opens). As Speshell's child it would land in
// speshell.service, where systemd counts it as Speshell.
function appCommand(name, argv) {
    const unit = "app-speshell-" + String(name || "app").replace(/[^A-Za-z0-9_.:]/g, "_") + "-"
        + Date.now().toString(36) + Math.floor(Math.random() * 46656).toString(36);
    return ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--unit=" + unit, "--"].concat(argv);
}

// The command that opens `path` in $VISUAL or $EDITOR inside a terminal, or in the
// desktop's default application without an editor or terminal.
function editFileCommand(path) {
    return script("core/terminal.sh", ["--edit", String(path || "")]);
}
