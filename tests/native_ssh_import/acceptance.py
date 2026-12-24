# Purpose: Run consent, cancel, import and repeat scenarios for each provider against isolated remote roots.
# Invariants: Only synthetic credentials are used. A cancelled import must leave the remote stores unchanged. Linux only.
# Outbound module/file tree:
# tests/native_ssh_import/acceptance.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: ssh [test]
# ├── external: subprocess [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: unittest [test]
# ├── external: uuid [test]
# ├── tests/native_ssh_import/fixtures.py
# ├── tests/native_ssh_import/remote_scripts.py
# ├── tests/test_native_ssh_cli.py
# └── tests/test_native_ssh_login.py
"""Live import acceptance: consent, transfer and refusal against isolated remote roots."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest import mock
import uuid

from native_ssh_import.fixtures import (
    FILES, PREFIX, TOKEN_RE, fixture, isolated_env, remote_common, require, scan_files, token_hashes,
)
from native_ssh_import.remote_scripts import REMOTE_CONTROL, REMOTE_WRAPPER
import test_native_ssh_cli as native
import test_native_ssh_login as login

CONFIRM = "Import your local {provider} login to {host}?"
SUCCESS = "SSH login: {provider} imported on the remote host."
# Kept in sync with auth_remote's static, secret-free UX contract.
CANCELLED = "SSH credential import cancelled"
REFUSED = "SSH credential import failed"


def configured():
    if os.environ.get(PREFIX + "IMPORT") != "1":
        print("SKIP native SSH import acceptance: set JCODE_NATIVE_SSH_IMPORT=1 explicitly")
        return None
    executable = os.environ.get(PREFIX + "IMPORT_REMOTE_EXECUTABLE", "")
    require(executable.startswith("/") and not any(ord(c) < 32 or ord(c) == 127 for c in executable),
            "IMPORT_REMOTE_EXECUTABLE must name an absolute remote ELF")
    with mock.patch.dict(os.environ, {PREFIX + "REMOTE_BINARY": executable}):
        config = native.configured()
    require(config is not None and Path(config["CWD"]).is_absolute(), "Explicit absolute remote CWD required")
    require(Path(os.environ[PREFIX + "BINARY"]).is_absolute(), "Local ELF path must be absolute")
    with Path(config["BINARY"]).open("rb") as source:
        require(source.read(4) == b"\x7fELF", "Local executable must be actual ELF, not wrapper")
    config.update(EXECUTABLE=executable, SERVER_SOCKET=None)
    return config


def remote_control(config, operation, **values):
    request = {"operation": operation, "owner": config["OWNER"], **values}
    if config.get("ROOT"):
        request["root"] = config["ROOT"]
    script = remote_common() + "\nREQUEST=" + repr(request) + "\n" + REMOTE_CONTROL
    result = subprocess.run(["ssh", *native.SSH_FLAGS, "--", config["HOST"], "python3 -"],
                            input=script.encode(), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            timeout=native.TIMEOUT)
    require(result.returncode == 0, "Remote import acceptance control failed; output withheld")
    require(len(result.stdout) <= native.MAX_FRAME and not TOKEN_RE.search(result.stdout + result.stderr),
            "Unsafe remote acceptance metadata; output withheld")
    return json.loads(result.stdout)


class ImportPTY(login.LoginPTY):
    def pump(self, duration=0.15):
        super().pump(duration)
        require(not TOKEN_RE.search(self.output) and not TOKEN_RE.search(native.visible(self.output).encode()),
                "Synthetic token appeared in PTY output; output withheld")
        for pid in {self.process.pid} | {pid for pid, _ in self.ssh_children}:
            info = native.process_info(pid)
            require(info is None or not any(TOKEN_RE.search(arg) for arg in info[2]),
                    "Synthetic token appeared in observed local/SSH argv")

    def command(self, command):
        require(command in {"/login", "/login --import-local",
                            "/login --import-local openai", "/login --import-local claude",
                            "/cancel", "/quit", "confirm", "yes"},
                "Only import confirmation/cancel/quit input permitted")
        self.pump(0.2)
        mark = len(self.output)
        os.write(self.master, command.encode() + b"\r")
        return mark

    def choose_import(self, provider, imports_only=False):
        """Actual terminal navigation, never injected picker/application events."""
        require(provider in FILES, "Only synthetic import provider selection permitted")
        mark = self.command("/login --import-local" if imports_only else "/login")
        self.wait(f"Login on {self.config['HOST']}:", mark)
        # Exact-name match ranks first. Fuzzy filters can reorder the catalog,
        # so fixed arrow counts after filtering would select the wrong account.
        label = "Import local " + ("OpenAI" if provider == "openai" else "Claude") + " login"
        os.write(self.master, b"\x1b[200~" + label.encode() + b"\x1b[201~")
        self.pump(0.3)
        self.repaint()
        self.wait(label, mark)
        mark = len(self.output)
        os.write(self.master, b"\r")
        return mark

    def decline_with_arrows(self):
        """Prove highlighting Yes alone does nothing, then choose No with Enter."""
        self.pump(0.2)
        mark = len(self.output)
        os.write(self.master, b"\x1b[A")  # Default No -> Yes, without confirming.
        self.pump(0.2)
        os.write(self.master, b"\x1b[B\r")  # Back to No, then cancel.
        return mark

    def quit(self):
        super().quit()
        self.pump(0.2)  # Include buffered terminal bytes written just before exit.


def assert_snapshot(snapshot, provider, baseline, expected, imported, calls):
    require(len(snapshot["calls"]) == calls, "Unexpected import invocation count")
    require(len(snapshot["starts"]) == calls and all(item["provider"] == provider for item in snapshot["starts"]),
            "Unexpected started, incomplete, or wrong-provider import")
    require(all(call["operation"] == "import" and call["provider"] == provider
                and call["selected_tokens_only"] and not call["output_leak"]
                and call["reply_provider"] == provider for call in snapshot["calls"]),
            "Unsafe or wrong-provider remote invocation")
    other = "claude" if provider == "openai" else "openai"
    other_path = "jcode/" + FILES[other]
    require(snapshot["stores"].get(other_path) == baseline["stores"][other_path],
            "Other-provider remote source changed")
    selected = "jcode/" + FILES[provider]
    if imported:
        store = snapshot["stores"].get(selected, {})
        require(store.get("mode") == 0o600 and store.get("tokens") == expected[provider],
                "Selected import missing, changed, or not private0600")
        require(snapshot["states"].get(provider) == "available", "Real auth status did not see imported configuration")
    else:
        require(selected not in snapshot["stores"] and snapshot["states"].get(provider) == "not_configured",
                "Cancellation transferred credentials or changed remote configuration")


def run_provider(config, provider, root, env, local_before, expected):
    config = dict(config, OWNER=uuid.uuid4().hex)
    created = remote_control(config, "create", provider=provider, expected=expected,
                             executable=config["EXECUTABLE"], wrapper=remote_common() + REMOTE_WRAPPER)
    config.update(ROOT=created["root"], REMOTE_BINARY=created["wrapper"], SERVER_SOCKET=created["socket"])
    print(json.dumps({"isolated_remote_root": config["ROOT"], "server_socket": config["SERVER_SOCKET"],
                      "owner": config["OWNER"], "cleanup": "coordinator owns private daemon/artifacts"}))
    try:
        baseline = remote_control(config, "inspect")
        assert_snapshot(baseline, provider, baseline, expected, False, 0)
        sentinel = "JCODE_IMPORT_CONTEXT_" + uuid.uuid4().hex
        with native.Bridge(config) as bridge:
            header = bridge.handshake()
            history = bridge.subscribe(header["working_dir"], "import-" + uuid.uuid4().hex)
            session_id = history["session_id"]
            bridge.send({"type": "message", "id": 103, "content": sentinel, "images": [], "no_reply": True})
            bridge.until(lambda event: event.get("type") == "context_message_added" and event.get("id") == 103)
        after_import = None
        for action in ("picker_cancel", "filtered_cancel", "arrow_cancel", "cancel", "import", "repeat"):
            print(f"CHECK {provider} {action}", flush=True)
            # Fresh TUI prevents an old success/error repaint satisfying this step.
            with ImportPTY(config, env, root, session_id) as tui:
                tui.wait(f"SSH {config['HOST']}")
                tui.wait(sentinel)
                cancelling = action.endswith("cancel")
                if action in ("picker_cancel", "filtered_cancel"):
                    mark = tui.choose_import(provider, imports_only=action == "filtered_cancel")
                else:
                    mark = tui.command("/login --import-local " + provider)
                tui.wait(CONFIRM.format(provider=provider, host=config["HOST"]), mark)
                pending = remote_control(config, "inspect")
                before_count = 1 if action == "repeat" else 0
                assert_snapshot(pending, provider, baseline, expected, action == "repeat", before_count)
                require(scan_files(root, local_before) == local_before, "Picker/consent changed local source stores")
                require("-otter" not in native.visible(tui.output), "Picker exposed private account labels")
                if action == "arrow_cancel":
                    mark = tui.decline_with_arrows()
                else:
                    mark = tui.command("/cancel" if cancelling else
                                       ("yes" if action == "import" else "confirm"))
                marker = CANCELLED if cancelling else (SUCCESS.format(provider=provider)
                                                              if action == "import" else REFUSED)
                tui.wait(marker, mark)
                tui.quit()  # Checks real owned SSH children and native socket removal.
            snapshot = remote_control(config, "inspect")
            assert_snapshot(snapshot, provider, baseline, expected, not cancelling,
                            0 if cancelling else (1 if action == "import" else 2))
            require(scan_files(root, local_before) == local_before, "Local source stores changed")
            if action == "import":
                call = snapshot["calls"][-1]
                require(call["exit_code"] == 0 and call["reply_status"] == "imported", "Real CLI import did not succeed")
                after_import = snapshot["stores"]
            if action == "repeat":
                call = snapshot["calls"][-1]
                require(call["exit_code"] != 0 and call["reply_status"] == "error", "Repeated real CLI import did not refuse")
                require(snapshot["stores"] == after_import, "Refused import overwrote remote credentials")
            print(f"PASS {provider} {action}: selected-only stdin, source isolation, private output, child/socket cleanup")
        with native.Bridge(config) as bridge:
            bridge.handshake()
            history = bridge.subscribe(config["CWD"], "import-check-" + uuid.uuid4().hex, session_id)
            require(not TOKEN_RE.search(json.dumps(history).encode()), "Synthetic token in actual remote history")
        require(scan_files(root, local_before) == local_before, "Local source changed after reattach")
    finally:
        # Never claim remote cleanup: persistent daemons are the coordinator's.
        try:
            snapshot = remote_control(config, "inspect")
            print(json.dumps({"isolated_remote_root": config["ROOT"], "owner": config["OWNER"],
                              "server_socket": config["SERVER_SOCKET"], "processes": snapshot["processes"]}))
        except Exception:
            print("Remote identity inspection failed; use previously reported exact private root/socket for cleanup")


def run_acceptance(config):
    require(sys.platform.startswith("linux"), "Import acceptance requires Linux /proc")
    with tempfile.TemporaryDirectory(prefix="jcode-ssh-import-", dir=os.environ.get("JCODE_SCRATCH_DIR")) as directory:
        root = Path(directory)
        for name in ("home", "jcode", "runtime"):
            (root / name).mkdir(mode=0o700)
        expected = {}
        for provider, name in FILES.items():
            store, _ = fixture(provider)
            data = json.dumps(store).encode()
            path = root / "jcode" / name
            path.write_bytes(data)
            path.chmod(0o600)
            expected[provider] = token_hashes(data)
        local_before = scan_files(root, {"jcode/" + name for name in FILES.values()})
        env = isolated_env(root)
        for key in ("PATH", "LOGNAME", "SSH_AUTH_SOCK", "SSH_AGENT_PID"):
            if key in os.environ:
                env[key] = os.environ[key]
        for provider in FILES:
            run_provider(config, provider, root, env, local_before, expected)
