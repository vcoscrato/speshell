"""Supply just the session services used by the headless smoke test."""

import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from dbusmock import DBusMockObject, SpawnedMock
from gi.repository import GLib

DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()


def tray(name):
    watcher = "org.kde.StatusNotifierWatcher"
    path = f"/org/ayatana/NotificationItem/{name}" if name == "First" else "/StatusNotifierItem"
    service = f"org.kde.StatusNotifierItem-{name}"
    item = DBusMockObject(
        dbus.service.BusName(service, bus), path, "org.kde.StatusNotifierItem", {"Id": name, "Status": "Active"}
    )
    proxy = dbus.Interface(bus.get_object(watcher, "/StatusNotifierWatcher"), watcher)
    proxy.RegisterStatusNotifierItem(path if name == "First" else service)
    return item


if len(sys.argv) > 1:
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
