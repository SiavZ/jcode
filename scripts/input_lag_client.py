# Purpose: Drive a live TUI under a PTY and record when it repaints.
# Invariants: The reader thread keeps the PTY drained while a measurement runs.
# Outbound module/file tree:
# scripts/input_lag_client.py
# ├── external: dataclasses [runtime]
# ├── external: fcntl [runtime]
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: pty [runtime]
# ├── external: select [runtime]
# ├── external: signal [runtime]
# ├── external: socket [runtime]
# ├── external: struct [runtime]
# ├── external: subprocess [runtime]
# ├── external: termios [runtime]
# ├── external: threading [runtime]
# └── external: time [runtime]
"""Drive a live jcode TUI under a PTY and record when it repaints."""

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
import fcntl
import struct
import termios
from dataclasses import dataclass, field
from pathlib import Path

_TERM_REPLIES = [
    (b"\x1b[6n", b"\x1b[1;1R"),
    (b"\x1b[c", b"\x1b[?62;c"),
    (b"\x1b]10;?\x1b\\", b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
    (b"\x1b]11;?\x1b\\", b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
    (b"\x1b]10;?\x07", b"\x1b]10;rgb:ffff/ffff/ffff\x07"),
    (b"\x1b]11;?\x07", b"\x1b]11;rgb:0000/0000/0000\x07"),
    (b"\x1b[14t", b"\x1b[4;600;800t"),
    (b"\x1b[16t", b"\x1b[6;16;8t"),
    (b"\x1b[18t", b"\x1b[8;40;120t"),
    (b"\x1b[?1016$p", b"\x1b[?1016;1$y"),
    (b"\x1b[?2027$p", b"\x1b[?2027;1$y"),
    (b"\x1b[?2031$p", b"\x1b[?2031;1$y"),
    (b"\x1b[?1004$p", b"\x1b[?1004;1$y"),
    (b"\x1b[?2004$p", b"\x1b[?2004;1$y"),
    (b"\x1b[?2026$p", b"\x1b[?2026;1$y"),
    (b"\x1b[?u", b"\x1b[?3u"),
]


# ── debug socket helpers ─────────────────────────────────────────────────────
def wait_for_socket(path: Path, timeout_s: float = 30.0) -> None:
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


def _recv(sock: socket.socket, timeout: float) -> dict:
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


def dbg(debug_sock: Path, command: str, timeout: float = 30.0) -> str:
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(str(debug_sock))
    try:
        s.sendall((json.dumps({"type": "debug_command", "id": 1,
                               "command": command}) + "\n").encode())
        resp = _recv(s, timeout)
    finally:
        s.close()
    if resp.get("type") == "error":
        raise RuntimeError(f"debug error for {command!r}: {resp.get('message')}")
    return resp.get("output", "")


# ── per-client file debug channel ────────────────────────────────────────────
def client_cmd(cmd_path: Path, resp_path: Path, command: str,
               timeout_s: float = 8.0) -> str:
    try:
        resp_path.unlink()
    except FileNotFoundError:
        pass
    cmd_path.write_text(command)
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        if resp_path.exists():
            time.sleep(0.02)
            return resp_path.read_text()
        time.sleep(0.01)
    raise RuntimeError(f"client did not answer {command!r} in {timeout_s}s")


# ── live PTY client ─────────────────────────────────────────────────────────
@dataclass
class LiveClient:
    proc: subprocess.Popen
    master_fd: int
    stop: threading.Event = field(default_factory=threading.Event)
    thread: threading.Thread | None = None
    lock: threading.Lock = field(default_factory=threading.Lock)
    # monotonic timestamps of every output chunk observed
    output_events: list[float] = field(default_factory=list)
    total_bytes: int = 0

    def _pump(self) -> None:
        buffer = b""
        while not self.stop.is_set():
            try:
                rlist, _, _ = select.select([self.master_fd], [], [], 0.05)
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
            now = time.monotonic()
            with self.lock:
                self.output_events.append(now)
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

    def mark(self) -> int:
        with self.lock:
            return len(self.output_events)

    def next_event_after(self, index: int) -> float | None:
        with self.lock:
            if len(self.output_events) > index:
                return self.output_events[index]
        return None

    def last_event(self) -> float | None:
        with self.lock:
            return self.output_events[-1] if self.output_events else None

    def idle_probe(self, window_s: float = 2.0) -> dict:
        """Measure how much the client repaints while nobody is typing.

        An idle TUI should be nearly silent. Continuous idle repaints mean every
        keystroke lands behind an already-busy render loop, which is exactly what
        "the input line is laggy" feels like.
        """
        with self.lock:
            start_idx = len(self.output_events)
            start_bytes = self.total_bytes
        t0 = time.monotonic()
        time.sleep(window_s)
        with self.lock:
            events = len(self.output_events) - start_idx
            written = self.total_bytes - start_bytes
        elapsed = time.monotonic() - t0
        return {
            "window_s": round(elapsed, 3),
            "idle_output_chunks": events,
            "idle_chunks_per_s": round(events / elapsed, 2),
            "idle_bytes": written,
            "idle_bytes_per_s": round(written / elapsed, 1),
        }

    def send_bytes(self, data: bytes) -> None:
        os.write(self.master_fd, data)

    def shutdown(self) -> None:
        self.stop.set()
        if self.thread:
            self.thread.join(timeout=1.0)
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                os.killpg(self.proc.pid, sig)
                self.proc.wait(timeout=2.0)
                break
            except (ProcessLookupError, PermissionError):
                break
            except Exception:
                continue
        try:
            os.close(self.master_fd)
        except OSError:
            pass


def launch_client(binary: str, env: dict, session_id: str,
                  cmd_path: Path, resp_path: Path,
                  rows: int = 48, cols: int = 160) -> LiveClient:
    master_fd, slave_fd = pty.openpty()
    # A default 24x80 PTY is smaller than a real terminal window, and layout
    # size decides whether the decorative donut fits. Size the PTY like a real
    # window so the measured render path matches what the user sees.
    fcntl.ioctl(slave_fd, termios.TIOCSWINSZ,
                struct.pack("HHHH", rows, cols, 0, 0))
    cenv = dict(env)
    cenv["JCODE_DEBUG_CMD_PATH"] = str(cmd_path)
    cenv["JCODE_DEBUG_RESPONSE_PATH"] = str(resp_path)
    cenv["TERM"] = "xterm-256color"
    proc = subprocess.Popen(
        [binary, "--no-update", "--no-selfdev",
         "--socket", env["JCODE_SOCKET"], "--resume", session_id],
        stdin=slave_fd, stdout=slave_fd, stderr=slave_fd,
        env=cenv, preexec_fn=os.setsid,
    )
    os.close(slave_fd)
    os.set_blocking(master_fd, False)
    client = LiveClient(proc=proc, master_fd=master_fd)
    client.start_pump()
    return client


def settle(cmd_path: Path, resp_path: Path, timeout_s: float = 40.0) -> bool:
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        try:
            client_cmd(cmd_path, resp_path, "input", timeout_s=2.0)
            return True
        except Exception:
            time.sleep(0.2)
    return False
