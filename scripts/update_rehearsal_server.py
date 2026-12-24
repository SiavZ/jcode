# Purpose: Serve the fake release with the failures that the rehearsal asks for.
# Invariants: A scenario changes only the responses it names.
# Outbound module/file tree:
# scripts/update_rehearsal_server.py
# ├── external: argparse [runtime]
# ├── external: http [runtime]
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# ├── external: socket [runtime]
# ├── external: threading [runtime]
# ├── external: time [runtime]
# └── scripts/update_rehearsal_payload.py
"""Serve the fake release, with the failures the rehearsal asks for."""

from __future__ import annotations

import argparse
import http.server
import json
import socket
import threading
import time
from pathlib import Path

from update_rehearsal_payload import MIB


class Scenario:
    def __init__(self, args: argparse.Namespace, tarball: Path, checksum: str, stem: str, new_version: str):
        self.args = args
        self.tarball = tarball
        self.size = tarball.stat().st_size
        self.checksum = checksum
        self.stem = stem
        self.new_version = new_version
        self.dropped = False
        self.lock = threading.Lock()
        self.base_url = ""

    def release_json(self) -> bytes:
        asset_name = f"{self.stem}.tar.gz"
        return json.dumps(
            {
                "tag_name": f"v{self.new_version}",
                "name": f"v{self.new_version} (rehearsal)",
                "html_url": "https://example.invalid/rehearsal",
                "published_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "target_commitish": "main",
                "assets": [
                    {"name": asset_name, "browser_download_url": f"{self.base_url}/{asset_name}", "size": self.size},
                    {"name": "SHA256SUMS", "browser_download_url": f"{self.base_url}/SHA256SUMS", "size": 0},
                ],
            }
        ).encode()

    def sums(self) -> bytes:
        digest = "0" * 64 if self.args.bad_checksum else self.checksum
        return f"{digest}  {self.stem}.tar.gz\n".encode()


def make_handler(sc: Scenario):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt, *a):  # keep the TUI terminal clean
            with open(sc.args.server_log, "a") as f:
                f.write(f"{time.strftime('%H:%M:%S')} {self.address_string()} {fmt % a}\n")

        def send_bytes(self, body: bytes, ctype: str = "application/json") -> None:
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):  # noqa: N802
            if self.path == "/release.json":
                if sc.args.check_delay:
                    time.sleep(sc.args.check_delay)
                return self.send_bytes(sc.release_json())
            if self.path == "/SHA256SUMS":
                return self.send_bytes(sc.sums(), "text/plain")
            if self.path == f"/{sc.stem}.tar.gz":
                return self.serve_asset()
            self.send_error(404)

        def serve_asset(self):
            start = 0
            rng = self.headers.get("Range")
            if rng and rng.startswith("bytes="):
                start = int(rng[6:].split("-")[0] or 0)
            if start >= sc.size:
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{sc.size}")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            remaining = sc.size - start
            if start:
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{sc.size - 1}/{sc.size}")
            else:
                self.send_response(200)
            self.send_header("Content-Type", "application/gzip")
            self.send_header("Content-Length", str(remaining))
            self.send_header("Accept-Ranges", "bytes")
            self.end_headers()

            rate = sc.args.rate * MIB if sc.args.rate > 0 else 0
            drop_at = None
            with sc.lock:
                if sc.args.drop_at is not None and not sc.dropped:
                    drop_at = int(sc.size * sc.args.drop_at / 100)
            chunk = 256 * 1024
            sent_total = start
            began = time.monotonic()
            sent_here = 0
            with open(sc.tarball, "rb") as f:
                f.seek(start)
                while True:
                    data = f.read(chunk)
                    if not data:
                        break
                    if drop_at is not None and sent_total + len(data) >= drop_at:
                        with sc.lock:
                            sc.dropped = True
                        self.log_message("dropping connection at %d bytes (simulated)", sent_total)
                        if sc.args.drop_stall:
                            time.sleep(sc.args.drop_stall)
                        self.close_connection = True
                        try:
                            self.connection.shutdown(socket.SHUT_RDWR)
                        except OSError:
                            pass
                        return
                    try:
                        self.wfile.write(data)
                    except (BrokenPipeError, ConnectionResetError):
                        return
                    sent_total += len(data)
                    sent_here += len(data)
                    if rate:
                        ahead = sent_here / rate - (time.monotonic() - began)
                        if ahead > 0:
                            time.sleep(ahead)

    return Handler
