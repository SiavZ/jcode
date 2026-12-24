#!/usr/bin/env python3
# Purpose: Test the login acceptance harness offline and start the live run when it is enabled.
# Invariants: Without the explicit opt-in no process starts and no network is used.
# Outbound module/file tree:
# tests/test_native_ssh_login.py
# ├── external: ast [test]
# ├── external: base64 [test]
# ├── external: contextlib [test]
# ├── external: hashlib [test]
# ├── external: inspect [test]
# ├── external: io [test]
# ├── external: json [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: struct [test]
# ├── external: subprocess [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: termios [test]
# ├── external: time [test]
# ├── external: unittest [test]
# ├── external: urllib [test]
# ├── tests/native_ssh_login/acceptance.py
# ├── tests/native_ssh_login/login_pty.py
# ├── tests/native_ssh_login/remote.py
# ├── tests/native_ssh_login/remote_scripts.py
# └── tests/test_native_ssh_cli.py
"""Opt-in real local PTY -> native SSH -> remote scriptable /login acceptance.

Run offline: python3 tests/test_native_ssh_login.py --self-test
Run live only after the coordinator deploys matching binaries:
  JCODE_NATIVE_SSH_LOGIN=1 \\
  JCODE_NATIVE_SSH_BINARY=/absolute/local/jcode \\
  JCODE_NATIVE_SSH_HOST=explicit-verified-ec2-alias \\
  JCODE_NATIVE_SSH_CWD=/home/ubuntu/jcode \\
  JCODE_NATIVE_SSH_LOGIN_REMOTE_EXECUTABLE=/absolute/remote/ELF/jcode \\
    python3 tests/test_native_ssh_login.py

No opt-in means no subprocess or network access. No builds, AWS API, installation,
SSH configuration edits, browser opening, OAuth completion, or model prompts.
The remote executable MUST be an actual ELF, not a wrapper that could reset HOME.
We create our own private wrapper under ~/.cache/jcode-login-acceptance/, with an
empty HOME, JCODE_HOME, runtime and explicit private server socket. The wrapper
executes the real CLI and rejects every completion except a synthetic localhost
callback whose state demonstrably differs from the remote pending state. It also
sets a closed loopback HTTP proxy as defense in depth, not as packet-capture proof.

Acceptance contract agreed with the TUI/CLI implementers:
* /login shows the shared inline Login picker with remote provider status and
  explicit local-import choices. Arrow keys/filter/Enter navigate, Esc cancels.
* A genuinely empty remote HOME offers Yes/No import onboarding on each fresh
  attach. Yes opens the import chooser only, default No opens the full catalog.
  Canceling either path creates no credentials or pending OAuth state.
* /login openai shows the exact real VM-generated URL. Its state/PKCE challenge
  match the VM pending file, whose verifier is never returned to this machine.
* /login claude begins and cancels only. Legacy Claude puts its verifier in URL
  state, so that URL necessarily reaches the private in-memory PTY buffer. It is
  never printed or persisted by the harness. The VM audits only its hash/length
  and checks its PKCE challenge locally. The OpenAI verifier guarantee does NOT
  apply to Claude. All Claude completion inputs are refused by the wrapper.
* A synthetic callback reaches the real CLI via stdin, fails at state validation
  before token exchange, and never enters session/prompt history or log files.
* /cancel removes only the attempt's flow-id pending file. A seeded legacy pending
  file remains byte-for-byte unchanged. Errors never fall back to local login.
* /quit reaps owned SSH processes and private local adapter sockets.

The isolated remote daemon and context-only session are retained as acceptance
artifacts. Exact root/socket/observed PID + start-time identities are reported for
coordinator cleanup. Failure cleanup only removes pending state in OUR fresh root.
Raw PTY output, PKCE verifiers, callback input, and credentials are never printed.
"""

import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import termios
import time
import unittest
from unittest import mock
from urllib.parse import parse_qs, urlencode, urlsplit

from native_ssh_login.acceptance import run_acceptance
from native_ssh_login.login_pty import LoginPTY
from native_ssh_login.remote import (
    CANCEL_COMPLETE, CREDENTIAL_NAMES, INVALID_CODE_PREFIX, PREFIX, assert_local_clean, configured,
    invalid_callback, private_url_match, remote_control, require, verify_prompt, wait_remote_call,
)
from native_ssh_login.remote_scripts import REMOTE_CONTROL, REMOTE_WRAPPER
import test_native_ssh_cli as native


class HarnessSelfTests(unittest.TestCase):
    def test_wait_repaints_until_an_async_marker_is_visible(self):
        tui = object.__new__(LoginPTY)
        tui.output, tui.pump = bytearray(), mock.Mock()
        tui.process = mock.Mock()
        tui.process.poll.return_value = None
        repaints = []

        def repaint():
            repaints.append(True)
            if len(repaints) == 2:
                tui.output.extend(b"delayed picker ready")

        tui.repaint = repaint
        clock = iter(value / 4 for value in range(100))
        with mock.patch.object(time, "monotonic", side_effect=lambda: next(clock)):
            self.assertIn("delayed picker ready", tui.wait("delayed picker ready", timeout=10))
        self.assertEqual(len(repaints), 2)

    def test_cancel_waits_are_unique_and_scenarios_use_fresh_ptys(self):
        import ast
        import inspect
        tree = ast.parse(inspect.getsource(run_acceptance))
        calls = [node for node in ast.walk(tree) if isinstance(node, ast.Call)]
        ptys = [node for node in calls if isinstance(node.func, ast.Name) and node.func.id == "LoginPTY"]
        self.assertEqual(len(ptys), 4)  # Startup loop plus three OAuth/error scenarios.
        waits = [node for node in calls if isinstance(node.func, ast.Attribute) and node.func.attr == "wait"]
        self.assertEqual(sum(isinstance(node.args[0], ast.Name) and node.args[0].id == "CANCEL_COMPLETE"
                             for node in waits), 3)
        self.assertFalse(any(isinstance(node.args[0], ast.Constant) and node.args[0].value == "SSH login cancelled"
                             for node in waits))
        self.assertNotIn(CANCEL_COMPLETE, "SSH login cancelled. No authorization was started.")
        self.assertNotIn(CANCEL_COMPLETE, "SSH login cancelled locally, but remote cleanup could not be confirmed.")

    def test_startup_choice_waits_for_offer_and_never_confirms_transfer(self):
        for accept in (False, True):
            tui = object.__new__(LoginPTY)
            tui.master, tui.output = 123, bytearray()
            tui.config = {"HOST": "test-remote"}
            tui.pump, tui.wait, tui.repaint = mock.Mock(), mock.Mock(), mock.Mock()
            with mock.patch("os.write") as write:
                tui.choose_startup_import(accept)
            write.assert_called_once_with(123, b"yes\r" if accept else b"\r")
            self.assertEqual(tui.wait.call_args_list[0].args,
                             ("No logins are configured on test-remote. Import a local login first?",))
            self.assertEqual(tui.wait.call_args_list[1].args, ("Login on test-remote:", 0))
            tui.wait.side_effect = AssertionError("No real startup offer")
            with mock.patch("os.write") as write, self.assertRaises(AssertionError):
                tui.choose_startup_import(accept)
            write.assert_not_called()

    def test_catalog_checks_filter_without_selecting_authentication(self):
        tui = object.__new__(LoginPTY)
        tui.master, tui.output = 123, bytearray()
        tui.pump, tui.wait, tui.repaint = mock.Mock(), mock.Mock(), mock.Mock()
        with mock.patch("os.write") as write:
            tui.check_catalog_choices()
        payloads = [call.args[1] for call in write.call_args_list]
        self.assertEqual(payloads, [
            b"\x1b[200~openai api\x1b[201~", b"\x1b",
            b"\x1b[200~copilot\x1b[201~", b"\x1b",
            b"\x1b[200~import local\x1b[201~", b"\x1b",
        ])
        self.assertNotIn(b"\r", b"".join(payloads))

    def test_repaint_uses_kernel_resize_without_terminal_input(self):
        tui = object.__new__(LoginPTY)
        tui.master, tui.pump = 123, mock.Mock()
        with mock.patch("fcntl.ioctl") as resize, mock.patch("os.write") as write:
            tui.repaint()
        self.assertEqual([call.args for call in resize.call_args_list], [
            (123, termios.TIOCSWINSZ, struct.pack("HHHH", 60, 599, 0, 0)),
            (123, termios.TIOCSWINSZ, struct.pack("HHHH", 60, 600, 0, 0)),
        ])
        self.assertEqual(tui.pump.call_count, 2)
        write.assert_not_called()

    def exercise_wrapper(self, root, flags, payload=b"", result=None, provider="openai"):
        argv = ["remote-jcode", "login", "--provider", provider, "--flow-id", "test-flow", *flags]
        result = result or subprocess.CompletedProcess([], 1, b"", b"OAuth state mismatch")
        stdout, stderr = io.BytesIO(), io.BytesIO()
        with mock.patch.object(sys, "argv", argv), \
             mock.patch.object(sys, "stdin", mock.Mock(buffer=io.BytesIO(payload))), \
             mock.patch.object(sys, "stdout", mock.Mock(buffer=stdout)), \
             mock.patch.object(sys, "stderr", mock.Mock(buffer=stderr)), \
             mock.patch.object(os, "umask"), \
             mock.patch.object(os, "execve") as execute, \
             mock.patch.object(subprocess, "run", return_value=result) as run:
            with self.assertRaises(SystemExit) as exit_status:
                exec(compile(REMOTE_WRAPPER, "remote-wrapper", "exec"),
                     {"ROOT": str(root), "EXECUTABLE": "/unused-real-cli"})
        execute.assert_not_called()
        return exit_status.exception.code, run, stdout.getvalue()

    def test_remote_wrapper_forwards_only_mismatched_synthetic_stdin(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pending = root / "jcode" / "pending-login" / "flows" / "test-flow"
            pending.mkdir(parents=True)
            (pending / "openai.json").write_text(json.dumps({"login": {"state": "actual-remote-state"}}))
            callback, code = invalid_callback({"state": "actual-remote-state"})
            status, run, _ = self.exercise_wrapper(root, ["--callback-url", "-"], callback.encode())
            self.assertEqual(status, 1)
            self.assertEqual(run.call_args.kwargs["input"], callback.encode())
            self.assertNotIn(code, repr(run.call_args.args))
            audit = (root / "login-audit.jsonl").read_text()
            self.assertNotIn(code, audit)
            self.assertTrue(json.loads(audit)["state_mismatch"])
            self.assertTrue(json.loads(audit)["mismatch_verified"])
            env = run.call_args.kwargs["env"]
            self.assertEqual(env["JCODE_HOME"], str(root / "jcode"))
            self.assertEqual(env["HOME"], str(root / "home"))
            self.assertEqual(env["JCODE_NO_BROWSER"], "1")

    def test_remote_wrapper_refuses_matching_state_real_code_and_inline_secrets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pending = root / "jcode" / "pending-login" / "flows" / "test-flow"
            pending.mkdir(parents=True)
            (pending / "openai.json").write_text(json.dumps({"login": {"state": "actual-remote-state"}}))
            cases = [
                (["--callback-url", "-"], b"http://localhost:1455/auth/callback?code=JCODE_SSH_LOGIN_INVALID_test&state=actual-remote-state"),
                (["--callback-url", "-"], b"http://localhost:1455/auth/callback?code=real-auth-code&state=wrong"),
                (["--callback-url", "secret-inline"], b""),
                (["--auth-code", "-"], b""),
                (["--complete"], b""),
            ]
            for flags, payload in cases:
                with self.subTest(flags=flags):
                    status, run, _ = self.exercise_wrapper(root, flags, payload)
                    self.assertEqual(status, 93)
                    run.assert_not_called()
            self.assertFalse((root / "login-audit.jsonl").exists())

    def test_injected_failure_records_completion_without_persisting_stderr(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "fail-next-login").write_text("sensitive-stderr-marker")
            status, run, _ = self.exercise_wrapper(root, ["--print-auth-url"])
            self.assertEqual(status, 72)
            run.assert_not_called()
            self.assertFalse((root / "fail-next-login").exists())
            audit = (root / "login-audit.jsonl").read_text()
            self.assertNotIn("sensitive-stderr-marker", audit)
            self.assertEqual(json.loads(audit)["operation"], "injected_start_failure")

    def test_claude_begin_audits_only_url_hash_and_vm_pkce_match(self):
        import base64
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            pending = root / "jcode" / "pending-login" / "flows" / "test-flow"
            pending.mkdir(parents=True)
            verifier = "synthetic-claude-verifier-never-print"
            challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
            (pending / "claude.json").write_text(json.dumps({"login": {"verifier": verifier}}))
            url = "https://claude.ai/oauth/authorize?" + urlencode({"code_challenge": challenge, "state": verifier})
            response = json.dumps({"auth_url": url}).encode()
            status, run, stdout = self.exercise_wrapper(root, ["--print-auth-url"],
                result=subprocess.CompletedProcess([], 0, response, b""), provider="claude")
            self.assertEqual(status, 0)
            self.assertEqual(stdout, response)
            audit = (root / "login-audit.jsonl").read_text()
            self.assertNotIn(verifier, audit)
            self.assertNotIn(url, audit)
            record = json.loads(audit)
            self.assertNotIn("auth_url", record)
            self.assertTrue(record["pkce_matches"] and record["legacy_state_is_verifier"])
            self.assertEqual(private_url_match("before " + url + " after", record), url)
            self.assertIsNone(private_url_match("https://claude.ai/wrong", record))
            self.assertEqual(run.call_args.kwargs["input"], b"")

    def test_claude_completion_is_unconditionally_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            for flags in (["--callback-url", "-"], ["--callback-url=anything"],
                          ["--auth-code", "-"], ["--complete"]):
                with self.subTest(flags=flags):
                    status, run, _ = self.exercise_wrapper(Path(directory), flags,
                        payload=b"must-not-reach-cli", provider="claude")
                    self.assertEqual(status, 93)
                    run.assert_not_called()

    def test_claude_cancel_runs_actual_cli_without_completion_payload(self):
        with tempfile.TemporaryDirectory() as directory:
            status, run, _ = self.exercise_wrapper(Path(directory), ["--cancel"],
                result=subprocess.CompletedProcess([], 0, b'{"status":"cancelled"}', b""), provider="claude")
            self.assertEqual(status, 0)
            self.assertEqual(run.call_args.kwargs["input"], b"")
            audit = json.loads((Path(directory) / "login-audit.jsonl").read_text())
            self.assertEqual((audit["provider"], audit["operation"]), ("claude", "cancel"))

    def test_remote_error_wait_ignores_previous_callback_failure(self):
        tui = mock.Mock()
        tui.process.poll.return_value = None
        old = {"calls": [{"operation": "callback_stdin", "exit_code": 1}]}
        new = {"calls": old["calls"] + [{"operation": "injected_start_failure", "exit_code": 72}]}
        with mock.patch.dict(os.environ, {}, clear=True), \
             mock.patch(wait_remote_call.__module__ + ".remote_control", side_effect=[old, new]) as control:
            self.assertEqual(wait_remote_call({}, tui, "injected_start_failure"), new)
        self.assertEqual(control.call_count, 2)
        self.assertEqual(tui.pump.call_count, 2)

    def test_remote_metadata_never_returns_verifier_and_detects_file_leaks(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "jcode-login-acceptance" / "run-test"
            pending = root / "jcode" / "pending-login" / "flows" / "test-flow"
            pending.mkdir(parents=True)
            (root / ".acceptance-owned").write_text("owner")
            (pending / "openai.json").write_text(json.dumps({"login": {
                "state": "remote-state", "verifier": "never-export-this-verifier",
                "redirect_uri": "http://localhost:1455/auth/callback"}}))
            (pending / "claude.json").write_text(json.dumps({"login": {
                "verifier": "claude-secret-verifier", "redirect_uri": "https://console.anthropic.com/oauth/code"}}))
            (root / "history.json").write_text("sensitive-callback-marker")
            request = {"operation": "inspect", "root": str(root), "owner": "owner",
                       "needles": ["sensitive-callback-marker"], "credential_names": sorted(CREDENTIAL_NAMES)}
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                exec(compile(REMOTE_CONTROL, "remote-control", "exec"), {"REQUEST": request})
            self.assertNotIn("never-export-this-verifier", output.getvalue())
            self.assertNotIn("claude-secret-verifier", output.getvalue())
            result = json.loads(output.getvalue())
            self.assertEqual(result["leaks"], ["history.json"])
            self.assertEqual(next(item for item in result["pending"] if item["provider"] == "openai")["state"], "remote-state")
            claude = next(item for item in result["pending"] if item["provider"] == "claude")
            self.assertNotIn("state", claude)
            with self.assertRaises(AssertionError):
                exec(compile(REMOTE_CONTROL, "remote-control", "exec"),
                     {"REQUEST": dict(request, operation="cleanup_pending", owner="wrong-owner")})
            self.assertTrue((pending / "openai.json").exists())

    def test_default_skip_never_starts_process(self):
        with mock.patch.dict(os.environ, {}, clear=True), mock.patch.object(subprocess, "run") as run:
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertIsNone(configured())
            run.assert_not_called()

    def test_existing_native_ssh_opt_in_does_not_enable_auth_effects(self):
        with mock.patch.dict(os.environ, {PREFIX + "HOST": "production"}, clear=True):
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertIsNone(configured())

    def test_missing_explicit_remote_elf_refused_offline(self):
        with mock.patch.dict(os.environ, {PREFIX + "LOGIN": "1"}, clear=True):
            with self.assertRaisesRegex(AssertionError, "absolute remote ELF"):
                configured()

    def test_invalid_callback_has_local_shape_but_never_matching_state(self):
        callback, code = invalid_callback({"state": "remote-state"})
        parsed = urlsplit(callback)
        query = parse_qs(parsed.query)
        self.assertEqual((parsed.scheme, parsed.hostname, parsed.path), ("http", "localhost", "/auth/callback"))
        self.assertTrue(code.startswith(INVALID_CODE_PREFIX))
        self.assertNotEqual(query["state"], ["remote-state"])

    def test_url_must_match_remote_pkce_state_and_flow_path(self):
        pending = {"mode": 0o600, "relative_path": "pending-login/flows/test-flow/openai.json",
                   "state": "remote-state", "challenge": "remote-challenge",
                   "redirect_uri": "http://localhost:1455/auth/callback"}
        call = {"flow_id": "test-flow", "auth_url": "https://auth.openai.com/oauth/authorize?" + urlencode({
            "state": pending["state"], "code_challenge": pending["challenge"],
            "redirect_uri": pending["redirect_uri"], "code_challenge_method": "S256"})}
        self.assertEqual(verify_prompt(pending, call), call["auth_url"])
        with self.assertRaisesRegex(AssertionError, "pending state"):
            verify_prompt(dict(pending, state="local-state"), call)
        with self.assertRaisesRegex(AssertionError, "private0600"):
            verify_prompt(dict(pending, mode=0o644), call)
        with self.assertRaisesRegex(AssertionError, "flow-id"):
            verify_prompt(dict(pending, relative_path="pending-login/openai.json"), call)

    def test_local_auth_and_prompt_history_leaks_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            assert_local_clean(root, ["sensitive-test"])
            path = root / "prompt-history.json"
            path.write_text("sensitive-test")
            with self.assertRaisesRegex(AssertionError, "Sensitive callback"):
                assert_local_clean(root, ["sensitive-test"])
            path.unlink()
            (root / "openai-auth.json").write_text("{}")
            with self.assertRaisesRegex(AssertionError, "local auth material"):
                assert_local_clean(root)

    def test_pty_rejects_arbitrary_model_prompts_before_any_write(self):
        with self.assertRaisesRegex(AssertionError, "non-inference"):
            LoginPTY.command(None, "please call a model")

    def test_remote_scripts_compile_without_running(self):
        compile("ROOT = '/unused'\nEXECUTABLE = '/unused'\n" + REMOTE_WRAPPER, "remote-wrapper", "exec")
        compile("REQUEST = {}\n" + REMOTE_CONTROL, "remote-control", "exec")

    def test_remote_control_uses_hardened_ssh_and_no_callback_in_argv(self):
        result = subprocess.CompletedProcess([], 0, b'{"cleaned":true}', b"")
        config = {"HOST": "test-host", "OWNER": "test-owner", "ROOT": "/isolated/root"}
        with mock.patch.object(subprocess, "run", return_value=result) as run:
            self.assertEqual(remote_control(config, "cleanup_pending"), {"cleaned": True})
        args, kwargs = run.call_args
        self.assertEqual(args[0], ["ssh", *native.SSH_FLAGS, "--", "test-host", "python3 -"])
        self.assertIn(b"test-owner", kwargs["input"])


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        unittest.main(argv=[sys.argv[0]], verbosity=2)
    else:
        require(len(sys.argv) == 1, "Usage: test_native_ssh_login.py [--self-test]")
        config = configured()
        if config:
            run_acceptance(config)
