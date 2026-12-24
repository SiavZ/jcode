# Purpose: Spawn an isolated jcode server or client once and profile it.
# Invariants: Each run has its own home and runtime directory.
# Outbound module/file tree:
# scripts/spawn_profile_runs.py
# ├── external: dataclasses [runtime]
# ├── external: fcntl [runtime]
# ├── external: jcode [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: pty [runtime]
# ├── external: re [runtime]
# ├── external: select [runtime]
# ├── external: shutil [runtime]
# ├── external: socket [runtime]
# ├── external: struct [runtime]
# ├── external: subprocess [runtime]
# ├── external: tempfile [runtime]
# ├── external: termios [runtime]
# ├── external: time [runtime]
# └── scripts/spawn_process_monitor.py
"""Spawn an isolated jcode server or client once and profile it."""

from __future__ import annotations

import os
import re
import select
import shutil
import socket
import subprocess
import tempfile
import time
from dataclasses import dataclass, field, asdict
from pathlib import Path

from spawn_process_monitor import _read, ProcessMonitor

try:
    import pty
    import termios
    import struct
    import fcntl

    _HAVE_PTY = True
except ImportError:  # pragma: no cover - non-unix
    _HAVE_PTY = False

PROFILE_TOTAL_RE = re.compile(r"Startup Profile \(([0-9.]+)ms total\)")
PROFILE_LINE_RE = re.compile(
    r"\[INFO\]\s+([0-9.]+)ms\s+([0-9.]+)ms\s+[0-9.]+%\s+([a-zA-Z0-9_]+)"
)
REMOTE_HISTORY_RE = re.compile(r"remote bootstrap: history after ([0-9.]+)ms")


# --------------------------------------------------------------------------- #
# Environment isolation
# --------------------------------------------------------------------------- #
def isolated_env(root: str) -> dict[str, str]:
    env = os.environ.copy()
    env["JCODE_HOME"] = os.path.join(root, "home")
    env["JCODE_RUNTIME_DIR"] = os.path.join(root, "run")
    env["JCODE_SOCKET"] = os.path.join(env["JCODE_RUNTIME_DIR"], "jcode.sock")
    env["JCODE_NO_TELEMETRY"] = "1"
    os.makedirs(env["JCODE_HOME"], exist_ok=True)
    os.makedirs(env["JCODE_RUNTIME_DIR"], exist_ok=True)
    return env


def socket_connectable(path: str) -> bool:
    if not os.path.exists(path):
        return False
    try:
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.connect(path)
        s.close()
        return True
    except OSError:
        return False


def find_child_server(env: dict[str, str], exclude: set[int]) -> int | None:
    """Find the spawned `serve` daemon bound to our private socket."""
    try:
        pids = [int(p) for p in os.listdir("/proc") if p.isdigit()]
    except OSError:
        return None
    for pid in pids:
        if pid in exclude:
            continue
        cmd = _read(f"/proc/{pid}/cmdline")
        if not cmd:
            continue
        argv = cmd.split("\0")
        if "serve" in argv and any(env["JCODE_SOCKET"] in a or "serve" == a for a in argv):
            # confirm it is our isolated daemon by socket env or socket arg
            envblob = _read(f"/proc/{pid}/environ") or ""
            if env["JCODE_SOCKET"] in envblob or env["JCODE_SOCKET"] in cmd:
                return pid
    return None


# --------------------------------------------------------------------------- #
# Startup profile parsing
# --------------------------------------------------------------------------- #
@dataclass
class StartupProfile:
    total_ms: float = 0.0
    deltas_ms: dict[str, float] = field(default_factory=dict)
    remote_history_ms: float | None = None


def parse_startup_profile(log_path: Path) -> StartupProfile | None:
    if not log_path.exists():
        return None
    lines = log_path.read_text(errors="replace").splitlines()
    last_block: list[str] = []
    remote_history_ms = None
    for i, line in enumerate(lines):
        if "=== Startup Profile (" in line:
            last_block = lines[i : i + 40]
        m = REMOTE_HISTORY_RE.search(line)
        if m:
            remote_history_ms = float(m.group(1))
    if not last_block:
        return None
    prof = StartupProfile(remote_history_ms=remote_history_ms)
    for line in last_block:
        tm = PROFILE_TOTAL_RE.search(line)
        if tm:
            prof.total_ms = float(tm.group(1))
        pm = PROFILE_LINE_RE.search(line)
        if pm:
            _from, delta, name = pm.groups()
            prof.deltas_ms[name] = float(delta)
    return prof


# --------------------------------------------------------------------------- #
# Server spawn profiling
# --------------------------------------------------------------------------- #
def profile_server_spawn(binary: str, sample_interval_s: float) -> dict | None:
    root = tempfile.mkdtemp(prefix="jcode-spawn-server-")
    env = isolated_env(root)
    sock = env["JCODE_SOCKET"]
    proc = None
    try:
        t0 = time.perf_counter()
        proc = subprocess.Popen(
            [binary, "--no-update", "serve"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            env=env,
        )
        mon = ProcessMonitor(proc.pid)
        ready_ms = None
        deadline = t0 + 8.0
        while time.perf_counter() < deadline:
            if not mon.poll():
                break
            if ready_ms is None and socket_connectable(sock):
                ready_ms = (time.perf_counter() - t0) * 1000.0
                # keep sampling briefly to capture steady-state footprint
                settle_until = time.perf_counter() + 0.4
                while time.perf_counter() < settle_until:
                    mon.poll()
                    time.sleep(sample_interval_s)
                break
            time.sleep(sample_interval_s)
        res = mon.finalize()
        out = asdict(res)
        out["ready_ms"] = ready_ms
        return out
    finally:
        if proc is not None:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=2)
        shutil.rmtree(root, ignore_errors=True)


# --------------------------------------------------------------------------- #
# Cold client spawn profiling (PTY) - samples both client and its server child
# --------------------------------------------------------------------------- #
def profile_client_spawn(binary: str, sample_interval_s: float, hold_s: float) -> dict | None:
    if not _HAVE_PTY:
        return None
    root = tempfile.mkdtemp(prefix="jcode-spawn-client-")
    env = isolated_env(root)
    log_path = Path(env["JCODE_HOME"]) / "logs" / f"jcode-{time.strftime('%Y-%m-%d')}.log"
    pid = None
    master_fd = None
    try:
        pid, master_fd = pty.fork()
        if pid == 0:  # child
            try:
                # 120x40 window
                winsize = struct.pack("HHHH", 40, 120, 0, 0)
                fcntl.ioctl(0, termios.TIOCSWINSZ, winsize)
            except OSError:
                pass
            os.execve(
                binary,
                [binary, "--no-update", "--socket", env["JCODE_SOCKET"]],
                env,
            )
            os._exit(127)

        # parent: monitor the client and (once spawned) the server daemon
        t0 = time.perf_counter()
        client_mon = ProcessMonitor(pid)
        server_mon = None
        server_pid = None
        server_ready_ms = None
        deadline = t0 + hold_s
        # drain pty output so the child does not block on a full pipe
        while time.perf_counter() < deadline:
            r, _, _ = select.select([master_fd], [], [], 0.0)
            if r:
                try:
                    os.read(master_fd, 65536)
                except OSError:
                    pass
            if not client_mon.poll():
                break
            if server_pid is None:
                cand = find_child_server(env, exclude={pid, os.getpid()})
                if cand is not None:
                    server_pid = cand
                    server_mon = ProcessMonitor(server_pid)
            if server_mon is not None:
                server_mon.poll()
                if server_ready_ms is None and socket_connectable(env["JCODE_SOCKET"]):
                    server_ready_ms = (time.perf_counter() - t0) * 1000.0
            time.sleep(sample_interval_s)

        client_res = asdict(client_mon.finalize())
        server_res = asdict(server_mon.finalize()) if server_mon else None
        profile = parse_startup_profile(log_path)
        return {
            "client": client_res,
            "server": server_res,
            "server_ready_ms": server_ready_ms,
            "startup_profile": asdict(profile) if profile else None,
        }
    finally:
        if pid:
            try:
                os.kill(pid, 15)
            except OSError:
                pass
            time.sleep(0.05)
            try:
                os.kill(pid, 9)
            except OSError:
                pass
            try:
                os.waitpid(pid, 0)
            except OSError:
                pass
        # The client detaches its server, which would outlive the run and its home.
        for sig in (15, 9):
            server = find_child_server(env, exclude={os.getpid()})
            if server is None:
                break
            try:
                os.kill(server, sig)
            except OSError:
                pass
            time.sleep(0.2)
        if master_fd is not None:
            try:
                os.close(master_fd)
            except OSError:
                pass
        shutil.rmtree(root, ignore_errors=True)
