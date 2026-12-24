# Purpose: Send debug socket commands for the swarm integration tests.
# Invariants: Each command uses its own socket connection.
# Outbound module/file tree:
# scripts/swarm_test_client.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: socket [test]
# └── external: sys [test]
"""Debug socket client for the swarm integration tests."""

import socket
import json
import os
import sys

_RUNTIME_DIR = os.environ.get("XDG_RUNTIME_DIR") or (
    os.environ.get("TMPDIR", "/tmp") if sys.platform == "darwin" else f"/run/user/{os.getuid()}"
)
DEBUG_SOCKET = os.path.join(_RUNTIME_DIR, "jcode-debug.sock")
TEST_DIR = "/tmp/swarm-test"
OPEN_SESSIONS = []


def send_cmd(cmd: str, session_id: str = None, timeout: float = 30) -> tuple:
    """Send a debug command and get response. Returns (ok, output, error)."""
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.connect(DEBUG_SOCKET)
    sock.settimeout(timeout)

    req = {"type": "debug_command", "id": 1, "command": cmd}
    if session_id:
        req["session_id"] = session_id

    sock.sendall((json.dumps(req) + '\n').encode())

    data = b""
    while True:
        chunk = sock.recv(65536)
        if not chunk:
            break
        data += chunk
        if b'\n' in data:
            break

    sock.close()
    resp = json.loads(data.decode().strip())
    return resp.get('ok', False), resp.get('output', ''), resp.get('error', '')


def create_session(working_dir: str = TEST_DIR) -> str:
    """Create a new session and return its ID."""
    ok, output, err = send_cmd(f"create_session:{working_dir}")
    if not ok:
        raise RuntimeError(f"Failed to create session: {err or output}")
    session_id = json.loads(output)['session_id']
    OPEN_SESSIONS.append(session_id)
    return session_id


def destroy_session(session_id: str):
    """Destroy a session."""
    send_cmd(f"destroy_session:{session_id}")
    OPEN_SESSIONS.remove(session_id)


def destroy_leftover_sessions():
    """Destroy the sessions of a test that stopped early."""
    while OPEN_SESSIONS:
        session_id = OPEN_SESSIONS.pop()
        try:
            send_cmd(f"destroy_session:{session_id}")
        except Exception as e:
            print(f"  Could not destroy {session_id}: {e}")


def get_swarm_id(path: str = TEST_DIR) -> str:
    """Get the swarm_id for a directory."""
    ok, output, _ = send_cmd(f"swarm:id:{path}")
    if ok:
        return json.loads(output).get('swarm_id', '')
    return ''


def get_coordinator(swarm_id: str) -> str:
    """Get the coordinator session_id for a swarm."""
    ok, output, _ = send_cmd("swarm:coordinators")
    if ok:
        coords = json.loads(output)
        for c in coords:
            if c['swarm_id'] == swarm_id:
                return c['coordinator_session']
    return ''
