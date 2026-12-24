# Purpose: Drive a live TUI under a PTY and read its composer from an emulated screen.
# Invariants: The screen content comes only from bytes the TUI wrote.
# Outbound module/file tree:
# scripts/input_flicker_client.py
# ├── external: dataclasses [runtime]
# ├── external: fcntl [runtime]
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: pty [runtime]
# ├── external: pyte [runtime]
# ├── external: re [runtime]
# ├── external: select [runtime]
# ├── external: signal [runtime]
# ├── external: socket [runtime]
# ├── external: struct [runtime]
# ├── external: subprocess [runtime]
# ├── external: termios [runtime]
# ├── external: threading [runtime]
# ├── external: time [runtime]
# └── external: traceback [runtime]
"""Drive a live jcode TUI under a PTY and read its composer from an emulated screen."""

from __future__ import annotations

import fcntl
import json
import os
import pty
import re
import select
import signal
import socket
import struct
import subprocess
import termios
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

import pyte

ROWS, COLS = 48, 160

_TERM_REPLIES = [
    (b"\x1b[6n", b"\x1b[1;1R"),
    (b"\x1b[c", b"\x1b[?62;c"),
    (b"\x1b]10;?\x1b\\", b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\"),
    (b"\x1b]11;?\x1b\\", b"\x1b]11;rgb:0000/0000/0000\x1b\\"),
    (b"\x1b]10;?\x07", b"\x1b]10;rgb:ffff/ffff/ffff\x07"),
    (b"\x1b]11;?\x07", b"\x1b]11;rgb:0000/0000/0000\x07"),
    (b"\x1b[14t", b"\x1b[4;600;800t"),
    (b"\x1b[16t", b"\x1b[6;16;8t"),
    (b"\x1b[18t", f"\x1b[8;{ROWS};{COLS}t".encode()),
    (b"\x1b[?1016$p", b"\x1b[?1016;1$y"),
    (b"\x1b[?2027$p", b"\x1b[?2027;1$y"),
    (b"\x1b[?2031$p", b"\x1b[?2031;1$y"),
    (b"\x1b[?1004$p", b"\x1b[?1004;1$y"),
    (b"\x1b[?2004$p", b"\x1b[?2004;1$y"),
    (b"\x1b[?2026$p", b"\x1b[?2026;1$y"),
    (b"\x1b[?u", b"\x1b[?3u"),
]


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


def create_session(debug_sock: Path, working_dir: Path) -> str:
    """Create a headless session and return its id.

    `create_session` answers with a JSON object. Scraping the last whitespace
    token out of it silently yields garbage, which then shows up as "the client
    never started" rather than "we asked to resume a session that does not
    exist".
    """
    raw = dbg(debug_sock, f"create_session:{working_dir}").strip()
    if raw.startswith("{"):
        session_id = json.loads(raw).get("session_id", "")
    else:
        session_id = raw.split()[-1] if raw else ""
    if not session_id.startswith("session_"):
        raise RuntimeError(f"unexpected create_session response: {raw[:200]!r}")
    return session_id


@dataclass
class EmulatedClient:
    """A live jcode under a PTY, with its output rendered into a real screen.

    Reading a `pyte` screen instead of raw bytes is what makes the flicker
    visible: the bug is a *state regression on screen*, which byte-level probes
    cannot see.
    """

    proc: subprocess.Popen
    master_fd: int
    screen: pyte.Screen
    stream: pyte.Stream
    stop: threading.Event = field(default_factory=threading.Event)
    thread: threading.Thread | None = None
    lock: threading.Lock = field(default_factory=threading.Lock)
    frames: int = 0
    # (monotonic_time, composer_text) for every change, recorded by the reader
    # thread itself.
    #
    # Sampling the screen from the main thread needed the same lock the reader
    # holds while feeding bytes, and rendering 48 rows under that lock starved
    # the reader. That inflated every "time until the character appeared" reading
    # into the hundreds of milliseconds: the harness was measuring its own
    # contention, not the app. Recording here means the timestamp is exactly when
    # the bytes were rendered.
    composer_history: list[tuple[float, str | None]] = field(default_factory=list)
    # A crash inside the reader thread would otherwise look exactly like "the
    # client produced no output", which sends debugging in the wrong direction.
    pump_error: str | None = None

    def _pump(self) -> None:
        try:
            self._pump_inner()
        except BaseException as e:  # noqa: BLE001
            import traceback
            self.pump_error = "".join(
                traceback.format_exception(type(e), e, e.__traceback__))

    def _pump_inner(self) -> None:
        replies = b""
        while not self.stop.is_set():
            try:
                rlist, _, _ = select.select([self.master_fd], [], [], 0.02)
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
            with self.lock:
                self.stream.feed(chunk.decode("utf-8", errors="replace"))
                self.frames += 1
                current = self._composer_text_locked()
                if not self.composer_history or self.composer_history[-1][1] != current:
                    self.composer_history.append((time.monotonic(), current))
            replies = (replies + chunk)[-8192:]
            changed = True
            while changed:
                changed = False
                for query, response in _TERM_REPLIES:
                    if query in replies:
                        try:
                            os.write(self.master_fd, response)
                        except OSError:
                            pass
                        replies = replies.replace(query, b"")
                        changed = True

    def start_pump(self) -> None:
        self.thread = threading.Thread(target=self._pump, daemon=True)
        self.thread.start()

    def send_bytes(self, data: bytes) -> None:
        os.write(self.master_fd, data)

    def lines(self) -> list[str]:
        with self.lock:
            return [self.screen.display[y].rstrip() for y in range(ROWS)]

    def _composer_text_locked(self) -> str | None:
        """Composer contents, assuming `self.lock` is already held."""
        for y in range(ROWS):
            m = COMPOSER_PROMPT.match(self.screen.display[y].rstrip())
            if m:
                return TRAILING_STATUS.sub("", m.group(2)).rstrip()
        return None

    def history_since(self, index: int) -> list[tuple[float, str | None]]:
        with self.lock:
            return self.composer_history[index:]

    def history_mark(self) -> int:
        with self.lock:
            return len(self.composer_history)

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
                  cmd_path: Path, resp_path: Path) -> EmulatedClient:
    master_fd, slave_fd = pty.openpty()
    fcntl.ioctl(slave_fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
    cenv = dict(env)
    cenv["JCODE_DEBUG_CMD_PATH"] = str(cmd_path)
    cenv["JCODE_DEBUG_RESPONSE_PATH"] = str(resp_path)
    cenv["TERM"] = "xterm-256color"
    # Pin the theme so the client never issues an OSC 11 background query. Under
    # this harness the reply can land in stdin and be decoded as composer input,
    # which prepends garbage to everything typed and would mask the real signal.
    cenv.setdefault("JCODE_THEME", "dark")
    proc = subprocess.Popen(
        [binary, "--no-update", "--no-selfdev",
         "--socket", env["JCODE_SOCKET"], "--resume", session_id],
        stdin=slave_fd, stdout=slave_fd, stderr=slave_fd,
        env=cenv, preexec_fn=os.setsid,
    )
    os.close(slave_fd)
    os.set_blocking(master_fd, False)
    screen = pyte.Screen(COLS, ROWS)
    client = EmulatedClient(proc=proc, master_fd=master_fd,
                            screen=screen, stream=pyte.Stream(screen))
    client.start_pump()
    return client


def settle(cmd_path: Path, resp_path: Path, timeout_s: float = 60.0) -> bool:
    deadline = time.time() + timeout_s
    while time.time() < deadline:
        try:
            client_cmd(cmd_path, resp_path, "input", timeout_s=2.0)
            return True
        except Exception:
            time.sleep(0.2)
    return False


# The composer renders with a turn-numbered prompt, e.g. `1> `. Anchoring on that
# is what makes this detector trustworthy: matching the typed text anywhere on
# screen reports a `/` from the header's paths before anything is typed, and
# "whichever line changed" drifts because the whole layout reflows.
COMPOSER_PROMPT = re.compile(r"^\s*(\d+)>\s?(.*)$")

# The context/token readout is right-aligned onto the composer row and contains a
# `/` of its own (e.g. `3.1k/1.0M ...`). Left in place it makes the detector claim
# a slash is on screen before anything is typed, so it has to be removed rather
# than matched around.
TRAILING_STATUS = re.compile(r"\s{2,}\S+/\S+\s+[▱▰]*\s*\d+%\s*$")


def composer_text(client: EmulatedClient) -> str | None:
    """Text the user has typed into the composer, or `None` if it is off screen.

    Returns only the editable portion: the prompt marker and the right-aligned
    status readout are stripped so neither can be mistaken for typed input.
    """
    for line in client.lines():
        m = COMPOSER_PROMPT.match(line)
        if m:
            return TRAILING_STATUS.sub("", m.group(2)).rstrip()
    return None


def composer_shows(client: EmulatedClient, text: str) -> bool:
    """Whether the typed text is present in the composer.

    Substring rather than suffix: the status readout is right-aligned onto the
    same screen row, so the composer row legitimately has trailing content after
    the cursor. An earlier suffix-anchored version reported every keystroke as
    missing for exactly that reason.
    """
    current = composer_text(client)
    return current is not None and text in current
