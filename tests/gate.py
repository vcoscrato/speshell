"""Fixtures for tests/gate.sh: a greetd that logs what it hears, and logind on the system bus."""

import json
import os
import signal
import socket
import struct
import sys
from pathlib import Path

import dbus
import dbus.mainloop.glib
import dbus.service
from dbusmock.mockobject import DBusMockObject
from gi.repository import GLib

PASSWORD = "abcdef"
CODE = "123"


def greetd(path, log, state):
    """Answers as greetd-ipc(7) does. Flags in `state`: `challenge` asks a visible code after the
    password; `start-fails` refuses the next start_session."""
    state = Path(state)
    server = socket.socket(socket.AF_UNIX)
    server.bind(path)
    server.listen()
    while True:
        conn, _ = server.accept()
        stage = None
        with conn, open(log, "a") as out:
            while header := conn.recv(4, socket.MSG_WAITALL):
                (length,) = struct.unpack("=I", header)
                request = json.loads(conn.recv(length, socket.MSG_WAITALL))
                out.write(json.dumps(request, ensure_ascii=False) + "\n")
                out.flush()
                kind = request["type"]
                if kind == "create_session":
                    stage = "password"
                    reply = {"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: "}
                elif kind == "post_auth_message_response" and stage == "password":
                    if request["response"] != PASSWORD:
                        stage, reply = None, {"type": "error", "error_type": "auth_error", "description": "refused"}
                    elif (state / "challenge").exists():
                        stage = "code"
                        reply = {"type": "auth_message", "auth_message_type": "visible", "auth_message": "Code:"}
                    else:
                        stage, reply = "authenticated", {"type": "success"}
                elif kind == "post_auth_message_response" and stage == "code":
                    ok = request["response"] == CODE
                    stage = "authenticated" if ok else None
                    reply = (
                        {"type": "success"}
                        if ok
                        else {"type": "error", "error_type": "auth_error", "description": "bad code"}
                    )
                elif kind == "start_session" and stage == "authenticated":
                    if (state / "start-fails").exists():
                        (state / "start-fails").unlink()
                        reply = {"type": "error", "error_type": "error", "description": "exec failed"}
                    else:
                        reply = {"type": "success"}
                elif kind == "cancel_session":
                    stage, reply = None, {"type": "success"}
                else:
                    reply = {"type": "error", "error_type": "error", "description": f"unexpected {kind}"}
                body = json.dumps(reply).encode()
                conn.sendall(struct.pack("=I", len(body)) + body)


def logind():
    """logind with session c1 of root, a 2 s sleep delay, and Suspend recording whether the
    session's LockedHint was set when it came. Like logind, it takes its name once set up."""
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SystemBus()
    manager = "org.freedesktop.login1.Manager"
    session = "/org/freedesktop/login1/session/c1"
    obj = DBusMockObject(bus, "/org/freedesktop/login1", manager, {})
    obj.AddTemplate("logind", {})
    obj.AddSession("c1", "seat0", dbus.UInt32(0), "root", True)
    obj.AddProperty(manager, "InhibitDelayMaxUSec", dbus.UInt64(2_000_000))
    obj.AddProperty(manager, "SleptLocked", dbus.Array([], signature="b"))
    record = (
        f'hint = objects["{session}"].Get("org.freedesktop.login1.Session", "LockedHint")\n'
        f'self.Set("{manager}", "SleptLocked", self.Get("{manager}", "SleptLocked") + [hint])'
    )
    for method in ("Suspend", "Hibernate"):
        obj.AddMethod(manager, method, "b", "", record)
    _name = dbus.service.BusName("org.freedesktop.login1", bus, do_not_queue=True)
    loop = GLib.MainLoop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, sig, loop.quit)
    print("logind ready", flush=True)
    loop.run()


if __name__ == "__main__":
    if sys.argv[1] == "greetd":
        greetd(*sys.argv[2:5])
    elif sys.argv[1] == "logind":
        logind()
    os._exit(0)
