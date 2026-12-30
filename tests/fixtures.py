"""Supply just the session services used by the headless smoke test."""

import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from dbusmock import DBusMockObject, SpawnedMock
from dbusmock.mockobject import objects
from gi.repository import GLib
from PIL import Image

DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()


def player():
    """A player with a cover, a length and buttons to skip."""
    Image.new("RGB", (64, 64), "teal").save("/tmp/cover.png")
    metadata = {
        "mpris:trackid": dbus.ObjectPath("/track/1"),
        "xesam:title": "Moonlight Sonata",
        "xesam:artist": dbus.Array(["Ludwig van Beethoven"], signature="s"),
        "mpris:length": dbus.Int64(361_000_000),
        "mpris:artUrl": "file:///tmp/cover.png",
    }
    able = {f"Can{what}": True for what in ("GoNext", "GoPrevious", "Seek", "Play", "Pause", "Control")}
    return DBusMockObject(
        dbus.service.BusName("org.mpris.MediaPlayer2.Player", bus),
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2.Player",
        {"PlaybackStatus": "Playing", "Metadata": dbus.Dictionary(metadata, signature="sv")}
        | {"Position": dbus.Int64(142_000_000), "Rate": 1.0}
        | able,
    )


def tray(name, **more):
    watcher = "org.kde.StatusNotifierWatcher"
    path = f"/org/ayatana/NotificationItem/{name}" if name == "First" else "/StatusNotifierItem"
    service = f"org.kde.StatusNotifierItem-{name}"
    item = DBusMockObject(
        dbus.service.BusName(service, bus), path, "org.kde.StatusNotifierItem", {"Id": name, "Status": "Active"} | more
    )
    proxy = dbus.Interface(bus.get_object(watcher, "/StatusNotifierWatcher"), watcher)
    proxy.RegisterStatusNotifierItem(path if name == "First" else service)
    return item


def layout(parent):
    """A tray menu whose first entry has a menu of its own."""

    def entry(number, label, entries=()):
        properties = {"label": label} | ({"children-display": "submenu"} if entries else {})
        parts = (dbus.Int32(number), dbus.Dictionary(properties, signature="sv"), dbus.Array(entries, signature="v"))
        return dbus.Struct(parts, signature="ia{sv}av")

    status = entry(1, "Status", [entry(2, "Away"), entry(3, "Busy"), entry(4, "Offline")])
    return dbus.UInt32(1), status if parent == 1 else entry(0, "", [status, entry(5, "Quit")])


def tray_with_menu():
    item = tray("Menu", Menu=dbus.ObjectPath("/StatusNotifierItem"))
    item.layout = layout
    menu = "com.canonical.dbusmenu"
    item.AddMethod(menu, "GetLayout", "iias", "u(ia{sv}av)", "ret = self.layout(args[0])")
    item.AddMethod(menu, "AboutToShow", "i", "b", "ret = False")
    item.AddMethod(menu, "Event", "isvu", "", "")
    return item


def plug(udisks):
    """Plugs in a USB stick that is mounted right away. Turned off, it is gone."""
    name = "org.freedesktop.UDisks2"
    stick, part = f"{udisks.path}/drives/Stick", f"{udisks.path}/block_devices/sda1"
    size = dbus.UInt64(62_109_253_632)
    folder = dbus.Array([dbus.ByteArray(b"/out\0")], signature="ay")

    def turn_off(*_):
        assert not objects[part].props[f"{name}.Filesystem"]["MountPoints"]
        for path in (part, stick):
            udisks.object_manager_emit_removed(path)
            udisks.RemoveObject(path)

    about = {"Model": "Stick", "ConnectionBus": "usb", "CanPowerOff": True, "Size": size}
    udisks.AddObject(stick, f"{name}.Drive", about, [("PowerOff", "a{sv}", "", turn_off)])
    block = {"Drive": dbus.ObjectPath(stick), "IdUsage": "filesystem", "IdLabel": "HOLIDAY", "Size": size}
    udisks.AddObject(part, f"{name}.Block", block, [])
    objects[part].AddProperty(f"{name}.Filesystem", "MountPoints", folder)
    unmounted = f"self.UpdateProperties('{name}.Filesystem', {{'MountPoints': dbus.Array([], signature='ay')}})"
    objects[part].AddMethod(f"{name}.Filesystem", "Unmount", "a{sv}", "", unmounted)
    for path in (stick, part):
        udisks.object_manager_emit_added(path)


def drives():
    name = dbus.service.BusName("org.freedesktop.UDisks2", dbus.SystemBus())
    udisks = DBusMockObject(name, "/org/freedesktop/UDisks2", "org.freedesktop.UDisks2", {}, is_object_manager=True)
    GLib.timeout_add(500, plug, udisks)
    return udisks


if sys.argv[1:] == ["Menu"]:
    item = tray_with_menu()
elif sys.argv[1:] == ["Drive"]:
    udisks = drives()
elif sys.argv[1:] == ["Player"]:
    music = player()
elif len(sys.argv) > 1:
    item = tray(sys.argv[1])
else:
    bluez = SpawnedMock.spawn_with_template("bluez5", stdout=None, stderr=None)
    bluez.obj.AddAdapter("hci0", "Test", dbus_interface="org.bluez.Mock")
    player = "org.mpris.MediaPlayer2.Player"
    music = DBusMockObject(
        dbus.service.BusName("org.mpris.MediaPlayer2.Music", bus),
        "/org/mpris/MediaPlayer2",
        player,
        {"PlaybackStatus": "Playing", "Metadata": dbus.Dictionary({"xesam:title": "Test Tone"}, signature="sv")},
    )
    music.AddMethod(
        player,
        "PlayPause",
        "",
        "",
        f"state = 'Paused' if self.Get('{player}', 'PlaybackStatus') == 'Playing' else 'Playing'\n"
        f"self.UpdateProperties('{player}', {{'PlaybackStatus': state}})",
    )

GLib.MainLoop().run()
