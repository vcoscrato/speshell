#!/usr/bin/env python3
"""A test StatusNotifierItem + com.canonical.dbusmenu app for the rig.

    sni NAME [--pixmap | --icon-dir | --themed ICON | --fallback] [--only-menu] [--by-path]

--themed names ICON alone, for the shell to find in the desktop's icon theme.

Logs every Activate, SecondaryActivate, ContextMenu, Scroll, AboutToShow, and
menu Event to stdout. SIGUSR1 toggles Status between Active and NeedsAttention
and emits NewStatus + NewTitle.
"""

import os
import signal
import struct
import sys
import zlib

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

WATCHER = "org.kde.StatusNotifierWatcher"
SNI = "org.kde.StatusNotifierItem"
MENU = "com.canonical.dbusmenu"
PROPS = "org.freedesktop.DBus.Properties"


def argb_circle(size: int, rgb: tuple[int, int, int]) -> bytes:
    """Big-endian ARGB32 filled disc."""
    out = bytearray(size * size * 4)
    c = (size - 1) / 2.0
    r2 = (size * 0.42) ** 2
    idx = 0
    for y in range(size):
        for x in range(size):
            d2 = (x - c) ** 2 + (y - c) ** 2
            if d2 <= r2:
                out[idx : idx + 4] = bytes([255, rgb[0], rgb[1], rgb[2]])
            idx += 4
    return bytes(out)


def png_square(size: int, rgb: tuple[int, int, int]) -> bytes:
    """Small RGB PNG bytes, for dbusmenu icon-data or custom IconThemePath."""
    rows = bytearray()
    for _ in range(size):
        rows.append(0)
        rows.extend(bytes(rgb) * size)

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(rows)))
        + chunk(b"IEND", b"")
    )


def make_pixmap_array(size: int, rgb: tuple[int, int, int]):
    data = dbus.Array([dbus.Byte(b) for b in argb_circle(size, rgb)], signature="y")
    return dbus.Array([dbus.Struct((dbus.Int32(size), dbus.Int32(size), data), signature="iiay")], signature="(iiay)")


class Menu(dbus.service.Object):
    def __init__(self, bus: dbus.Bus, name: str) -> None:
        super().__init__(bus, "/MenuBar")
        self.name = name
        self.muted = False
        self.presence = 11  # 11=Online, 12=Away, 13=Busy
        self.rev = 1
        self.icon_png = dbus.Array([dbus.Byte(b) for b in png_square(16, (90, 180, 240))], signature="y")

    def log(self, msg: str) -> None:
        print(f"{self.name}: menu {msg}", flush=True)

    def item(self, item_id: int, props: dict, children=None):
        p = dbus.Dictionary(props, signature="sv")
        kids = dbus.Array(children or [], signature="v")
        return dbus.Struct((dbus.Int32(item_id), p, kids), signature="ia{sv}av")

    def children_of(self, parent_id: int):
        if parent_id == 0:
            return [
                self.item(1, {"label": "_Show Window", "enabled": True, "icon-data": self.icon_png}),
                self.item(
                    2,
                    {
                        "label": "_Mute",
                        "enabled": True,
                        "toggle-type": "checkmark",
                        "toggle-state": dbus.Int32(1 if self.muted else 0),
                    },
                ),
                self.item(3, {"type": "separator"}),
                self.item(4, {"label": "_Status", "enabled": True, "children-display": "submenu"}),
                self.item(5, {"label": "Unavailable Action", "enabled": False}),
                self.item(6, {"label": "Hidden Action", "visible": False}),
                self.item(7, {"type": "separator"}),
                self.item(8, {"label": "_Quit", "enabled": True}),
            ]
        if parent_id == 4:
            return [
                self.item(
                    11,
                    {
                        "label": "_Online",
                        "enabled": True,
                        "toggle-type": "radio",
                        "toggle-state": dbus.Int32(1 if self.presence == 11 else 0),
                    },
                ),
                self.item(
                    12,
                    {
                        "label": "_Away",
                        "enabled": True,
                        "toggle-type": "radio",
                        "toggle-state": dbus.Int32(1 if self.presence == 12 else 0),
                    },
                ),
                self.item(
                    13,
                    {
                        "label": "_Busy",
                        "enabled": True,
                        "toggle-type": "radio",
                        "toggle-state": dbus.Int32(1 if self.presence == 13 else 0),
                    },
                ),
            ]
        return []

    @dbus.service.method(MENU, in_signature="i", out_signature="b")
    def AboutToShow(self, item_id: int):
        self.log(f"AboutToShow {item_id}")
        return False

    @dbus.service.method(MENU, in_signature="iias", out_signature="u(ia{sv}av)")
    def GetLayout(self, parent_id: int, recursion_depth: int, prop_names):
        self.log(f"GetLayout {parent_id} depth={recursion_depth}")
        kids = self.children_of(parent_id)
        return dbus.UInt32(self.rev), self.item(parent_id, {"children-display": "submenu"}, kids)

    @dbus.service.method(MENU, in_signature="isvu")
    def Event(self, item_id: int, event_id: str, data, timestamp: int):
        self.log(f"Event id={item_id} event={event_id}")
        if item_id == 2 and event_id == "clicked":
            self.muted = not self.muted
            self.rev += 1
            self.ItemsPropertiesUpdated(
                dbus.Array(
                    [
                        (
                            dbus.Int32(2),
                            dbus.Dictionary({"toggle-state": dbus.Int32(1 if self.muted else 0)}, signature="sv"),
                        )
                    ],
                    signature="(ia{sv})",
                ),
                dbus.Array([], signature="(ias)"),
            )
        elif item_id in (11, 12, 13) and event_id == "clicked":
            self.presence = item_id
            self.rev += 1
            self.LayoutUpdated(dbus.UInt32(self.rev), dbus.Int32(4))

    @dbus.service.signal(MENU, signature="ui")
    def LayoutUpdated(self, revision, parent):
        pass

    @dbus.service.signal(MENU, signature="a(ia{sv})a(ias)")
    def ItemsPropertiesUpdated(self, updated, removed):
        pass


class TrayApp(dbus.service.Object):
    def __init__(self, bus: dbus.Bus, name: str, mode: str, only_menu: bool, by_path: bool, themed: str = "") -> None:
        self.bus = bus
        self.name = name
        self.only_menu = only_menu
        self.status = "Active"
        self.title = f"{name.title()} App"
        self.icon_name = ""
        self.icon_theme_path = ""
        self.pixmap = dbus.Array([], signature="(iiay)")
        self.attn_pixmap = make_pixmap_array(32, (250, 90, 60))

        if mode == "pixmap":
            self.pixmap = make_pixmap_array(32, (90, 190, 120))
        elif mode == "icon-dir":
            d = f"/tmp/sni-icons-{name}"
            os.makedirs(d, exist_ok=True)
            with open(os.path.join(d, f"{name}-tray.png"), "wb") as f:
                f.write(png_square(32, (230, 160, 40)))
            self.icon_theme_path = d
            self.icon_name = f"{name}-tray"
        elif mode == "themed":
            self.icon_name = themed

        if by_path:
            self.bus_name = None
            obj_path = f"/org/ayatana/NotificationItem/{name}"
            reg_arg = obj_path
        else:
            well_known = f"org.kde.StatusNotifierItem-{os.getpid()}-{name}"
            self.bus_name = dbus.service.BusName(well_known, bus)
            obj_path = "/StatusNotifierItem"
            reg_arg = well_known

        super().__init__(bus, obj_path)
        self.menu = Menu(bus, name)

        watcher = bus.get_object(WATCHER, "/StatusNotifierWatcher")
        dbus.Interface(watcher, WATCHER).RegisterStatusNotifierItem(reg_arg)
        self.log(f"registered ({reg_arg})")

    def log(self, msg: str) -> None:
        print(f"{self.name}: {msg}", flush=True)

    def all_props(self) -> dict:
        return {
            "Category": "ApplicationStatus",
            "Id": f"{self.name}_status_icon_1",
            "Title": self.title,
            "Status": self.status,
            "IconName": self.icon_name,
            "IconThemePath": self.icon_theme_path,
            "IconPixmap": self.pixmap,
            "AttentionIconName": "",
            "AttentionIconPixmap": self.attn_pixmap,
            "ToolTip": dbus.Struct(
                ("", dbus.Array([], signature="(iiay)"), f"{self.title} Tooltip", ""),
                signature="sa(iiay)ss",
            ),
            "ItemIsMenu": dbus.Boolean(self.only_menu),
            "Menu": dbus.ObjectPath("/MenuBar"),
        }

    @dbus.service.method(PROPS, in_signature="ss", out_signature="v")
    def Get(self, iface: str, prop: str):
        return self.all_props()[prop]

    @dbus.service.method(PROPS, in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface: str):
        return dbus.Dictionary(self.all_props(), signature="sv")

    @dbus.service.method(SNI, in_signature="ii")
    def Activate(self, x: int, y: int) -> None:
        self.log(f"Activate {x} {y}")

    @dbus.service.method(SNI, in_signature="ii")
    def SecondaryActivate(self, x: int, y: int) -> None:
        self.log(f"SecondaryActivate {x} {y}")

    @dbus.service.method(SNI, in_signature="ii")
    def ContextMenu(self, x: int, y: int) -> None:
        self.log(f"ContextMenu {x} {y}")

    @dbus.service.method(SNI, in_signature="is")
    def Scroll(self, delta: int, orientation: str) -> None:
        self.log(f"Scroll {delta} {orientation}")

    @dbus.service.signal(SNI, signature="s")
    def NewStatus(self, status: str) -> None:
        pass

    @dbus.service.signal(SNI)
    def NewTitle(self) -> None:
        pass

    def toggle_attention(self) -> bool:
        self.status = "NeedsAttention" if self.status == "Active" else "Active"
        self.title = f"{self.name.title()} ({self.status})"
        self.NewStatus(self.status)
        self.NewTitle()
        self.log(f"status -> {self.status}")
        return False


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    name = sys.argv[1]
    args = sys.argv[2:]
    flags = set(args)
    themed = args[args.index("--themed") + 1] if "--themed" in args[:-1] else ""
    mode = (
        "icon-dir"
        if "--icon-dir" in flags
        else ("themed" if themed else ("fallback" if "--fallback" in flags else "pixmap"))
    )
    only_menu = "--only-menu" in flags
    by_path = "--by-path" in flags

    DBusGMainLoop(set_as_default=True)
    app = TrayApp(dbus.SessionBus(), name, mode, only_menu, by_path, themed)
    signal.signal(signal.SIGUSR1, lambda *_: GLib.idle_add(app.toggle_attention))
    GLib.MainLoop().run()


if __name__ == "__main__":
    main()
