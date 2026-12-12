#!/usr/bin/env python3
"""Power's outside world for the rig: python-dbusmock's upower, logind and
power-profiles-daemon on the container's system bus, and a fake Hyprland socket. Start the
shell with XDG_SESSION_ID=c1 (and HYPRLAND_INSTANCE_SIGNATURE=rig for the fake Hyprland).

    rigpower mocks                  the three mocks (logs in /out/mock-*.log)
    rigpower setup                  logind's session c1, with a lid
    rigpower laptop                 a discharging battery and two devices, on battery
    rigpower dev PATH K=V...        a device's properties (DisplayDevice, BAT0, mouse0, hp0)
    rigpower onbattery true|false
    rigpower lid true|false
    rigpower sleep true|false       logind's PrepareForSleep
    rigpower session lock|unlock    Session.Lock or Unlock, from logind
    rigpower forge PID MEMBER       a Session signal (or logind's PrepareForSleep(true)) from
                                    another connection, straight to PID
    rigpower inhibitors|hint|profile
    rigpower fail-suspend           Suspend fails from now on
    rigpower hypr                   the fake Hyprland: monitors from /out/monitors.json, other
                                    requests logged to /out/hypr.log and answered "ok"
"""

import os
import socket
import subprocess
import sys
import threading

import dbus
import dbus.lowlevel
import contextlib

UP, LOGIN = "org.freedesktop.UPower", "org.freedesktop.login1"
MOCK, PROPS = "org.freedesktop.DBus.Mock", "org.freedesktop.DBus.Properties"
MANAGER, SESSION = LOGIN + ".Manager", LOGIN + ".Session"
DEVS = "/org/freedesktop/UPower/devices/"


def bus():
    return dbus.SystemBus()


def obj(name, path):
    return bus().get_object(name, path)


def typed(k, v):
    if k in ("Type", "State", "WarningLevel"):
        return dbus.UInt32(int(v))
    if k in ("TimeToEmpty", "TimeToFull"):
        return dbus.Int64(int(v))
    if k in ("PowerSupply", "IsPresent"):
        return dbus.Boolean(v == "true")
    if k in ("Model", "IconName"):
        return dbus.String(v)
    return dbus.Double(float(v))


def dev(path, **props):
    m = dbus.Interface(obj(UP, "/org/freedesktop/UPower"), MOCK)
    d = dbus.Interface(obj(UP, DEVS + path), MOCK)
    for k, v in props.items():
        with contextlib.suppress(dbus.exceptions.DBusException):
            d.AddProperty("org.freedesktop.UPower.Device", k, typed(k, v))
    m.SetDeviceProperties(
        dbus.ObjectPath(DEVS + path), dbus.Dictionary({k: typed(k, v) for k, v in props.items()}, signature="sv")
    )


cmd, args = sys.argv[1], sys.argv[2:]
if cmd == "mocks":
    for name, tpl in (("upower", "upower"), ("logind", "logind"), ("ppd", "upower_power_profiles_daemon")):
        with open(f"/out/mock-{name}.out", "w") as out:
            subprocess.Popen(
                ["python3", "-m", "dbusmock", "--system", "--template", tpl, "-l", f"/out/mock-{name}.log"],
                stdout=out,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
elif cmd == "setup":
    lg = dbus.Interface(obj(LOGIN, "/org/freedesktop/login1"), MOCK)
    lg.AddSession("c1", "seat0", dbus.UInt32(0), "root", True)
    lg.AddProperty(MANAGER, "LidClosed", False)
elif cmd == "laptop":
    m = dbus.Interface(obj(UP, "/org/freedesktop/UPower"), MOCK)
    dev("DisplayDevice", PowerSupply="true")
    m.SetupDisplayDevice(
        dbus.UInt32(2),
        dbus.UInt32(2),
        64.0,
        64.0,
        100.0,
        12.4,
        dbus.Int64(7200),
        dbus.Int64(0),
        True,
        "",
        dbus.UInt32(1),
    )
    m.AddDischargingBattery("BAT0", "Rig Battery", 64.0, dbus.Int64(7200))
    dev("BAT0", Capacity="92")
    m.AddDischargingBattery("mouse0", "Rig Mouse", 18.0, dbus.Int64(0))
    dev("mouse0", PowerSupply="false", Type="5")
    m.AddDischargingBattery("hp0", "", 64.0, dbus.Int64(0))
    dev("hp0", PowerSupply="false", Type="17")
    dbus.Interface(obj(UP, "/org/freedesktop/UPower"), PROPS).Set(UP, "OnBattery", True)
elif cmd == "dev":
    dev(args[0], **dict(a.split("=", 1) for a in args[1:]))
elif cmd == "onbattery":
    dbus.Interface(obj(UP, "/org/freedesktop/UPower"), PROPS).Set(UP, "OnBattery", args[0] == "true")
elif cmd == "lid":
    dbus.Interface(obj(LOGIN, "/org/freedesktop/login1"), PROPS).Set(MANAGER, "LidClosed", args[0] == "true")
elif cmd == "sleep":
    dbus.Interface(obj(LOGIN, "/org/freedesktop/login1"), MOCK).EmitSignal(
        MANAGER, "PrepareForSleep", "b", [args[0] == "true"]
    )
elif cmd == "session":
    getattr(dbus.Interface(obj(LOGIN, "/org/freedesktop/login1/session/c1"), SESSION), args[0].capitalize())()
elif cmd == "forge":
    b = bus()
    d = dbus.Interface(b.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus"), "org.freedesktop.DBus")
    target = [n for n in d.ListNames() if n.startswith(":") and d.GetConnectionUnixProcessID(n) == int(args[0])]
    for t in target:
        if args[1] == "PrepareForSleep":
            msg = dbus.lowlevel.SignalMessage("/org/freedesktop/login1", MANAGER, args[1])
            msg.append(True, signature="b")
        else:
            msg = dbus.lowlevel.SignalMessage("/org/freedesktop/login1/session/c1", SESSION, args[1])
        msg.set_destination(t)
        b.send_message(msg)
    b.flush()
    print("forged to", list(map(str, target)))
elif cmd == "inhibitors":
    print([tuple(map(str, i)) for i in dbus.Interface(obj(LOGIN, "/org/freedesktop/login1"), MANAGER).ListInhibitors()])
elif cmd == "hint":
    print(bool(dbus.Interface(obj(LOGIN, "/org/freedesktop/login1/session/c1"), PROPS).Get(SESSION, "LockedHint")))
elif cmd == "profile":
    print(
        str(
            dbus.Interface(
                obj("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"), PROPS
            ).Get("org.freedesktop.UPower.PowerProfiles", "ActiveProfile")
        )
    )
elif cmd == "fail-suspend":
    dbus.Interface(obj(LOGIN, "/org/freedesktop/login1"), MOCK).AddMethod(
        MANAGER,
        "Suspend",
        "b",
        "",
        'raise dbus.exceptions.DBusException("Suspend refused by the rig", name="org.freedesktop.DBus.Error.AccessDenied")',
    )
elif cmd == "hypr":
    base = os.path.join(os.environ["XDG_RUNTIME_DIR"], "hypr", "rig")
    os.makedirs(base, exist_ok=True)
    log = open("/out/hypr.log", "a", buffering=1)  # noqa: SIM115 (the server's, for as long as it runs)

    def serve(sock):
        while True:
            c, _ = sock.accept()
            req = c.recv(65536).decode()
            if req == "j/monitors all" or req == "j/monitors":
                with open("/out/monitors.json") as f:
                    out = f.read()
            elif req.startswith("j/"):
                out = "{}" if "active" in req else "[]"
            else:
                log.write(req + "\n")
                out = "ok"
            c.sendall(out.encode())
            c.close()

    for name in (".socket.sock", ".socket2.sock"):
        p = os.path.join(base, name)
        if os.path.exists(p):
            os.remove(p)
        s = socket.socket(socket.AF_UNIX)
        s.bind(p)
        s.listen(8)
        if name == ".socket.sock":
            threading.Thread(target=serve, args=(s,), daemon=True).start()
        else:
            # Events: none; hold the connections open.
            threading.Thread(target=lambda s=s: [s.accept() for _ in iter(int, 1)], daemon=True).start()
    threading.Event().wait()
