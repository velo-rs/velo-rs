#!/usr/bin/env python3
"""Plays GitHub for the emulator: the newest release, with the two redirections of the real one, the second to an address of 950
characters. It hangs up in the middle of a file as often as BREAKS says.

usage: tools/fake_github.py FOLDER [PORT]

FOLDER has the files of the release and `version.txt`; both may change while this runs. Without that one there is no release yet. Each request is written to
FOLDER/asked.txt."""
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

if len(sys.argv) < 2:
    sys.exit(__doc__)
FOLDER, PORT = Path(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 8099
TICKET = "ticket=" + "x" * 900
BREAKS = [3]


class Answer(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def go(self, status, headers, body=b"", cut=None):
        self.send_response(status)
        for k, v in headers.items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body[:cut])
        if cut is not None:
            self.close_connection = True

    def do_GET(self):
        with open(FOLDER / "asked.txt", "a") as f:
            f.write(f"{self.path[:80]} {len(self.path)} {self.headers.get('Range', '')}\n")
        about = FOLDER / "version.txt"
        if not about.exists():
            return self.go(404, {}, b"Not Found")
        version = about.read_text().strip()
        here = f"http://{self.headers['Host']}"
        *way, name = self.path.split("/")
        way = "/".join(way)
        if way == "/releases/latest/download":
            return self.go(302, {"Location": f"{here}/releases/download/v{version}/{name}"})
        file = FOLDER / name.split("?")[0]
        if way == f"/releases/download/v{version}" and file.is_file():
            return self.go(302, {"Location": f"{here}/files/{name}?{TICKET}"})
        if way != "/files" or not name.endswith("?" + TICKET) or not file.is_file():
            return self.go(404, {}, b"Not Found")
        d = file.read_bytes()
        at = int(self.headers.get("Range", "bytes=0-")[6:].split("-")[0])
        cut = None
        if len(d) - at > 1_000_000 and BREAKS[0]:
            BREAKS[0] -= 1
            cut = 300_000
        self.go(206, {"Content-Range": f"bytes {at}-{len(d) - 1}/{len(d)}", "ETag": '"1"'}, d[at:], cut)

    def log_message(self, *a):
        pass


ThreadingHTTPServer(("0.0.0.0", PORT), Answer).serve_forever()
