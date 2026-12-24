#!/usr/bin/env python3
# Purpose: Test the credential import harness offline and start the live run when it is enabled.
# Invariants: Without the explicit opt-in no process starts and no network is used.
# Outbound module/file tree:
# tests/test_native_ssh_import.py
# ├── external: contextlib [test]
# ├── external: io [test]
# ├── external: json [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: subprocess [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: unittest [test]
# ├── tests/native_ssh_import/acceptance.py
# ├── tests/native_ssh_import/fixtures.py
# └── tests/native_ssh_import/remote_scripts.py
"""Opt-in real native TUI -> SSH credential import, synthetic managed stores ONLY.

Offline: python3 tests/test_native_ssh_import.py --self-test
Live, only after the coordinator builds/deploys matching binaries:
  JCODE_NATIVE_SSH_IMPORT=1 \
  JCODE_NATIVE_SSH_BINARY=/absolute/local/ELF/jcode \
  JCODE_NATIVE_SSH_IMPORT_REMOTE_EXECUTABLE=/absolute/remote/ELF/jcode \
  JCODE_NATIVE_SSH_HOST=explicit-verified-alias \
  JCODE_NATIVE_SSH_CWD=/absolute/remote/workspace \
    python3 tests/test_native_ssh_import.py

No opt-in means no subprocess/network. No Cargo, AWS, installation, personal
credential copying, OAuth, model turns, or provider validation. Local/remote HOME,
JCODE_HOME, runtime and config are fresh. Expiry is year 2100 and closed loopback
proxies block provider HTTP access (defense in depth, not packet-capture proof).
System SSH config/keys/agent remain available for the explicitly selected host.

Each provider gets its own isolated remote root with the OTHER provider seeded
independently on the VM. Bare /login and /login --import-local use the real shared
inline picker, exercising arrow and filter selection before canceling consent.
Cancellation, including highlighting Yes then selecting No with arrows, must
invoke no import and leave all remote
credentials unchanged. Confirmation must invoke the actual ELF's `auth import
--provider <id> --stdin --json`, write only the selected store with mode0600, and
leave both local stores and the remote other-provider store byte-identical.
Typed yes performs the selected synthetic import. Legacy confirm is retained
for the repeated attempt, which must refuse without overwrite. Real `auth status --json`
must see the selected configuration. A safety wrapper validates synthetic stdin,
then runs the real CLI, never a replacement auth service. Only hashes/booleans
are audited. Full tokens must not appear in argv, PTY, logs, history, or output.

PTY /quit checks reap owned SSH children and remove private adapter sockets.
Private persistent remote daemons/artifacts are retained for coordinator cleanup,
with root, owner, socket and kernel-observed PID/start-time identities reported.
No broad process killing or personal remote state cleanup is performed.
"""

import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

from native_ssh_import.acceptance import ImportPTY, assert_snapshot, configured, run_acceptance
from native_ssh_import.fixtures import (
    FILES, MAX_PAYLOAD, PREFIX, TOKEN_RE, check_payload, fixture, isolated_env, remote_common,
    scan_files, token_hashes,
)
from native_ssh_import.remote_scripts import REMOTE_CONTROL, REMOTE_WRAPPER


class HarnessSelfTests(unittest.TestCase):
    def test_unset_opt_in_never_spawns(self):
        with mock.patch.dict(os.environ, {}, clear=True), mock.patch("subprocess.run") as run, \
                mock.patch("subprocess.Popen") as popen, contextlib.redirect_stdout(io.StringIO()):
            self.assertIsNone(configured())
            run.assert_not_called()
            popen.assert_not_called()

    def test_explicit_opt_in_and_elf_required(self):
        with tempfile.TemporaryDirectory() as directory:
            fake = Path(directory) / "wrapper"
            fake.write_text("#!/bin/sh\nexit 0\n")
            fake.chmod(0o700)
            env = {PREFIX + "IMPORT": "1", PREFIX + "BINARY": str(fake), PREFIX + "HOST": "safe-alias",
                   PREFIX + "CWD": "/workspace", PREFIX + "IMPORT_REMOTE_EXECUTABLE": "/opt/jcode"}
            with mock.patch.dict(os.environ, env, clear=True), self.assertRaisesRegex(AssertionError, "actual ELF"):
                configured()

    def test_payload_is_selected_synthetic_and_bounded(self):
        for provider in FILES:
            _, envelope = fixture(provider)
            payload = json.dumps(envelope).encode()
            expected = token_hashes(payload)
            check_payload(payload, provider, expected)
            with self.assertRaises(AssertionError):
                check_payload(payload, provider, ["wrong-provider-hash"])
            with self.assertRaises(AssertionError):
                check_payload(b" " * (MAX_PAYLOAD + 1), provider, expected)
            key = "access_token" if provider == "openai" else "access"
            envelope["credential"][key] = "not-a-synthetic-credential"
            with self.assertRaises(AssertionError):
                check_payload(json.dumps(envelope).encode(), provider, expected)

    def test_scan_all_artifacts_and_exact_store_allowlist(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "jcode").mkdir()
            store, _ = fixture("openai")
            data = json.dumps(store).encode()
            path = root / "jcode/openai-auth.json"
            path.write_bytes(data)
            path.chmod(0o600)
            allowed = {"jcode/openai-auth.json"}
            observed = scan_files(root, allowed)
            self.assertEqual(observed["jcode/openai-auth.json"]["mode"], 0o600)
            (root / "transcript.json").write_bytes(data)
            with self.assertRaisesRegex(AssertionError, "leaked"):
                scan_files(root, allowed)
            (root / "transcript.json").unlink()
            (root / "lookalike-openai-auth.json").write_bytes(data)
            with self.assertRaises(AssertionError):
                scan_files(root, allowed)

    def test_isolation_does_not_inherit_credentials_or_proxy_bypass(self):
        with mock.patch.dict(os.environ, {"OPENAI_API_KEY": "must-not-copy", "NO_PROXY": "*", "HOME": "/personal"}):
            env = isolated_env("/private")
        self.assertNotIn("OPENAI_API_KEY", env)
        self.assertEqual(env["HOME"], "/private/home")
        self.assertEqual(env["NO_PROXY"], "")
        self.assertEqual(env["HTTPS_PROXY"], "http://127.0.0.1:9")

    def test_remote_sources_compile_without_network(self):
        for source in (REMOTE_WRAPPER, REMOTE_CONTROL):
            compile(remote_common() + source, "<remote-acceptance>", "exec")

    def exercise_wrapper(self, argv, payload, expected, result):
        # Only the harness boundary is mocked. No SSH or jcode process runs in
        # selftests, and no claims about Rust behavior are inferred from these.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "expected.json").write_text(json.dumps(expected))
            streams = [io.TextIOWrapper(io.BytesIO(value), encoding="utf-8", write_through=True)
                       for value in (payload, b"", b"")]
            try:
                with mock.patch.object(sys, "argv", ["wrapper", *argv]), \
                        mock.patch.object(sys, "stdin", streams[0]), \
                        mock.patch.object(sys, "stdout", streams[1]), \
                        mock.patch.object(sys, "stderr", streams[2]), \
                        mock.patch("os.umask"), mock.patch("os.execve") as execute, \
                        mock.patch("subprocess.run", return_value=result) as run:
                    with self.assertRaises(SystemExit) as stopped:
                        exec(remote_common() + REMOTE_WRAPPER,
                             {"ROOT": str(root), "EXECUTABLE": "/not-executed/jcode"})
                    execute.assert_not_called()
                output = streams[1].buffer.getvalue() + streams[2].buffer.getvalue()
                self.assertFalse(TOKEN_RE.search(output))
                records = [json.loads(line) for line in (root / "import-audit.jsonl").read_text().splitlines()]
                self.assertFalse(TOKEN_RE.search(json.dumps(records).encode()))
                if run.called:
                    self.assertFalse(TOKEN_RE.search(json.dumps(run.call_args.args).encode()))
                    self.assertTrue(run.call_args.kwargs["input"] == payload)
                return stopped.exception.code, records, run.call_count
            finally:
                for stream in streams:
                    stream.close()

    def test_wrapper_forwards_only_selected_stdin_and_preserves_refusal(self):
        for provider in FILES:
            _, envelope = fixture(provider)
            payload = json.dumps(envelope).encode()
            expected = {provider: token_hashes(payload)}
            argv = ["--no-update", "--no-selfdev", "auth", "import", "--provider", provider, "--stdin", "--json"]
            for code, status in ((0, "imported"), (1, "error")):
                result = subprocess.CompletedProcess([], code, json.dumps({"status": status, "provider": provider}).encode(), b"")
                exit_code, records, calls = self.exercise_wrapper(argv, payload, expected, result)
                self.assertEqual((exit_code, calls), (code, 1))
                self.assertEqual(records[0]["reply_status"], status)
                self.assertTrue(records[0]["selected_tokens_only"])

    def test_wrapper_refuses_oauth_overwrite_argv_leaks_and_wrong_provider(self):
        _, envelope = fixture("openai")
        payload = json.dumps(envelope).encode()
        token = envelope["credential"]["access_token"]
        expected = {"openai": token_hashes(payload), "claude": ["different"]}
        for argv in (["login", "--provider", "openai"],
                     ["auth", "import", "--provider", "openai", "--stdin", "--json", "--overwrite"],
                     ["auth", "import", "--provider", "openai", "--token", token],
                     ["auth", "import", "--provider", "claude", "--stdin", "--json"]):
            code, records, calls = self.exercise_wrapper(argv, payload, expected, None)
            self.assertEqual((code, calls), (93, 0))
            self.assertEqual(records, [{"operation": "guard_refusal"}])

    def test_wrapper_detects_secret_cli_output_without_forwarding(self):
        _, envelope = fixture("openai")
        payload = json.dumps(envelope).encode()
        result = subprocess.CompletedProcess([], 1, b"", envelope["credential"]["access_token"].encode())
        code, records, calls = self.exercise_wrapper(
            ["auth", "import", "--provider", "openai", "--stdin", "--json"],
            payload, {"openai": token_hashes(payload)}, result)
        self.assertEqual((code, calls), (94, 1))
        self.assertTrue(records[0]["output_leak"])

    def test_command_gate_forbids_prompts_and_oauth(self):
        tui = object.__new__(ImportPTY)
        for command in ("hello", "/login openai", "/login claude", "/login --import-local google"):
            with self.assertRaises(AssertionError):
                tui.command(command)

    def test_picker_navigation_uses_terminal_keys_and_never_confirms_copy(self):
        for provider in FILES:
            for imports_only in (False, True):
                tui = object.__new__(ImportPTY)
                tui.master, tui.output = 123, bytearray()
                tui.config = {"HOST": "test-remote"}
                tui.pump, tui.wait, tui.repaint = mock.Mock(), mock.Mock(), mock.Mock()
                with mock.patch("os.write") as write:
                    tui.choose_import(provider, imports_only)
                expected = [b"/login --import-local\r" if imports_only else b"/login\r"]
                label = "Import local " + ("OpenAI" if provider == "openai" else "Claude") + " login"
                expected.append(b"\x1b[200~" + label.encode() + b"\x1b[201~")
                expected.append(b"\r")
                self.assertEqual([call.args for call in write.call_args_list],
                                 [(123, value) for value in expected])
                self.assertEqual(tui.wait.call_count, 2)
                tui.repaint.assert_called_once_with()
                self.assertNotIn(b"confirm", b"".join(expected))
        tui = object.__new__(ImportPTY)
        with mock.patch("os.write") as write, self.assertRaises(AssertionError):
            tui.choose_import("google")
        write.assert_not_called()

    def test_arrow_decline_never_submits_highlighted_yes(self):
        tui = object.__new__(ImportPTY)
        tui.master, tui.output, tui.pump = 123, bytearray(), mock.Mock()
        with mock.patch("os.write") as write:
            tui.decline_with_arrows()
        self.assertEqual([call.args for call in write.call_args_list],
                         [(123, b"\x1b[A"), (123, b"\x1b[B\r")])

    def test_snapshot_detects_cancel_transfer_and_repeat_mutation(self):
        other = {"sha256": "other", "mode": 0o600, "tokens": ["other"]}
        baseline = {"stores": {"jcode/auth.json": other}, "calls": [], "starts": [],
                    "states": {"openai": "not_configured"}}
        assert_snapshot(baseline, "openai", baseline, {"openai": ["selected"]}, False, 0)
        bad = dict(baseline, stores={**baseline["stores"], "jcode/openai-auth.json": {}})
        with self.assertRaises(AssertionError):
            assert_snapshot(bad, "openai", baseline, {}, False, 0)
        bad = dict(baseline, starts=[{"provider": "openai"}])
        with self.assertRaises(AssertionError):
            assert_snapshot(bad, "openai", baseline, {}, False, 0)
        bad = dict(baseline, stores={"jcode/auth.json": {**other, "sha256": "changed"}})
        with self.assertRaises(AssertionError):
            assert_snapshot(bad, "openai", baseline, {}, False, 0)


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-test"]:
        unittest.main(argv=[sys.argv[0]], verbosity=2)
    elif len(sys.argv) != 1:
        sys.exit("Usage: test_native_ssh_import.py [--self-test]")
    else:
        try:
            configuration = configured()
            if configuration:
                run_acceptance(configuration)
        except Exception as error:
            # Never emit traceback/exception payloads from subprocess or JSON errors.
            print("FAIL native SSH import acceptance (" + type(error).__name__ + "); private output withheld", file=sys.stderr)
            sys.exit(1)
