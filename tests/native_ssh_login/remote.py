# Purpose: Control the isolated remote root and check its login evidence.
# Invariants: Remote output is withheld from errors. Reported metadata never holds a verifier.
# Outbound module/file tree:
# tests/native_ssh_login/remote.py
# ├── external: hashlib [test]
# ├── external: json [test]
# ├── external: os [test]
# ├── external: re [test]
# ├── external: ssh [test]
# ├── external: subprocess [test]
# ├── external: time [test]
# ├── external: unittest [test]
# ├── external: urllib [test]
# ├── external: uuid [test]
# ├── tests/native_ssh_login/remote_scripts.py
# └── tests/test_native_ssh_cli.py
"""Remote control calls and the offline checks of login acceptance evidence."""

import hashlib
import json
import os
import re
import subprocess
import time
from unittest import mock
from urllib.parse import parse_qs, urlencode, urlsplit
import uuid

from native_ssh_login.remote_scripts import REMOTE_CONTROL
import test_native_ssh_cli as native

PREFIX = native.PREFIX
require = native.require
TIMEOUT = native.TIMEOUT
INVALID_CODE_PREFIX = "JCODE_SSH_LOGIN_INVALID_"
CANCEL_COMPLETE = "Pending authorization was removed on the remote host."
CREDENTIAL_NAMES = {
    "openai-auth.json", "claude-auth.json", "auth.json", ".credentials.json",
    "openai.env", "anthropic.env", "google-tokens.json", "gemini-auth.json",
}


def configured():
    if os.environ.get(PREFIX + "LOGIN") != "1":
        print("SKIP native SSH login acceptance: set JCODE_NATIVE_SSH_LOGIN=1 explicitly")
        return None
    executable = os.environ.get(PREFIX + "LOGIN_REMOTE_EXECUTABLE", "")
    require(executable.startswith("/") and not any(ord(c) < 32 or ord(c) == 127 for c in executable),
            "LOGIN_REMOTE_EXECUTABLE must name an absolute remote ELF")
    # Reuse host/path/executable validation without accepting a user-supplied
    # REMOTE_BINARY wrapper or preexisting server socket for this auth test.
    with mock.patch.dict(os.environ, {PREFIX + "REMOTE_BINARY": executable}):
        config = native.configured()
    require(config is not None, "Missing native SSH login opt-in configuration")
    config["SERVER_SOCKET"] = None
    config["EXECUTABLE"] = executable
    return config


def remote_control(config, operation, **values):
    request = {"operation": operation, "owner": config["OWNER"], **values}
    if config.get("ROOT"):
        request["root"] = config["ROOT"]
    script = "REQUEST = " + repr(request) + "\n" + REMOTE_CONTROL
    result = subprocess.run(["ssh", *native.SSH_FLAGS, "--", config["HOST"], "python3 -"],
                            input=script.encode(), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            timeout=TIMEOUT)
    require(result.returncode == 0, f"Remote acceptance {operation} failed (exit {result.returncode}); output withheld")
    require(len(result.stdout) <= native.MAX_FRAME, "Oversized remote acceptance metadata")
    return json.loads(result.stdout)


def inspect_remote(config, needles=()):
    result = remote_control(config, "inspect", needles=list(needles), credential_names=sorted(CREDENTIAL_NAMES))
    require(not result["leaks"], "Sensitive input leaked into isolated remote files: " + str(result["leaks"]))
    require(not result["credentials"], "Unexpected remote credentials: " + str(result["credentials"]))
    require(result["legacy_sha256"] == config["LEGACY_SHA256"], "Login changed another invocation's pending state")
    return result


def wait_remote_call(config, tui, operation, timeout=TIMEOUT, provider=None):
    """Do not mistake a repaint of an old error for a new subprocess result.

    This polls the real remote wrapper audit, not a replacement protocol event.
    Keep pumping the real PTY while waiting so a blocked render cannot stall SSH.
    """
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        tui.pump(0.2)
        snapshot = remote_control(config, "inspect", needles=[], credential_names=sorted(CREDENTIAL_NAMES))
        if any(call["operation"] == operation and (provider is None or call["provider"] == provider)
               for call in snapshot["calls"]):
            return snapshot
        require(tui.process.poll() is None, "Login PTY exited before remote subprocess result")
    raise AssertionError("Remote login subprocess did not record " + operation)


def assert_local_clean(root, needles=()):
    for path in root.rglob("*"):
        if path.is_symlink() or not path.is_file():
            continue
        relative = path.relative_to(root)
        require("pending-login" not in relative.parts and path.name not in CREDENTIAL_NAMES,
                f"Remote login created local auth material: {relative}")
        require(path.stat().st_size <= 64 * 1024 * 1024, "Oversized local acceptance artifact")
        require(not any(value.encode() in path.read_bytes() for value in needles),
                f"Sensitive callback leaked into local file: {relative}")


def invalid_callback(pending):
    state = "not-the-remote-state-" + uuid.uuid4().hex
    require(state != pending["state"], "Synthetic callback unexpectedly matches remote OAuth state")
    code = INVALID_CODE_PREFIX + uuid.uuid4().hex
    callback = "http://localhost:1455/auth/callback?" + urlencode({"code": code, "state": state})
    return callback, code


def verify_prompt(pending, call):
    require(pending["mode"] == 0o600, "Remote pending OAuth file is not private0600")
    require(pending["relative_path"] == f"pending-login/flows/{call['flow_id']}/openai.json",
            "Pending login is not scoped to the TUI flow-id")
    url = call.get("auth_url", "")
    parsed = urlsplit(url)
    query = parse_qs(parsed.query)
    require(parsed.scheme == "https" and parsed.hostname == "auth.openai.com", "Not a real OpenAI authorization URL")
    for key, expected in (("state", pending["state"]), ("code_challenge", pending["challenge"]),
                          ("redirect_uri", pending["redirect_uri"]), ("code_challenge_method", "S256")):
        require(query.get(key) == [expected], f"VM auth URL does not match remote pending {key}")
    return url


def private_url_match(text, call):
    length = call["auth_url_length"]
    require(0 < length <= 16384, "Invalid private authorization URL length")
    for match in re.finditer("https://", text):
        candidate = text[match.start():match.start() + length]
        if hashlib.sha256(candidate.encode()).hexdigest() == call["auth_url_sha256"]:
            return candidate
    return None
