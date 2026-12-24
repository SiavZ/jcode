# Purpose: Send debug socket commands for the swarm benchmark.
# Invariants: Each command uses its own socket connection.
# Outbound module/file tree:
# scripts/swarm_benchmark_server.py
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: select [runtime]
# ├── external: socket [runtime]
# ├── external: sys [runtime]
# └── external: time [runtime]
"""Debug socket calls used by the swarm benchmark."""

import json
import os
import select
import socket
import sys
import time

_RUNTIME_DIR = os.environ.get("XDG_RUNTIME_DIR") or (
    os.environ.get("TMPDIR", "/tmp") if sys.platform == "darwin" else f"/run/user/{os.getuid()}"
)
DEBUG_SOCKET = os.path.join(_RUNTIME_DIR, "jcode-debug.sock")


# ---------------------------------------------------------------------------
# Socket helpers
# ---------------------------------------------------------------------------

def send_cmd(cmd: str, session_id: str = None, timeout: float = 300) -> tuple:
    """Send a debug command and return (ok, output, error)."""
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.connect(DEBUG_SOCKET)

    req = {"type": "debug_command", "id": 1, "command": cmd}
    if session_id:
        req["session_id"] = session_id

    sock.sendall((json.dumps(req) + "\n").encode())
    sock.setblocking(False)

    start = time.time()
    data = b""
    while time.time() - start < timeout:
        ready, _, _ = select.select([sock], [], [], 1.0)
        if ready:
            try:
                chunk = sock.recv(65536)
                if not chunk:
                    break
                data += chunk
                if b"\n" in data:
                    break
            except BlockingIOError:
                continue

    sock.close()

    if not data:
        return False, "", "Timeout"

    try:
        resp = json.loads(data.decode().strip())
        return resp.get("ok", False), resp.get("output", ""), resp.get("error", "")
    except json.JSONDecodeError as e:
        return False, "", f"JSON error: {e}"


def create_session(working_dir: str) -> tuple:
    """Create a headless session. Returns (session_id, friendly_name)."""
    ok, output, err = send_cmd(f"create_session:{working_dir}", timeout=120)
    if not ok:
        raise RuntimeError(f"Failed to create session: {err}")
    data = json.loads(output)
    return data["session_id"], data.get("friendly_name", data["session_id"][:12])


def destroy_session(session_id: str):
    """Destroy a session."""
    send_cmd(f"destroy_session:{session_id}")
