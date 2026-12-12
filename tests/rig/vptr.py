#!/usr/bin/env python3
"""Minimal zwlr_virtual_pointer_v1 client for headless rig testing."""

import os
import socket
import struct
import sys
import time
import contextlib

BUTTONS = {"left": 0x110, "right": 0x111, "middle": 0x112}


def pack_str(s: str) -> bytes:
    raw = s.encode("utf-8") + b"\x00"
    pad = (4 - len(raw) % 4) % 4
    return struct.pack("<I", len(raw)) + raw + b"\x00" * pad


def msg(obj: int, op: int, payload: bytes = b"") -> bytes:
    size = 8 + len(payload)
    return struct.pack("<II", obj, (size << 16) | op) + payload


class Wayland:
    def __init__(self) -> None:
        runtime = os.environ["XDG_RUNTIME_DIR"]
        display = os.environ["WAYLAND_DISPLAY"]
        path = display if display.startswith("/") else os.path.join(runtime, display)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.buf = bytearray()
        self.next_id = 2
        self.globals: dict[str, tuple[int, int]] = {}
        self.t0 = time.monotonic()

    def alloc(self) -> int:
        oid = self.next_id
        self.next_id += 1
        return oid

    def now_ms(self) -> int:
        return int((time.monotonic() - self.t0) * 1000) & 0xFFFFFFFF

    def send(self, data: bytes) -> None:
        self.sock.sendall(data)

    def read_event(self) -> tuple[int, int, bytes]:
        while len(self.buf) < 8:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("Wayland socket closed")
            self.buf.extend(chunk)
        obj, hdr = struct.unpack_from("<II", self.buf, 0)
        size, op = hdr >> 16, hdr & 0xFFFF
        while len(self.buf) < size:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("Wayland socket closed")
            self.buf.extend(chunk)
        payload = bytes(self.buf[8:size])
        del self.buf[:size]
        return obj, op, payload

    def roundtrip(self) -> None:
        cb = self.alloc()
        self.send(msg(1, 0, struct.pack("<I", cb)))
        while True:
            obj, op, payload = self.read_event()
            if obj == 1 and op == 0:
                err_obj, code = struct.unpack_from("<II", payload, 0)
                slen = struct.unpack_from("<I", payload, 8)[0]
                text = payload[12 : 12 + slen - 1].decode("utf-8", "replace")
                raise RuntimeError(f"wl_display.error on #{err_obj} code {code}: {text}")
            if obj == self.registry and op == 0:
                name, slen = struct.unpack_from("<II", payload, 0)
                iface = payload[8 : 8 + slen - 1].decode("utf-8", "replace")
                off = 8 + ((slen + 3) & ~3)
                version = struct.unpack_from("<I", payload, off)[0]
                self.globals[iface] = (name, version)
            if obj == cb and op == 0:
                return

    def connect_pointer(self) -> int:
        self.registry = self.alloc()
        self.send(msg(1, 1, struct.pack("<I", self.registry)))
        self.roundtrip()
        if "zwlr_virtual_pointer_manager_v1" not in self.globals:
            raise RuntimeError("zwlr_virtual_pointer_manager_v1 not advertised")
        name, ver = self.globals["zwlr_virtual_pointer_manager_v1"]
        mgr = self.alloc()
        self.send(
            msg(
                self.registry,
                0,
                struct.pack("<I", name)
                + pack_str("zwlr_virtual_pointer_manager_v1")
                + struct.pack("<II", min(ver, 1), mgr),
            )
        )
        ptr = self.alloc()
        self.send(msg(mgr, 0, struct.pack("<II", 0, ptr)))
        self.roundtrip()
        return ptr


def main() -> None:
    args = sys.argv[1:]
    w, h = 1920, 1080
    if len(args) >= 2 and args[0] == "--size":
        w, h = (int(v) for v in args[1].split("x"))
        args = args[2:]

    wl = Wayland()
    ptr = wl.connect_pointer()

    def move(x: int, y: int) -> None:
        wl.send(msg(ptr, 1, struct.pack("<IIIII", wl.now_ms(), x, y, w, h)))
        wl.send(msg(ptr, 4))
        wl.roundtrip()

    def scroll(notches: int) -> None:
        # A wheel: positive notches scroll down, 15 units each, as libinput gives them.
        wl.send(msg(ptr, 5, struct.pack("<I", 0)))
        wl.send(msg(ptr, 7, struct.pack("<IIiI", wl.now_ms(), 0, notches * 15 * 256, notches & 0xFFFFFFFF)))
        wl.send(msg(ptr, 4))
        wl.roundtrip()

    def btn(name: str, pressed: bool) -> None:
        wl.send(msg(ptr, 2, struct.pack("<III", wl.now_ms(), BUTTONS[name], 1 if pressed else 0)))
        wl.send(msg(ptr, 4))
        wl.roundtrip()

    i = 0
    while i < len(args):
        cmd = args[i]
        if cmd == "move":
            move(int(args[i + 1]), int(args[i + 2]))
            i += 3
        elif cmd == "down":
            btn(args[i + 1], True)
            i += 2
        elif cmd == "up":
            btn(args[i + 1], False)
            i += 2
        elif cmd == "click":
            name = args[i + 1]
            if i + 3 < len(args) and args[i + 2].isdigit() and args[i + 3].isdigit():
                move(int(args[i + 2]), int(args[i + 3]))
                i += 4
            else:
                i += 2
            btn(name, True)
            time.sleep(0.03)
            btn(name, False)
        elif cmd == "dblclick":
            move(int(args[i + 1]), int(args[i + 2]))
            for _ in range(2):
                btn("left", True)
                time.sleep(0.02)
                btn("left", False)
                time.sleep(0.04)
            i += 3
        elif cmd == "drag":
            x1, y1, x2, y2 = int(args[i + 1]), int(args[i + 2]), int(args[i + 3]), int(args[i + 4])
            move(x1, y1)
            btn("left", True)
            for step in range(1, 9):
                move(x1 + (x2 - x1) * step // 8, y1 + (y2 - y1) * step // 8)
                time.sleep(0.015)
            btn("left", False)
            i += 5
        elif cmd == "scroll":
            scroll(int(args[i + 1]))
            i += 2
        elif cmd == "sleep":
            time.sleep(int(args[i + 1]) / 1000.0)
            i += 2
        elif cmd == "hold":
            with contextlib.suppress(KeyboardInterrupt):
                sys.stdin.read()
            i += 1
        else:
            raise SystemExit(f"unknown command: {cmd}")

    wl.send(msg(ptr, 8))
    wl.roundtrip()


if __name__ == "__main__":
    main()
