"""Clicks at a point of the first screen, through a virtual pointer: headless Sway has no other."""

import os
import socket
import struct
import sys
import time

REGISTRY, DONE, MANAGER, POINTER = 2, 3, 4, 5
WIDTH, HEIGHT = 1920, 1080
wayland = socket.socket(socket.AF_UNIX)
wayland.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))


def ask(target, request, *numbers, body=b""):
    body = body or struct.pack(f"<{len(numbers)}I", *numbers)
    wayland.sendall(struct.pack("<IHH", target, request, 8 + len(body)) + body)


def now():
    return int(time.monotonic() * 1000) & 0xFFFFFFFF


def find(interface):
    """Lists the globals until the sync after them is done, for the number of one."""
    ask(1, 1, REGISTRY)
    ask(1, 0, DONE)
    unread, found = b"", None
    while True:
        unread += wayland.recv(65536)
        while len(unread) >= 8 and len(unread) >= (size := struct.unpack_from("<HH", unread, 4)[1]):
            target, body, unread = struct.unpack_from("<I", unread)[0], unread[8:size], unread[size:]
            if target == DONE:
                return found
            if target == REGISTRY and interface in body:
                found = struct.unpack_from("<I", body)[0]


name = b"zwlr_virtual_pointer_manager_v1"
length = len(name) + 1
bind = struct.pack("<II", find(name), length) + name.ljust(length + -length % 4, b"\0") + struct.pack("<II", 1, MANAGER)
ask(REGISTRY, 0, body=bind)
ask(MANAGER, 0, 0, POINTER)
# The clients follow the pointer the seat now has.
time.sleep(0.5)
x, y = map(int, sys.argv[1:])
for near in (1, 0):
    ask(POINTER, 1, now(), x, y - near, WIDTH, HEIGHT)
    ask(POINTER, 4)
    time.sleep(0.1)
for pressed in (1, 0):
    ask(POINTER, 2, now(), 0x110, pressed)
    ask(POINTER, 4)
    time.sleep(0.1)
