# Purpose: Drive one debug session for the soft interrupt tests.
# Invariants: Each command uses its own socket connection.
# Outbound module/file tree:
# scripts/soft_interrupt_client.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: socket [test]
# └── external: time [test]
"""Drive one debug session for the soft interrupt tests."""

import socket
import json
import time
import os

RUNTIME_DIR = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
SOCKET_PATH = os.path.join(RUNTIME_DIR, "jcode-debug.sock")


def send_cmd_blocking(sock, cmd, session_id=None, timeout=180):
    """Send a debug command and wait for response (blocks)."""
    req = {"type": "debug_command", "id": int(time.time() * 1000000), "command": cmd}
    if session_id:
        req["session_id"] = session_id
    sock.sendall((json.dumps(req) + '\n').encode())
    sock.settimeout(timeout)

    data = b""
    while True:
        try:
            chunk = sock.recv(65536)
            if not chunk:
                break
            data += chunk
            try:
                resp = json.loads(data.decode())
                return resp.get('ok', False), resp.get('output', '')
            except json.JSONDecodeError:
                continue
        except socket.timeout:
            break

    try:
        resp = json.loads(data.decode())
        return resp.get('ok', False), resp.get('output', '')
    except:
        return False, f"Failed to parse: {data.decode()[:500]}"


def send_cmd_quick(cmd, session_id=None, timeout=10):
    """Quick command on fresh connection."""
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.connect(SOCKET_PATH)
    try:
        return send_cmd_blocking(sock, cmd, session_id, timeout)
    finally:
        sock.close()


def send_message_async(msg, session_id, result_queue):
    """Send message in a thread."""
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.connect(SOCKET_PATH)
        ok, output = send_cmd_blocking(sock, f"message:{msg}", session_id, timeout=180)
        result_queue.put((ok, output))
    except Exception as e:
        result_queue.put((False, str(e)))
    finally:
        sock.close()


def create_test_session(cwd="/tmp"):
    """Create a headless test session."""
    ok, output = send_cmd_quick(f"create_session:{cwd}")
    if not ok:
        return None
    try:
        data = json.loads(output)
        return data.get('session_id')
    except:
        return None


def destroy_session(session_id):
    """Destroy a test session."""
    send_cmd_quick(f"destroy_session:{session_id}", timeout=5)


def get_history(session_id):
    """Get conversation history."""
    ok, output = send_cmd_quick("history", session_id)
    if ok:
        try:
            return json.loads(output)
        except:
            pass
    return []


def queue_interrupt(session_id, content, urgent=False):
    """Queue a soft interrupt message."""
    cmd = f"queue_interrupt_urgent:{content}" if urgent else f"queue_interrupt:{content}"
    ok, output = send_cmd_quick(cmd, session_id, timeout=5)
    return ok


def extract_text_from_content(content):
    """Extract text from message content blocks."""
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        texts = []
        for block in content:
            if isinstance(block, dict):
                if block.get('type') == 'text':
                    texts.append(block.get('text', ''))
                elif 'text' in block:
                    texts.append(block['text'])
            elif isinstance(block, str):
                texts.append(block)
        return ' '.join(texts)
    return str(content)


def print_history(history):
    """Print conversation history for debugging."""
    for i, msg in enumerate(history):
        role = msg.get('role', '?')
        content = msg.get('content', [])
        text = extract_text_from_content(content)[:80]

        # Check for tool_use/tool_result
        has_tool_use = any(
            isinstance(b, dict) and b.get('type') == 'tool_use'
            for b in (content if isinstance(content, list) else [])
        )
        has_tool_result = any(
            isinstance(b, dict) and b.get('type') == 'tool_result'
            for b in (content if isinstance(content, list) else [])
        )

        suffix = ""
        if has_tool_use:
            suffix = " [tool_use]"
        if has_tool_result:
            suffix = " [tool_result]"

        print(f"  [{i}] {role}{suffix}: {text}...")
