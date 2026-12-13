#!/usr/bin/env python3
"""Stand-ins for the network part's outside world, inside the rig only: NetworkManager and
BlueZ as python-dbusmock templates on the rig's system bus, tailscaled's LocalAPI on its
socket, and /dev/rfkill as a pty that answers as the kernel does. Linked as nmcli,
secret-tool or systemd-run, it stands in for those commands (systemd-run logs what it starts to
/out/launched.log and runs it). All its data is made up.

  netrig start    everything above, with its test data; runs until stopped
  curl --unix-socket /run/tailscale/tailscaled.sock http://t/rig/login    finishes a login
  curl --unix-socket /run/tailscale/tailscaled.sock http://t/rig/deny     refuses prefs edits
"""

import ctypes
import json
import os
import pty
import socketserver
import struct
import subprocess
import sys
import threading
import time
import tty
from http.server import BaseHTTPRequestHandler

NM = "org.freedesktop.NetworkManager"
NM_PATH = "/org/freedesktop/NetworkManager"
TS_SOCKET = "/run/tailscale/tailscaled.sock"
VPN_UUID = "00000000-0000-4000-8000-00000000a001"
WG_UUID = "00000000-0000-4000-8000-00000000a002"

# NetworkManager overrides: a second connection on a device replaces the first, as in
# NetworkManager; "Rig Office" fails for want of its password until it has the right one,
# and a join with "wrong-password" fails the same way. NetworkManager answers first and fails
# the device later, as here a second on.
SETTINGS_PATH = NM_PATH + "/Settings"
REPLACE = f"""
for ac in list(objects[{NM_PATH!r}].Get({NM!r}, 'ActiveConnections')):
    if args[1] in objects[ac].Get('{NM}.Connection.Active', 'Devices'):
        self.deactivate_connection(self, ac)
"""
FAIL = (
    "__import__('gi.repository', fromlist=['GLib']).GLib.timeout_add(1000, lambda d=args[1]: objects[d].EmitSignal("
    f"'{NM}.Device', 'StateChanged', 'uuu', [dbus.UInt32(120), dbus.UInt32(30), dbus.UInt32(7)]) and False)"
)
ACTIVATE = f"""
c = objects[args[0]].settings
iface = c['connection'].get('interface-name')
if iface and iface != objects[args[1]].Get('{NM}.Device', 'Interface'):
    raise dbus.exceptions.DBusException('profile is not compatible with device (mismatching interface name)',
                                       name='{NM}.UnknownConnection')
{REPLACE}
if c['connection']['id'] == 'Rig Office' and c.get('802-11-wireless-security', {{}}).get('psk') != 'right-password':
    {FAIL}
    ret = dbus.ObjectPath('/')
else:
    ret = self.activate_connection(self, args[0], args[1], args[2])
"""
ADD_AND_ACTIVATE = f"""{REPLACE}
conn = objects[{SETTINGS_PATH!r}].SettingsAddConnection(args[0])
if args[0].get('802-11-wireless-security', {{}}).get('psk') == 'wrong-password':
    {FAIL}
    ret = (dbus.ObjectPath(conn), dbus.ObjectPath('/'))
else:
    ret = (dbus.ObjectPath(conn), self.activate_connection(self, conn, args[1], args[2]))
"""
SCAN = f"self.scans = getattr(self, 'scans', 0) + 1\nself.UpdateProperties('{NM}.Device.Wireless', {{'LastScan': dbus.Int64(self.scans)}})"


def mock(template):
    proc = subprocess.Popen([sys.executable, "-m", "dbusmock", "--system", "--template", template])
    name = {"networkmanager": NM, "bluez5": "org.bluez"}[template]
    for _ in range(100):
        if subprocess.run(["busctl", "--system", "status", name], capture_output=True, check=False).returncode == 0:
            return proc
        time.sleep(0.1)
    raise SystemExit(f"{template} did not start")


def network_manager(bus):
    import dbus

    nm = bus.get_object(NM, NM_PATH)
    m = dbus.Interface(bus.get_object(NM, "/org/freedesktop"), "org.freedesktop.DBus.Mock")
    dev = m.AddWiFiDevice("wlan0", "wlan0", 100)
    m.AddEthernetDevice("eth0", "eth0", 20)
    aps = {}
    points = [
        ("home", "Rig Home", 82, 0x100),
        ("cafe", "Rig Cafe", 61, 0),
        ("office", "Rig Office", 47, 0x100),
        ("studio", "Rig Studio", 40, 0x100),
        ("lab", "Rig Lab", 38, 0x100),
        ("guest", "Rig Guest", 22, 0),
    ]
    for i, (name, ssid, strength, security) in enumerate(points):
        aps[name] = m.AddAccessPoint(
            dev, name, ssid, f"02:00:00:00:00:{i:02x}", 2, 2412, 54000, dbus.Byte(strength), dbus.UInt32(security)
        )
    home = m.AddWiFiConnection(dev, "home", "Rig Home", "wpa-psk")
    m.AddWiFiConnection(dev, "office", "Rig Office", "wpa-psk")
    m.AddActiveConnection([dev], home, aps["home"], "home", 2)
    settings = dbus.Interface(bus.get_object(NM, SETTINGS_PATH), NM + ".Settings")
    # An old adapter's profile precedes another for the same SSID on wlan0.
    settings.AddConnection(
        {
            "connection": {"id": "Old studio", "type": "802-11-wireless", "interface-name": "wlan9"},
            "802-11-wireless": {"ssid": dbus.ByteArray(b"Rig Studio")},
            "802-11-wireless-security": {"key-mgmt": "wpa-psk"},
        }
    )
    m.AddWiFiConnection(dev, "studio", "Rig Studio", "wpa-psk")
    settings.AddConnection(
        {
            "connection": {"id": "Rig VPN", "type": "vpn", "uuid": VPN_UUID},
            "vpn": {"service-type": NM + ".openvpn", "data": {"remote": "vpn.rig.test"}},
        }
    )
    settings.AddConnection({"connection": {"id": "Rig WireGuard", "type": "wireguard", "uuid": WG_UUID}})
    mock_iface = "org.freedesktop.DBus.Mock"
    dbus.Interface(nm, mock_iface).AddMethod(NM, "ActivateConnection", "ooo", "o", ACTIVATE)
    dbus.Interface(nm, mock_iface).AddMethod(NM, "AddAndActivateConnection", "a{sa{sv}}oo", "oo", ADD_AND_ACTIVATE)
    wireless = dbus.Interface(bus.get_object(NM, dev), mock_iface)
    wireless.AddProperty(NM + ".Device.Wireless", "LastScan", dbus.Int64(0))
    wireless.AddMethod(NM + ".Device.Wireless", "RequestScan", "a{sv}", "", SCAN)


def bluez(bus):
    import dbus

    m = dbus.Interface(bus.get_object("org.bluez", "/"), "org.bluez.Mock")
    m.AddAdapter("hci0", "rig")
    devices = [
        ("01", "Rig Headphones", "audio-headphones", True),
        ("02", "Rig Keyboard", "input-keyboard", True),
        ("03", "Rig Speaker", "audio-card", False),
        ("04", "Rig Mouse", "input-mouse", False),
    ]
    for suffix, alias, icon, paired in devices:
        address = "02:00:00:00:10:" + suffix
        path = m.AddDevice("hci0", address, alias)
        obj = dbus.Interface(bus.get_object("org.bluez", path), "org.freedesktop.DBus.Mock")
        obj.UpdateProperties("org.bluez.Device1", {"Icon": icon})
        for method, on in [("Connect", True), ("Disconnect", False)]:
            obj.AddMethod(
                "org.bluez.Device1",
                method,
                "",
                "",
                f"self.UpdateProperties('org.bluez.Device1', {{'Connected': {on}}})",
            )
        if paired:
            m.PairDevice("hci0", address)
        if alias == "Rig Headphones":
            obj.AddProperties("org.bluez.Battery1", {"Percentage": dbus.Byte(73)})
        if alias == "Rig Mouse":
            obj.AddMethod(
                "org.bluez.Device1",
                "Pair",
                "",
                "",
                "raise dbus.exceptions.DBusException('Authentication Failed', name='org.bluez.Error.AuthenticationFailed')",
            )


class Tailscaled:
    """tailscaled's LocalAPI, as far as the shell asks it: the IPN bus, the prefs, a login."""

    def __init__(self):
        self.state = 2  # NeedsLogin
        self.logged_in = False
        self.deny = False
        self.watchers = []
        self.lock = threading.Lock()

    def notify(self, note):
        line = (json.dumps(note) + "\n").encode()
        with self.lock:
            for w in list(self.watchers):
                try:
                    w.write(b"%x\r\n%s\r\n" % (len(line), line))
                    w.flush()
                except OSError:
                    self.watchers.remove(w)

    def set_state(self, state):
        self.state = state
        self.notify({"State": state})

    def serve(self):
        ts = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def address_string(self):
                return "local"

            def log_message(self, fmt, *args):
                print("tailscaled:", fmt % args, flush=True)

            def reply(self, status, body=b""):
                self.send_response(status)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                if self.path.startswith("/localapi/v0/watch-ipn-bus"):
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Transfer-Encoding", "chunked")
                    self.end_headers()
                    with ts.lock:
                        ts.watchers.append(self.wfile)
                    ts.notify({"Version": "1.0-rig", "State": ts.state})
                    while self.wfile in ts.watchers:
                        time.sleep(0.2)
                elif self.path == "/rig/login":
                    ts.logged_in = True
                    ts.notify({"LoginFinished": {}})
                    ts.set_state(5)
                    threading.Timer(0.5, ts.set_state, [6]).start()
                    self.reply(200)
                elif self.path == "/rig/deny":
                    ts.deny = not ts.deny
                    self.reply(200, b"deny" if ts.deny else b"allow")
                else:
                    self.reply(404)

            def do_PATCH(self):
                body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
                if ts.deny:
                    return self.reply(403, b"prefs write access denied\n")
                self.reply(200, b"{}")
                if body.get("WantRunning") and ts.logged_in:
                    ts.set_state(5)
                    threading.Timer(0.5, ts.set_state, [6]).start()
                elif not body.get("WantRunning"):
                    ts.set_state(4 if ts.logged_in else 2)

            def do_POST(self):
                if self.path == "/localapi/v0/login-interactive":
                    self.reply(204)
                    ts.notify({"BrowseToURL": "https://login.rig.test/a/0123abcd"})
                else:
                    self.reply(404)

        os.makedirs(os.path.dirname(TS_SOCKET), exist_ok=True)
        if os.path.exists(TS_SOCKET):
            os.unlink(TS_SOCKET)
        socketserver.ThreadingUnixStreamServer.daemon_threads = True
        socketserver.ThreadingUnixStreamServer(TS_SOCKET, Handler).serve_forever()


def rfkill():
    """/dev/rfkill as a pty in raw mode: as the kernel does, each opener hears an ADD event for
    every radio (inotify tells when the shell opens it), and each CHANGE_ALL written to it
    changes every radio of its type and reports it."""
    master, slave = pty.openpty()
    tty.setraw(slave)
    if os.path.lexists("/dev/rfkill"):
        os.unlink("/dev/rfkill")
    os.symlink(os.ttyname(slave), "/dev/rfkill")
    radios = {0: [1, 0], 1: [2, 0]}  # index: [type (Wi-Fi, Bluetooth), soft]

    def announce():
        libc = ctypes.CDLL(None, use_errno=True)
        watch = libc.inotify_init()
        libc.inotify_add_watch(watch, os.ttyname(slave).encode(), 0x20)  # IN_OPEN
        while os.read(watch, 4096):
            for idx, (kind, soft) in radios.items():
                os.write(master, struct.pack("=IBBBB", idx, kind, 0, soft, 0))

    threading.Thread(target=announce, daemon=True).start()
    while True:
        idx, kind, op, soft, _ = struct.unpack("=IBBBB", os.read(master, 8))
        print(f"rfkill: written idx {idx} type {kind} op {op} soft {soft}", flush=True)
        if op != 3:
            continue
        for i, radio in radios.items():
            if kind in (0, radio[0]):
                radio[1] = soft
                os.write(master, struct.pack("=IBBBB", i, radio[0], 2, soft, 0))


def start():
    import dbus

    procs = [mock("networkmanager"), mock("bluez5")]
    bus = dbus.SystemBus()
    network_manager(bus)
    bluez(bus)
    threading.Thread(target=Tailscaled().serve, daemon=True).start()
    threading.Thread(target=rfkill, daemon=True).start()
    print("netrig: ready", flush=True)
    procs[0].wait()


def nmcli(args):
    """What vpn.sh asks of nmcli: a profile's fields, and bringing a VPN up, asking for the
    password the saved secrets don't hold ("rig-secret")."""
    import dbus

    bus = dbus.SystemBus()
    uuid = args[args.index("uuid") + 1]
    settings = dbus.Interface(bus.get_object(NM, SETTINGS_PATH), NM + ".Settings")
    path = settings.GetConnectionByUuid(uuid)
    conf = dbus.Interface(bus.get_object(NM, path), NM + ".Settings.Connection").GetSettings()
    if "-g" in args:
        field = args[args.index("-g") + 1]
        section, key = field.split(".", 1)
        value = conf.get(section, {}).get(key, "")
        print(", ".join(f"{k} = {v}" for k, v in value.items()) if isinstance(value, dict) else value)
        return 0
    if "up" in args:
        saved = ""
        if "passwd-file" in args:
            with open(args[args.index("passwd-file") + 1]) as f:
                saved = f.read()
        if conf["connection"]["type"] == "vpn" and "vpn.secrets.password:rig-secret" not in saved:
            sys.stdout.write("Password (vpn.secrets.password): ")
            sys.stdout.flush()
            if sys.stdin.readline().strip() != "rig-secret":
                print("\nError: Connection activation failed: The VPN service did not accept the password.")
                return 4
        nm = dbus.Interface(bus.get_object(NM, NM_PATH), NM)
        active = nm.ActivateConnection(path, "/", "/")
        print(f"Connection successfully activated (D-Bus active path: {active})")
        return 0
    return 2


def main():
    name = os.path.basename(sys.argv[0])
    args = sys.argv[1:]
    if name == "nmcli":
        sys.exit(nmcli(args))
    if name == "secret-tool":
        if args and args[0] == "store":
            with open("/out/secrets.log", "a") as log:
                log.write(" ".join(args[1:]) + " = " + sys.stdin.read() + "\n")
            sys.exit(0)
        sys.exit(1 if args and args[0] == "lookup" else 0)
    if name == "systemd-run":
        with open("/out/launched.log", "a") as log:
            log.write(" ".join(args) + "\n")
        # What follows "--" runs in its place, as in the scope systemd-run makes.
        if "--" in args and args[args.index("--") + 1 :]:
            command = args[args.index("--") + 1 :]
            os.execvp(command[0], command)
        sys.exit(0)
    if args == ["start"]:
        return start()
    print(__doc__)


if __name__ == "__main__":
    main()
