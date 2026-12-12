#!/usr/bin/env python3
"""A test MPRIS player for the rig: a few tracks with covers, controls that print what they
were asked, and Seeked as players send it.

    mpris NAME [paused]     org.mpris.MediaPlayer2.NAME, playing unless paused
"""

import struct
import sys
import time
import zlib

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

ROOT = "org.mpris.MediaPlayer2"
PLAYER = "org.mpris.MediaPlayer2.Player"
PROPS = "org.freedesktop.DBus.Properties"


def cover(path: str, width: int, height: int, a: tuple, b: tuple) -> str:
    """A diagonal gradient from colour a to b, as a PNG."""
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            t = (x / width + y / height) / 2
            rows.extend(int(a[k] + (b[k] - a[k]) * t) for k in range(3))

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)))
        f.write(chunk(b"IDAT", zlib.compress(bytes(rows))) + chunk(b"IEND", b""))
    return path


class Player(dbus.service.Object):
    def __init__(self, bus: dbus.Bus, name: str, playing: bool) -> None:
        self.bus_name = dbus.service.BusName(f"{ROOT}.{name}", bus)
        super().__init__(bus, "/org/mpris/MediaPlayer2")
        self.name = name
        self.tracks = [
            {
                "title": "Test Tone in A",
                "artist": ["Rig Ensemble"],
                "album": "Null Sinks",
                "length": 214_000_000,
                "art": cover(f"/tmp/{name}-square.png", 320, 320, (40, 90, 160), (230, 150, 60)),
            },
            {
                "title": "A Considerably Longer Track Title That Wraps Onto Two Lines",
                "artist": ["Somebody", "Else"],
                "album": "",
                "length": 3_725_000_000,
                "art": cover(f"/tmp/{name}-wide.png", 480, 270, (20, 120, 90), (200, 220, 120)),
            },
            {"title": "No Cover", "artist": [], "album": "Bare", "length": 0, "art": ""},
        ]
        self.index = 0
        self.status = "Playing" if playing else "Paused"
        self.position = 0
        self.since = time.monotonic()

    def log(self, what: str) -> None:
        print(f"{self.name}: {what}", flush=True)

    def now(self) -> int:
        length = self.tracks[self.index]["length"] or 1 << 62
        moved = int((time.monotonic() - self.since) * 1e6) if self.status == "Playing" else 0
        return min(self.position + moved, length)

    def metadata(self) -> dbus.Dictionary:
        t = self.tracks[self.index]
        md = {
            "mpris:trackid": dbus.ObjectPath(f"/rig/track/{self.index}"),
            "xesam:title": t["title"],
            "xesam:artist": dbus.Array(t["artist"], signature="s"),
            "xesam:album": t["album"],
        }
        if t["length"]:
            md["mpris:length"] = dbus.Int64(t["length"])
        if t["art"]:
            md["mpris:artUrl"] = "file://" + t["art"]
        return dbus.Dictionary(md, signature="sv")

    def player_props(self) -> dict:
        return {
            "PlaybackStatus": self.status,
            "LoopStatus": "None",
            "Rate": 1.0,
            "Shuffle": False,
            "Metadata": self.metadata(),
            "Volume": 1.0,
            "Position": dbus.Int64(self.now()),
            "MinimumRate": 1.0,
            "MaximumRate": 1.0,
            "CanGoNext": self.index < len(self.tracks) - 1,
            "CanGoPrevious": self.index > 0,
            "CanPlay": True,
            "CanPause": True,
            "CanSeek": self.tracks[self.index]["length"] > 0,
            "CanControl": True,
        }

    def root_props(self) -> dict:
        return {
            "Identity": self.name.title(),
            "CanQuit": False,
            "CanRaise": False,
            "HasTrackList": False,
            "SupportedUriSchemes": dbus.Array([], signature="s"),
            "SupportedMimeTypes": dbus.Array([], signature="s"),
        }

    @dbus.service.method(PROPS, in_signature="ss", out_signature="v")
    def Get(self, iface: str, prop: str):
        return self.GetAll(iface)[prop]

    @dbus.service.method(PROPS, in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface: str):
        return self.player_props() if iface == PLAYER else self.root_props()

    @dbus.service.method(PROPS, in_signature="ssv")
    def Set(self, iface: str, prop: str, value) -> None:
        pass

    @dbus.service.signal(PROPS, signature="sa{sv}as")
    def PropertiesChanged(self, iface, changed, invalidated) -> None:
        pass

    @dbus.service.signal(PLAYER, signature="x")
    def Seeked(self, position) -> None:
        pass

    def changed(self, *names: str) -> None:
        props = self.player_props()
        self.PropertiesChanged(PLAYER, {n: props[n] for n in names}, dbus.Array([], signature="s"))

    def set_status(self, status: str) -> None:
        self.position, self.since, self.status = self.now(), time.monotonic(), status
        self.changed("PlaybackStatus")

    def go(self, index: int) -> None:
        if 0 <= index < len(self.tracks):
            self.index, self.position, self.since = index, 0, time.monotonic()
            self.changed("Metadata", "CanGoNext", "CanGoPrevious", "CanSeek")

    def seek_to(self, position: int) -> None:
        length = self.tracks[self.index]["length"]
        self.position, self.since = max(0, min(position, length)), time.monotonic()
        self.Seeked(dbus.Int64(self.position))

    @dbus.service.method(PLAYER)
    def PlayPause(self) -> None:
        self.log("PlayPause")
        self.set_status("Paused" if self.status == "Playing" else "Playing")

    @dbus.service.method(PLAYER)
    def Play(self) -> None:
        self.log("Play")
        self.set_status("Playing")

    @dbus.service.method(PLAYER)
    def Pause(self) -> None:
        self.log("Pause")
        self.set_status("Paused")

    @dbus.service.method(PLAYER)
    def Stop(self) -> None:
        self.log("Stop")
        self.set_status("Stopped")

    @dbus.service.method(PLAYER)
    def Next(self) -> None:
        self.log("Next")
        self.go(self.index + 1)

    @dbus.service.method(PLAYER)
    def Previous(self) -> None:
        self.log("Previous")
        self.go(self.index - 1)

    @dbus.service.method(PLAYER, in_signature="x")
    def Seek(self, offset: int) -> None:
        self.log(f"Seek {offset}")
        self.seek_to(self.now() + offset)

    @dbus.service.method(PLAYER, in_signature="ox")
    def SetPosition(self, track: str, position: int) -> None:
        self.log(f"SetPosition {track} {position}")
        if track == f"/rig/track/{self.index}":
            self.seek_to(position)


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    DBusGMainLoop(set_as_default=True)
    player = Player(dbus.SessionBus(), sys.argv[1], "paused" not in sys.argv[2:])
    player.log("ready")
    GLib.MainLoop().run()


if __name__ == "__main__":
    main()
