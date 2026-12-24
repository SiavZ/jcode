# Purpose: Run one live TUI under a PTY and talk to its debug channels.
# Invariants: The PTY is drained until the client is closed.
# Outbound module/file tree:
# scripts/expand_edit_client.py
# ├── external: dataclasses [runtime]
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: pty [runtime]
# ├── external: select [runtime]
# ├── external: signal [runtime]
# ├── external: socket [runtime]
# ├── external: subprocess [runtime]
# ├── external: threading [runtime]
# └── external: time [runtime]
"""Run one live jcode TUI under a PTY and talk to its debug channels."""

from __future__ import annotations

import json
import os
import pty
import select
import signal
import socket
import subprocess
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path


# ──────────────────────────────────────────────────────────────────────────────
# debug socket helpers (line-delimited JSON over a unix socket)
# ──────────────────────────────────────────────────────────────────────────────
def _recv_debug_response(sock: socket.socket, timeout: float) -> dict:
    sock.settimeout(timeout)
    buf = b""
    while True:
        chunk = sock.recv(65536)
        if not chunk:
            break
        buf += chunk
        while b"\n" in buf:
            line, buf = buf.split(b"\n", 1)
            line = line.strip()
            if not line:
                continue
            resp = json.loads(line.decode())
            if resp.get("type") in ("ack", "pong"):
                continue
            return resp
    raise RuntimeError("debug socket closed without a response")


def dbg(debug_sock: Path, command: str, session_id: str | None = None,
        timeout: float = 30.0) -> dict:
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(str(debug_sock))
    try:
        req = {"type": "debug_command", "id": 1, "command": command}
        if session_id:
            req["session_id"] = session_id
        s.sendall((json.dumps(req) + "\n").encode())
        return _recv_debug_response(s, timeout)
    finally:
        s.close()


def dbg_output(debug_sock: Path, command: str, session_id: str | None = None,
               timeout: float = 30.0) -> str:
    resp = dbg(debug_sock, command, session_id=session_id, timeout=timeout)
    if resp.get("type") == "error":
        raise RuntimeError(f"debug error for {command!r}: {resp.get('message')}")
    if resp.get("ok") is False:
        raise RuntimeError(f"command {command!r} failed: {resp.get('output')}")
    return resp.get("output", "")


def wait_for_socket(path: Path, timeout_s: float = 25.0) -> None:
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        if path.exists():
            try:
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                s.settimeout(0.2)
                s.connect(str(path))
                s.close()
                return
            except OSError:
                pass
        time.sleep(0.02)
    raise RuntimeError(f"socket not ready: {path}")


# ──────────────────────────────────────────────────────────────────────────────
# A PTY-driven jcode client. This is the real live-render input path; bytes
# written to master_fd are decoded by crossterm exactly as a terminal would.
# ──────────────────────────────────────────────────────────────────────────────
_TERM_REPLIES = [
    (b"\x1b[6n", b"\x1b[1;1R"),
    (b"\x1b[c", b"\x1b[?62;c"),
    (b"\x1b]10;?\x1b\\", b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
    (b"\x1b]11;?\x1b\\", b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
    (b"\x1b]10;?\x07", b"\x1b]10;rgb:ffff/ffff/ffff\x07"),
    (b"\x1b]11;?\x07", b"\x1b]11;rgb:0000/0000/0000\x07"),
    (b"\x1b[14t", b"\x1b[4;600;800t"),
    (b"\x1b[16t", b"\x1b[6;16;8t"),
    (b"\x1b[18t", b"\x1b[8;24;80t"),
    (b"\x1b[?1016$p", b"\x1b[?1016;1$y"),
    (b"\x1b[?2027$p", b"\x1b[?2027;1$y"),
    (b"\x1b[?2031$p", b"\x1b[?2031;1$y"),
    (b"\x1b[?1004$p", b"\x1b[?1004;1$y"),
    (b"\x1b[?2004$p", b"\x1b[?2004;1$y"),
    (b"\x1b[?2026$p", b"\x1b[?2026;1$y"),
    # kitty keyboard protocol query: report DISAMBIGUATE|REPORT_EVENT_TYPES active
    (b"\x1b[?u", b"\x1b[?3u"),
]


@dataclass
class LiveClient:
    name: str
    proc: subprocess.Popen
    master_fd: int
    stop: threading.Event = field(default_factory=threading.Event)
    thread: threading.Thread | None = None
    total_bytes: int = 0

    def _pump(self) -> None:
        buffer = b""
        while not self.stop.is_set():
            try:
                rlist, _, _ = select.select([self.master_fd], [], [], 0.1)
            except (OSError, ValueError):
                break
            if not rlist:
                if self.proc.poll() is not None:
                    break
                continue
            try:
                chunk = os.read(self.master_fd, 65536)
            except (BlockingIOError, OSError):
                continue
            if not chunk:
                break
            self.total_bytes += len(chunk)
            buffer = (buffer + chunk)[-8192:]
            changed = True
            while changed:
                changed = False
                for query, response in _TERM_REPLIES:
                    if query in buffer:
                        try:
                            os.write(self.master_fd, response)
                        except OSError:
                            pass
                        buffer = buffer.replace(query, b"")
                        changed = True

    def start_pump(self) -> None:
        self.thread = threading.Thread(target=self._pump, daemon=True)
        self.thread.start()

    def alive(self) -> bool:
        return self.proc.poll() is None

    def send_bytes(self, data: bytes) -> None:
        os.write(self.master_fd, data)

    def shutdown(self) -> None:
        self.stop.set()
        if self.thread:
            self.thread.join(timeout=1.0)
        try:
            os.killpg(self.proc.pid, signal.SIGTERM)
        except (ProcessLookupError, PermissionError):
            pass
        try:
            self.proc.wait(timeout=2.0)
        except Exception:
            try:
                os.killpg(self.proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        try:
            os.close(self.master_fd)
        except OSError:
            pass


def launch_client(binary: str, env: dict, session_id: str, name: str,
                  debug_cmd: Path, debug_resp: Path) -> LiveClient:
    master_fd, slave_fd = pty.openpty()
    cenv = dict(env)
    # Route this client's file-based debug channel to per-client paths so we can
    # talk to *this* live TUI directly (fixture setup + state readback + the
    # synthetic-key positive control).
    cenv["JCODE_DEBUG_CMD_PATH"] = str(debug_cmd)
    cenv["JCODE_DEBUG_RESPONSE_PATH"] = str(debug_resp)
    proc = subprocess.Popen(
        [
            binary,
            "--no-update",
            "--no-selfdev",
            "--socket", env["JCODE_SOCKET"],
            "--resume", session_id,
        ],
        stdin=slave_fd, stdout=slave_fd, stderr=slave_fd,
        env=cenv, preexec_fn=os.setsid,
    )
    os.close(slave_fd)
    os.set_blocking(master_fd, False)
    client = LiveClient(name=name, proc=proc, master_fd=master_fd)
    client.start_pump()
    return client


# ──────────────────────────────────────────────────────────────────────────────
# per-client file-based debug channel (talks to the live TUI, not the server)
# ──────────────────────────────────────────────────────────────────────────────
def client_cmd(debug_cmd: Path, debug_resp: Path, command: str,
               timeout_s: float = 6.0) -> str:
    """Send a command to a live TUI client via its file debug channel."""
    try:
        debug_resp.unlink()
    except FileNotFoundError:
        pass
    debug_cmd.write_text(command)
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        if debug_resp.exists():
            # small settle so the write completes
            time.sleep(0.02)
            return debug_resp.read_text()
        time.sleep(0.02)
    raise RuntimeError(f"client did not answer debug command {command!r} in {timeout_s}s")
