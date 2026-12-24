# Purpose: Send debug socket commands for the reload test suite.
# Invariants: Each request has a timeout.
# Outbound module/file tree:
# scripts/reload_test_client.py
# ├── external: json [test]
# ├── external: os [test]
# └── external: socket [test]
"""Debug socket calls used by the reload test suite."""

import json
import os
import socket

TIMEOUT_SECS = 10

# ── socket helpers ─────────────────────────────────────────────────────────────

def jcode_debug_socket():
    """Find the active jcode debug socket path."""
    runtime_dir = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    return os.path.join(runtime_dir, "jcode-debug.sock")


def _send_recv(sock_path, request, timeout=TIMEOUT_SECS):
    buf = b""
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.connect(sock_path)
        s.settimeout(timeout)
        s.sendall((json.dumps(request) + "\n").encode())
        while True:
            try:
                chunk = s.recv(65536)
            except socket.timeout:
                raise TimeoutError(f"No response after {timeout}s from {sock_path}")
            if not chunk:
                break
            buf += chunk
            if b"\n" in buf:
                break
    line = buf.decode().strip().splitlines()[0] if buf else "{}"
    return json.loads(line)


def dbg(command, session_id=None, timeout=TIMEOUT_SECS):
    req = {"type": "debug_command", "id": 1, "command": command}
    if session_id:
        req["session_id"] = session_id
    return _send_recv(jcode_debug_socket(), req, timeout=timeout)


def get_sessions():
    r = dbg("sessions")
    assert r.get("ok") is not False
    return json.loads(r["output"])


def get_any_session_id():
    """Return any connected session id."""
    sessions = get_sessions()
    if not sessions:
        raise RuntimeError("No sessions connected to server")
    return sessions[0]["session_id"]


def create_session(cwd="/tmp", selfdev=False):
    command = f"create_session:selfdev:{cwd}" if selfdev else f"create_session:{cwd}"
    r = dbg(command)
    assert r.get("ok") is not False, f"create_session failed: {r}"
    return json.loads(r["output"])["session_id"]


def destroy_session(session_id):
    dbg(f"destroy_session:{session_id}")
