#!/usr/bin/env python3
"""A Wayland proxy for the night light's test: sway's headless outputs have no gamma, so it
answers wlr-gamma-control's get_gamma_control with failed. Between a client and sway, this
answers gamma_size 256 instead, logs each gamma control's requests, and saves the ramps each
set_gamma sends (the fd's table) to /out/gamma-N.bin.

    gammaspy                        listens on $XDG_RUNTIME_DIR/wayland-spy; run the client
                                    with WAYLAND_DISPLAY=wayland-spy
"""

import array
import os
import socket
import struct
import threading

RUNTIME = os.environ["XDG_RUNTIME_DIR"]
REAL = os.path.join(RUNTIME, os.environ["WAYLAND_DISPLAY"])
SPY = os.path.join(RUNTIME, "wayland-spy")
log = open("/out/gammaspy.log", "a", buffering=1)  # noqa: SIM115
saved = [0]


def recv(sock):
    fds = array.array("i")
    data, anc, _, _ = sock.recvmsg(65536, socket.CMSG_SPACE(28 * fds.itemsize))
    for level, kind, raw in anc:
        if level == socket.SOL_SOCKET and kind == socket.SCM_RIGHTS:
            fds.frombytes(raw[: len(raw) - len(raw) % fds.itemsize])
    return data, list(fds)


def string(payload, at):
    n = min(struct.unpack_from("<I", payload, at)[0], len(payload) - at - 4)
    return payload[at + 4 : at + 4 + n - 1].decode(errors="replace"), at + 4 + (n + 3) // 4 * 4


def serve(client):
    server = socket.socket(socket.AF_UNIX)
    server.connect(REAL)
    state = {"registries": set(), "managers": set(), "controls": {}}

    def requests(msg):
        obj, word = struct.unpack_from("<II", msg)
        op, payload = word & 0xFFFF, msg[8:]
        if obj == 1 and op == 1:
            state["registries"].add(struct.unpack_from("<I", payload)[0])
        elif obj in state["registries"] and op == 0 and len(payload) >= 16:
            interface, at = string(payload, 4)
            if interface == "zwlr_gamma_control_manager_v1":
                state["managers"].add(struct.unpack_from("<I", payload, at + 4)[0])
        elif obj in state["managers"] and op == 0:
            control, output = struct.unpack_from("<II", payload)
            state["controls"][control] = output
            log.write(f"get_gamma_control {control} output={output}\n")
        elif obj in state["controls"]:
            log.write(f"{'set_gamma' if op == 0 else 'destroy'} {obj}\n")
            if op == 1:
                state["controls"].pop(obj)

    def events(msg):
        obj, word = struct.unpack_from("<II", msg)
        if obj in state["controls"] and word & 0xFFFF == 1:
            log.write(f"failed {obj}, answered gamma_size 256\n")
            return struct.pack("<III", obj, 12 << 16, 256)
        return msg

    def pump(src, dst, handle):
        # Bytes of a message not yet whole, and fds waiting for bytes to go with: a stream
        # socket drops ancillary data sent with none.
        pending, held = b"", []
        while True:
            try:
                data, fds = recv(src)
            except OSError:
                data, fds = b"", []
            if not data:
                dst.close()
                return
            for fd in fds:
                if "speshell-gamma" in os.readlink(f"/proc/self/fd/{fd}"):
                    table = os.pread(fd, 1 << 20, 0)
                    with open(f"/out/gamma-{saved[0]}.bin", "wb") as f:
                        f.write(table)
                    log.write(f"ramps saved to /out/gamma-{saved[0]}.bin, {len(table)} bytes\n")
                    saved[0] += 1
            pending += data
            out = b""
            while len(pending) >= 8:
                size = struct.unpack_from("<I", pending, 4)[0] >> 16
                if len(pending) < size:
                    break
                msg, pending = pending[:size], pending[size:]
                out += handle(msg) or msg
            held += fds
            if out:
                anc = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", held))] if held else []
                dst.sendmsg([out], anc)
                for fd in held:
                    os.close(fd)
                held = []

    threading.Thread(target=pump, args=(client, server, requests), daemon=True).start()
    threading.Thread(target=pump, args=(server, client, events), daemon=True).start()


if os.path.exists(SPY):
    os.remove(SPY)
listener = socket.socket(socket.AF_UNIX)
listener.bind(SPY)
listener.listen(8)
while True:
    serve(listener.accept()[0])
