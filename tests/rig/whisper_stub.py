#!/usr/bin/env python3
"""Stub whisper-server for rig testing only.

Listens on --host/--port, logs requests to /out/whisper.log, and replies to
POST /inference with verbose_json. When /out/whisper_reply.json exists, serves
its object (or successive entries from a JSON array) so tests can drive exact
live settling, language remapping, and final replies. When /out/whisper_load_seconds
exists, it waits that long before it binds, as the real server loads its model first.
"""

import http.server
import json
import os
import signal
import sys
import threading
import time

LOG_PATH = "/out/whisper.log"
REPLY_PATH = "/out/whisper_reply.json"
LOAD_PATH = "/out/whisper_load_seconds"


def log(line: str) -> None:
    try:
        with open(LOG_PATH, "a", encoding="utf-8") as f:
            f.write(line + "\n")
            f.flush()
    except OSError:
        pass


def parse_multipart(content_type: str, body: bytes) -> dict[str, bytes]:
    fields: dict[str, bytes] = {}
    boundary = ""
    for part in content_type.split(";"):
        part = part.strip()
        if part.startswith("boundary="):
            boundary = part[len("boundary=") :].strip('"')
            break
    if not boundary:
        return fields
    delim = ("--" + boundary).encode()
    for chunk in body.split(delim)[1:]:
        if chunk.startswith(b"--") or not chunk:
            continue
        if chunk.startswith(b"\r\n"):
            chunk = chunk[2:]
        if chunk.endswith(b"\r\n"):
            chunk = chunk[:-2]
        sep = chunk.find(b"\r\n\r\n")
        if sep < 0:
            continue
        headers = chunk[:sep].decode("utf-8", "replace")
        data = chunk[sep + 4 :]
        for hline in headers.split("\r\n"):
            if hline.lower().startswith("content-disposition:"):
                for item in hline.split(";"):
                    item = item.strip()
                    if item.startswith("name="):
                        fields[item[5:].strip('"')] = data
    return fields


def default_reply(call_num: int) -> dict:
    if call_num == 1:
        return {
            "language": "english",
            "segments": [
                {
                    "text": " hello world",
                    "no_speech_prob": 0.02,
                    "words": [
                        {"word": " hello", "start": 0.1, "end": 0.4},
                        {"word": " world", "start": 0.5, "end": 0.9},
                    ],
                }
            ],
        }
    return {
        "language": "english",
        "segments": [
            {
                "text": " hello world from speshell",
                "no_speech_prob": 0.02,
                "words": [
                    {"word": " hello", "start": 0.1, "end": 0.4},
                    {"word": " world", "start": 0.5, "end": 0.9},
                    {"word": " from", "start": 1.0, "end": 1.3},
                    {"word": " speshell", "start": 1.4, "end": 1.9},
                ],
            }
        ],
    }


def load_reply(call_num: int) -> dict:
    if os.path.isfile(REPLY_PATH):
        with open(REPLY_PATH, encoding="utf-8") as f:
            data = json.load(f)
        if isinstance(data, list) and data:
            return data[min(call_num - 1, len(data) - 1)]
        if isinstance(data, dict):
            return data
    return default_reply(call_num)


def main() -> None:
    args = sys.argv[1:]
    model = ""
    host = "127.0.0.1"
    port = 8080
    i = 0
    while i < len(args):
        if args[i] in ("-m", "--model") and i + 1 < len(args):
            model = args[i + 1]
            i += 2
        elif args[i] == "--host" and i + 1 < len(args):
            host = args[i + 1]
            i += 2
        elif args[i] == "--port" and i + 1 < len(args):
            port = int(args[i + 1])
            i += 2
        else:
            i += 1

    if not model or not os.path.isfile(model):
        sys.stderr.write(f"whisper-server: model not found: {model}\n")
        sys.exit(1)

    lock = threading.Lock()
    calls = [0]

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, fmt: str, *a) -> None:
            pass

        def do_GET(self) -> None:
            body = b"ok"
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self) -> None:
            if self.path != "/inference":
                self.send_response(404)
                self.end_headers()
                return
            length = int(self.headers.get("Content-Length") or 0)
            raw = self.rfile.read(length)
            fields = parse_multipart(self.headers.get("Content-Type", ""), raw)
            wav_len = len(fields.get("file", b""))
            lang = fields.get("language", b"").decode("utf-8", "replace")
            prompt = fields.get("prompt", b"").decode("utf-8", "replace")
            with lock:
                calls[0] += 1
                num = calls[0]
            log(f"infer #{num} wav_bytes={wav_len} lang={lang} prompt={prompt!r}")
            reply = json.dumps(load_reply(num)).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(reply)))
            self.end_headers()
            self.wfile.write(reply)

    try:
        with open(LOAD_PATH, encoding="utf-8") as f:
            time.sleep(float(f.read().strip() or 0))
    except (OSError, ValueError):
        pass
    server = http.server.ThreadingHTTPServer((host, port), Handler)

    def handle_stop(signum, _frame) -> None:
        log(f"stop pid={os.getpid()} sig={signum}")
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, handle_stop)
    signal.signal(signal.SIGINT, handle_stop)
    log(f"start pid={os.getpid()} model={model} port={port}")
    server.serve_forever()


if __name__ == "__main__":
    main()
