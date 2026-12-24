# Purpose: Run the login, callback, error and cancel scenarios against one isolated remote root.
# Invariants: No real authorization is completed and no model turn is requested. Linux only.
# Outbound module/file tree:
# tests/native_ssh_login/acceptance.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: uuid [test]
# ├── tests/native_ssh_login/login_pty.py
# ├── tests/native_ssh_login/remote.py
# ├── tests/native_ssh_login/remote_scripts.py
# └── tests/test_native_ssh_cli.py
"""Live login acceptance scenarios against one isolated remote root."""

import json
import os
from pathlib import Path
import sys
import tempfile
import uuid

from native_ssh_login.login_pty import LoginPTY
from native_ssh_login.remote import (
    CANCEL_COMPLETE, CREDENTIAL_NAMES, assert_local_clean, inspect_remote, invalid_callback,
    remote_control, require, verify_prompt, wait_remote_call,
)
from native_ssh_login.remote_scripts import REMOTE_WRAPPER
import test_native_ssh_cli as native


def run_acceptance(config):
    require(sys.platform.startswith("linux"), "Login PTY acceptance needs Linux /proc")
    config = dict(config, OWNER=uuid.uuid4().hex)
    created = remote_control(config, "create", executable=config["EXECUTABLE"], wrapper=REMOTE_WRAPPER)
    config.update(ROOT=created["root"], REMOTE_BINARY=created["wrapper"],
                  SERVER_SOCKET=created["socket"], LEGACY_SHA256=created["legacy_sha256"])
    print(json.dumps({"isolated_remote_root": config["ROOT"], "server_socket": config["SERVER_SOCKET"],
                      "owner": config["OWNER"], "cleanup": "coordinator owns isolated daemon/artifacts"}))
    try:
        with tempfile.TemporaryDirectory(prefix="jcode-ssh-login-", dir=os.environ.get("JCODE_SCRATCH_DIR")) as root:
            root = Path(root)
            for name in ("home", "jcode", "runtime"):
                (root / name).mkdir(mode=0o700)
            env = {key: value for key, value in os.environ.items()
                   if key in {"PATH", "USER", "LOGNAME", "LANG", "LC_ALL", "SSH_AUTH_SOCK", "SSH_AGENT_PID"}}
            env.update(HOME=str(root / "home"), JCODE_HOME=str(root / "jcode"),
                       JCODE_RUNTIME_DIR=str(root / "runtime"), XDG_RUNTIME_DIR=str(root / "runtime"),
                       XDG_CONFIG_HOME=str(root / "home" / ".config"),
                       XDG_CACHE_HOME=str(root / "home" / ".cache"),
                       JCODE_NO_BROWSER="1", NO_BROWSER="1", BROWSER="/bin/false",
                       JCODE_NO_TELEMETRY="1", DO_NOT_TRACK="1", JCODE_WAKE_MODE="external",
                       TERM="xterm-256color", NO_COLOR="0")
            sentinel = "JCODE_SSH_LOGIN_CONTEXT_" + uuid.uuid4().hex
            instance = "ssh-login-acceptance-" + uuid.uuid4().hex
            with native.Bridge(config) as bridge:
                header = bridge.handshake()
                history = bridge.subscribe(header["working_dir"], instance)
                session_id = history["session_id"]
                bridge.send({"type": "message", "id": 103, "content": sentinel, "images": [], "no_reply": True})
                bridge.until(lambda event: event.get("type") == "context_message_added" and event.get("id") == 103)
            needles = []
            for accept in (True, False):
                with LoginPTY(config, env, root, session_id) as tui:
                    tui.wait(f"SSH {config['HOST']}")
                    tui.wait(sentinel)
                    tui.choose_startup_import(accept)
                    if not accept:
                        tui.check_catalog_choices()
                    snapshot = inspect_remote(config)
                    require(not snapshot["pending"] and not snapshot["credentials"]
                            and not snapshot["calls"], "Startup choice started authentication or copied credentials")
                    assert_local_clean(root)
                    mark = tui.command("/cancel")
                    tui.wait("No authorization was started.", mark)
                    tui.quit()
                print("PASS empty-host startup " + ("Yes opens import chooser" if accept else "default No opens catalog")
                      + ": no credentials, OAuth, or model turns")
            with LoginPTY(config, env, root, session_id) as tui:
                tui.wait(f"SSH {config['HOST']}")
                tui.wait(sentinel)
                tui.dismiss_startup_import()
                mark = tui.command("/login")
                tui.wait(f"Login on {config['HOST']}:", mark)
                tui.check_catalog_choices()
                require(not inspect_remote(config)["pending"], "Bare /login started OAuth before provider choice")
                mark = tui.command("/cancel")
                tui.wait("No authorization was started.", mark)

                mark = tui.command("/login openai-api")
                tui.wait(f"OpenAI API setup on {config['HOST']}", mark)
                tui.wait("no local credentials were accessed", mark)
                require(not inspect_remote(config)["pending"], "Unsupported API route started OAuth")

                mark = tui.command("/login openai")
                tui.wait("https://auth.openai.com/", mark)
                snapshot = inspect_remote(config)
                require(len(snapshot["pending"]) == 1, "Expected exactly one isolated pending OpenAI flow")
                pending = snapshot["pending"][0]
                starts = [call for call in snapshot["calls"] if call["operation"] == "start"]
                require(len(starts) == 1 and starts[0]["exit_code"] == 0, "Real remote CLI did not start OAuth")
                tui.wait(verify_prompt(pending, starts[0]), mark)
                assert_local_clean(root)
                print("PASS /login choices and actual VM-generated OAuth URL match remote private flow state")

                callback, code = invalid_callback(pending)
                needles += [callback, code]
                mark = tui.callback(callback, pending)
                tui.wait("SSH login failed", mark)
                require(code not in native.visible(tui.output), "Sensitive callback was displayed instead of masked")
                snapshot = inspect_remote(config, needles)
                completions = [call for call in snapshot["calls"] if call["operation"] == "callback_stdin"]
                require(len(completions) == 1 and completions[0]["exit_code"] != 0
                        and completions[0]["mismatch_verified"] and completions[0]["state_mismatch"],
                        "Synthetic stdin callback did not fail in the real CLI before token exchange")
                assert_local_clean(root, needles)
                mark = tui.command("/cancel")
                tui.wait(CANCEL_COMPLETE, mark)
                cancelled = inspect_remote(config, needles)
                require(not cancelled["pending"], "/cancel left owned remote pending OAuth state")
                require(any(call["operation"] == "cancel" and call["exit_code"] == 0
                            and call["flow_id"] == starts[0]["flow_id"] for call in cancelled["calls"]),
                        "/cancel did not invoke the real remote CLI for the same flow-id")
                print("PASS sensitive stdin callback refused at state check, no local auth/files, /cancel clears only owned flow")
                tui.quit()

            # Login display messages are not persisted into remote history.
            # Fresh real PTYs prevent old cancellation/error redraws from being
            # mistaken for the next operation's acknowledgement. Each /quit
            # still checks owned SSH children and native socket cleanup.
            with LoginPTY(config, env, root, session_id) as tui:
                tui.wait(f"SSH {config['HOST']}")
                tui.wait(sentinel)
                tui.dismiss_startup_import()
                mark = tui.command("/login not-a-provider")
                tui.wait("SSH login supports:", mark)
                require(not inspect_remote(config, needles)["pending"], "Unsupported provider created pending state")
                # Make the next actual SSH login subprocess fail. Do not replace
                # SSH, the local CLI, or the TUI with a mocked event source.
                error_marker = "DO_NOT_ECHO_REMOTE_AUTH_ERROR_" + uuid.uuid4().hex
                remote_control(config, "inject_failure", error_marker=error_marker)
                mark = tui.command("/login openai")
                wait_remote_call(config, tui, "injected_start_failure")
                tui.wait("SSH login failed", mark)
                require(error_marker not in native.visible(tui.output), "TUI exposed sensitive remote stderr")
                needles.append(error_marker)
                require(not inspect_remote(config, needles)["pending"], "Failed remote login left pending state")
                mark = tui.command("/cancel")
                tui.wait(CANCEL_COMPLETE, mark)
                tui.quit()

            with LoginPTY(config, env, root, session_id) as tui:
                tui.wait(f"SSH {config['HOST']}")
                tui.wait(sentinel)
                tui.dismiss_startup_import()
                # Claude initiation is network-free, but its legacy URL carries
                # its PKCE verifier in state. Keep that URL private and never
                # send ANY completion input, synthetic or otherwise, for Claude.
                mark = tui.command("/login claude")
                claude = wait_remote_call(config, tui, "start", provider="claude")
                starts = [call for call in claude["calls"]
                          if call["operation"] == "start" and call["provider"] == "claude"]
                require(len(starts) == 1 and starts[0]["exit_code"] == 0,
                        "Real remote Claude CLI did not begin authorization")
                call = starts[0]
                require(call.get("pkce_matches") and call.get("legacy_state_is_verifier"),
                        "Claude URL did not match its VM-side pending PKCE state")
                require(len(claude["pending"]) == 1 and claude["pending"][0]["mode"] == 0o600
                        and claude["pending"][0]["relative_path"] ==
                        f"pending-login/flows/{call['flow_id']}/claude.json",
                        "Claude pending state was not private and scoped to the attempt")
                private_url = tui.private_url(call, mark)
                needles.append(private_url)
                assert_local_clean(root, needles)
                inspect_remote(config, needles)
                mark = tui.command("/cancel")
                tui.wait(CANCEL_COMPLETE, mark)
                cancelled = inspect_remote(config, needles)
                require(not cancelled["pending"] and any(
                    entry["operation"] == "cancel" and entry["provider"] == "claude"
                    and entry["flow_id"] == call["flow_id"] and entry["exit_code"] == 0
                    for entry in cancelled["calls"]), "Claude /cancel did not remove its exact pending flow")
                print("PASS Claude begin/cancel, VM-side PKCE match, URL kept private; legacy Claude URL state contains verifier")
                tui.quit()

            assert_local_clean(root, needles)
            native.assert_no_local_transcript(root / "jcode", session_id, sentinel)
            with native.Bridge(config) as bridge:
                bridge.handshake()
                history = bridge.subscribe(header["working_dir"], instance, session_id)
                require(native.history_contains(history, sentinel), "Remote context was lost during login")
                require(not any(native.history_contains(history, needle) for needle in needles),
                        "Sensitive callback was persisted into remote transcript")
                require(not any(message.get("role") == "assistant" for message in history.get("messages", [])),
                        "Login acceptance unexpectedly produced an assistant/model turn")
                require(all(sentinel in json.dumps(message) for message in history.get("messages", [])
                            if message.get("role") == "user"),
                        "A login command was incorrectly submitted as a remote user/model turn")
            final = inspect_remote(config, needles)
            daemons = [process for process in final["processes"] if process["server"]]
            require(daemons, "Could not identify isolated daemon through its private socket")
            print("PASS remote errors redacted, no transcript leak, /quit reaps owned SSH and adapter sockets")
            print(json.dumps({"status": "passed", "host": config["HOST"], "session_id": session_id,
                              "remote_version": header["version"], "isolated_remote_root": config["ROOT"],
                              "server_socket": config["SERVER_SOCKET"], "daemon_identities": daemons,
                              "provider_turns_requested": 0, "oauth_completed": False,
                              "claude": "begin/cancel only; legacy verifier-bearing URL stays in private PTY memory",
                              "token_exchange": "refused by real CLI state validation before exchange"}))
    finally:
        # No server-stop command, directory deletion, or process kill remotely.
        # This can only clear our marked fresh root, including the legacy fixture.
        failing = sys.exc_info()[0] is not None
        try:
            state = remote_control(config, "inspect", needles=[], credential_names=sorted(CREDENTIAL_NAMES))
            print(json.dumps({"isolated_remote_root": config["ROOT"],
                              "server_socket": config["SERVER_SOCKET"],
                              "daemon_identities": state["processes"]}))
        except Exception:
            print("WARNING: could not identify isolated daemon. Coordinator must inspect reported root/socket.", file=sys.stderr)
        try:
            remote_control(config, "cleanup_pending")
        except Exception:
            if not failing:
                raise
            print("WARNING: isolated pending cleanup failed. Coordinator must clean the reported acceptance root.", file=sys.stderr)
