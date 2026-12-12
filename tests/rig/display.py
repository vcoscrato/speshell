#!/usr/bin/env python3
"""Display's outside world for the rig: a fake backlight and keyboard LEDs (rig.sh start with
RIG_ARGS mounting two empty directories over /sys/class/backlight and /sys/class/leds, and
--cap-add NET_ADMIN for the uevents), logind's SetBrightness on the mock session c1 writing
them, and a fake Hyprland that applies monitor rules. Start rigpower mocks and setup first.

    rigdisplay sys                  rig_backlight (max 1000, at 600) and rig::kbd_backlight (max 3, at 1)
    rigdisplay logind               Session.SetBrightness writes the files; a backlight's write
                                    sends its change uevent, as the kernel does
    rigdisplay key PERCENT          the backlight changed from outside: written, and its uevent
    rigdisplay kbd LEVEL            the keyboard's LEDs changed from outside (no uevent)
    rigdisplay hypr lua|legacy      the fake Hyprland: displays from /out/monitors.json, changed by
                                    /eval hl.monitor() or /keyword monitor (logged in /out/hypr.log);
                                    a request holding a line of /out/refuse is refused; other
                                    queries from /out/NAME.json (workspaces.json) when there
    rigdisplay event TEXT           a line on Hyprland's event socket, as monitoraddedv2>>2,X,Y
    rigdisplay plug NAME|unplug NAME  a display comes or goes, with its event
    rigdisplay state                the fake Hyprland's displays
"""

import json
import os
import re
import socket
import sys
import threading

import dbus

BL, KBD = "/sys/class/backlight/rig_backlight", "/sys/class/leds/rig::kbd_backlight"
CTL = "/run/rig/hypr-ctl.sock"

# A backlight's change uevent, as the kernel sends it on group 1, for devpath.
UEVENT = """
import socket
if devpath:
    fields = ["change@" + devpath, "ACTION=change", "DEVPATH=" + devpath, "SUBSYSTEM=backlight", "SOURCE=sysfs"]
    s = socket.socket(socket.AF_NETLINK, socket.SOCK_DGRAM, 15)
    s.bind((0, 0))
    s.sendto("".join(f + chr(0) for f in fields).encode(), (0, 1))
    s.close()
"""


def write(path, value):
    with open(path, "w") as f:
        f.write(f"{value}\n")


def uevent(devpath):
    exec(UEVENT, {"devpath": devpath})


def ctl(text):
    s = socket.socket(socket.AF_UNIX)
    s.connect(CTL)
    s.sendall(text.encode())
    print(s.recv(65536).decode())
    s.close()


cmd, args = sys.argv[1], sys.argv[2:]
if cmd == "sys":
    os.makedirs(BL, exist_ok=True)
    os.makedirs(KBD, exist_ok=True)
    for path, values in (
        (BL, {"max_brightness": 1000, "brightness": 600, "actual_brightness": 600, "type": "raw"}),
        (KBD, {"max_brightness": 3, "brightness": 1}),
    ):
        for k, v in values.items():
            write(f"{path}/{k}", v)
elif cmd == "logind":
    session = dbus.Interface(
        dbus.SystemBus().get_object("org.freedesktop.login1", "/org/freedesktop/login1/session/c1"),
        "org.freedesktop.DBus.Mock",
    )
    session.AddMethod(
        "org.freedesktop.login1.Session",
        "SetBrightness",
        "ssu",
        "",
        """
path = "/sys/class/%s/%s/" % (args[0], args[1])
for name in ("brightness", "actual_brightness") if args[0] == "backlight" else ("brightness",):
    open(path + name, "w").write("%d\\n" % args[2])
devpath = "/class/backlight/" + args[1] if args[0] == "backlight" else ""
"""
        + UEVENT,
    )
elif cmd == "key":
    raw = round(int(args[0]) * 10)
    write(f"{BL}/brightness", raw)
    write(f"{BL}/actual_brightness", raw)
    uevent("/class/backlight/rig_backlight")
elif cmd == "kbd":
    write(f"{KBD}/brightness", args[0])
elif cmd in ("event", "plug", "unplug", "state"):
    ctl(" ".join([cmd] + args))
elif cmd == "hypr":
    lua = args[0] == "lua"
    base = os.path.join(os.environ["XDG_RUNTIME_DIR"], "hypr", "rig")
    os.makedirs(base, exist_ok=True)
    log = open("/out/hypr.log", "a", buffering=1)  # noqa: SIM115
    with open("/out/monitors.json") as f:
        monitors = json.load(f)
    unplugged = {}
    listeners = []
    lock = threading.Lock()

    def emit(line):
        for c in list(listeners):
            try:
                c.sendall((line + "\n").encode())
            except OSError:
                listeners.remove(c)

    def find(name):
        return next((m for m in monitors if m["name"] == name), None)

    def apply(name, mode=None, position=None, scale=None, transform=None, mirror=None, disabled=False):
        m = find(name)
        if m is None:
            return f"error: no output {name}"
        was = m["disabled"]
        m["disabled"] = disabled
        if not disabled:
            if mode and mode != "preferred":
                size, rate = mode.split("@")
                w, h = size.split("x")
                m["width"], m["height"], m["refreshRate"] = int(w), int(h), float(rate)
            if position:
                x, y = position.split("x")
                m["x"], m["y"] = int(x), int(y)
            if scale is not None:
                m["scale"] = float(scale)
            if transform is not None:
                m["transform"] = int(transform)
            other = find(mirror) if mirror else None
            m["mirrorOf"] = str(other["id"]) if other else "none"
        if was != disabled:
            emit(
                f"monitorremovedv2>>{m['id']},{name},{m['description']}"
                if disabled
                else f"monitoraddedv2>>{m['id']},{name},{m['description']}"
            )
        return "ok"

    def handle(req):
        if req in ("j/monitors all", "j/monitors"):
            shown = monitors if req.endswith("all") else [m for m in monitors if not m["disabled"]]
            return json.dumps(shown)
        if req == "j/status":
            return json.dumps({"configProvider": "lua" if lua else "hyprlang"})
        if req.startswith("j/"):
            # Any other query from /out/NAME.json when the test wrote one (workspaces.json, say).
            path = f"/out/{req[2:].split()[0]}.json"
            if os.path.exists(path):
                with open(path) as f:
                    return f.read()
            return "{}" if "active" in req else "[]"
        log.write(req + "\n")
        if os.path.exists("/out/refuse"):
            with open("/out/refuse") as f:
                if any(line and line in req for line in f.read().splitlines()):
                    return "error: refused by the rig"
        if req.startswith("/eval hl.monitor(") and lua:
            fields = dict(re.findall(r'(\w+) = ("(?:[^"\\]|\\.)*"|[\w.]+)', req))
            value = {k: json.loads(v) if v.startswith('"') else v for k, v in fields.items()}
            return apply(
                value["output"],
                value.get("mode"),
                value.get("position"),
                value.get("scale"),
                value.get("transform"),
                value.get("mirror"),
                value.get("disabled") == "true",
            )
        if req.startswith("/keyword monitor ") and not lua:
            parts = req.split(" ", 2)[2].split(",")
            if parts[1] == "disable":
                return apply(parts[0], disabled=True)
            extra = dict(zip(parts[4::2], parts[5::2], strict=False))
            return apply(parts[0], parts[1], parts[2], parts[3], extra.get("transform", 0), extra.get("mirror"))
        if req.startswith(("/eval", "/keyword")):
            return "error: not under this config"
        return "ok"

    def serve(sock):
        while True:
            c, _ = sock.accept()
            req = c.recv(65536).decode()
            with lock:
                out = handle(req)
            c.sendall(out.encode())
            c.close()

    def control(sock):
        while True:
            c, _ = sock.accept()
            word, _, rest = c.recv(65536).decode().partition(" ")
            with lock:
                if word == "event":
                    emit(rest)
                elif word == "unplug" and find(rest):
                    m = find(rest)
                    monitors.remove(m)
                    unplugged[rest] = m
                    emit(f"monitorremovedv2>>{m['id']},{rest},{m['description']}")
                elif word == "plug" and rest in unplugged:
                    m = unplugged.pop(rest)
                    monitors.append(m)
                    emit(f"monitoraddedv2>>{m['id']},{rest},{m['description']}")
                c.sendall(json.dumps(monitors).encode())
            c.close()

    socks = {}
    for name in (".socket.sock", ".socket2.sock", CTL):
        p = name if name.startswith("/") else os.path.join(base, name)
        if os.path.exists(p):
            os.remove(p)
        socks[name] = socket.socket(socket.AF_UNIX)
        socks[name].bind(p)
        socks[name].listen(8)
    threading.Thread(target=serve, args=(socks[".socket.sock"],), daemon=True).start()
    threading.Thread(target=control, args=(socks[CTL],), daemon=True).start()
    while True:
        c, _ = socks[".socket2.sock"].accept()
        listeners.append(c)
