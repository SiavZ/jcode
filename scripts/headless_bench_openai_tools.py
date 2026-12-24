# Purpose: Measure Codex, OpenCode and pi with N headless sessions.
# Invariants: Homes are temporary and every child process group is stopped.
# Outbound module/file tree:
# scripts/headless_bench_openai_tools.py
# ├── external: codex [runtime]
# ├── external: json [runtime]
# ├── external: opencode [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: pi [runtime]
# ├── external: select [runtime]
# ├── external: shutil [runtime]
# ├── external: socket [runtime]
# ├── external: subprocess [runtime]
# ├── external: threading [runtime]
# ├── external: time [runtime]
# ├── external: urllib [runtime]
# ├── scripts/bench_memory_cli.py
# └── scripts/headless_bench_turns.py
"""Measure Codex, OpenCode and pi with N headless sessions."""

from __future__ import annotations

import json
import os
import select
import shutil
import socket
import subprocess
import threading
import time
from pathlib import Path

from bench_memory_cli import sum_tree_pss, terminate_pgroup

from headless_bench_turns import log, TURNS

# ---------------------------------------------------------------------------
# Codex CLI, OpenCode, pi
# ---------------------------------------------------------------------------
#
# These tools are authenticated from jcode's own OpenAI OAuth account
# (~/.jcode/openai-auth.json) into a throwaway home, so the benchmark never
# touches the user's real ~/.codex, ~/.local/share/opencode or ~/.pi.


def resolve_bin(name: str, override: str | None) -> str:
    path = override or shutil.which(name)
    if not path:
        raise RuntimeError(f"{name} not found on PATH (pass --{name}-bin)")
    return path


def provision_openai_homes(root: Path, account: str | None) -> dict[str, dict[str, str]]:
    homes = {
        "codex": {"CODEX_HOME": str(root / "codex")},
        "opencode": {"XDG_DATA_HOME": str(root / "opencode"),
                     "XDG_CONFIG_HOME": str(root / "opencode-config"),
                     "XDG_STATE_HOME": str(root / "opencode-state")},
        "pi": {"PI_CODING_AGENT_DIR": str(root / "pi")},
    }
    if os.environ.get("OPENAI_API_KEY"):
        # API-key mode: every tool reads OPENAI_API_KEY from the environment.
        (root / "codex").mkdir(parents=True, exist_ok=True)
        key_auth = root / "codex" / "auth.json"
        key_auth.write_text(json.dumps({"auth_mode": "apikey", "OPENAI_API_KEY": os.environ["OPENAI_API_KEY"]}))
        key_auth.chmod(0o600)
        return homes
    data = json.loads((Path.home() / ".jcode" / "openai-auth.json").read_text())
    label = account or data.get("active_openai_account")
    acct = next(a for a in data["openai_accounts"] if a["label"] == label)

    def write(path: Path, obj: dict) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(obj))
        path.chmod(0o600)

    # Never copy the refresh token: a tool that uses it can end the user's real login.
    write(root / "codex" / "auth.json", {
        "auth_mode": "chatgpt", "OPENAI_API_KEY": None,
        "tokens": {"id_token": acct["id_token"], "access_token": acct["access_token"],
                   "refresh_token": "", "account_id": acct["account_id"]},
        "last_refresh": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    })
    oauth = {"type": "oauth", "access": acct["access_token"], "refresh": "",
             "expires": acct["expires_at"], "accountId": acct["account_id"]}
    write(root / "opencode" / "opencode" / "auth.json", {"openai": oauth})
    write(root / "pi" / "auth.json", {"openai-codex": oauth})
    return {
        "codex": {"CODEX_HOME": str(root / "codex")},
        "opencode": {"XDG_DATA_HOME": str(root / "opencode"),
                     "XDG_CONFIG_HOME": str(root / "opencode-config"),
                     "XDG_STATE_HOME": str(root / "opencode-state")},
        "pi": {"PI_CODING_AGENT_DIR": str(root / "pi")},
    }


class JsonLineProc:
    """A persistent child speaking newline-delimited JSON over stdio."""

    def __init__(self, argv: list[str], cwd: str, env: dict[str, str]):
        self.proc = subprocess.Popen(
            argv, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, preexec_fn=os.setsid, text=True, bufsize=1,
        )
        self.pgid = os.getpgid(self.proc.pid)
        self.buffer = b""
        self.tool_uses = 0
        self.last_result = ""

    def send(self, obj: dict) -> None:
        self.proc.stdin.write(json.dumps(obj) + "\n")
        self.proc.stdin.flush()

    def read_until(self, done, timeout: float = 600) -> str | None:
        deadline = time.time() + timeout
        # readline() would block past the deadline on a silent tool.
        stdout = self.proc.stdout.fileno()
        while (left := deadline - time.time()) > 0:
            if b"\n" not in self.buffer:
                if select.select([stdout], [], [], left)[0]:
                    chunk = os.read(stdout, 65536)
                    if not chunk:
                        return "process exited"
                    self.buffer += chunk
                continue
            line, self.buffer = self.buffer.split(b"\n", 1)
            try:
                ev = json.loads(line)
            except json.JSONDecodeError:
                continue
            verdict = done(ev)
            if verdict is not None:
                return verdict or None
        return "timeout"

    def close(self) -> None:
        try:
            self.proc.stdin.close()
        except Exception:
            pass
        terminate_pgroup(self.pgid)


class CodexSession(JsonLineProc):
    """`codex app-server` JSON-RPC: one process per session, like Codex's own headless clients."""

    def __init__(self, codex: str, cwd: str, env: dict[str, str], model: str):
        super().__init__([codex, "app-server"], cwd, env)
        self.next_id = 1
        self.request("initialize", {"clientInfo": {"name": "jcode-bench", "version": "1"}})
        self.send({"jsonrpc": "2.0", "method": "initialized"})
        res = self.request("thread/start", {"cwd": cwd, "model": model or None,
                                            "approvalPolicy": "never", "sandbox": "read-only"})
        self.thread_id = res["thread"]["id"]

    def request(self, method: str, params: dict) -> dict:
        rid = self.next_id
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params})
        out: dict = {}

        def done(ev: dict):
            if ev.get("id") == rid and "method" not in ev:
                if "error" in ev:
                    raise RuntimeError(f"codex {method}: {ev['error']}")
                out.update(ev.get("result") or {})
                return ""
            return None

        err = self.read_until(done, timeout=120)
        if err:
            raise RuntimeError(f"codex {method}: {err}")
        return out

    def turn(self, prompt: str, timeout: float = 600) -> str | None:
        rid = self.next_id
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": rid, "method": "turn/start", "params": {
            "threadId": self.thread_id, "input": [{"type": "text", "text": prompt}]}})

        def done(ev: dict):
            method = ev.get("method", "")
            if "id" in ev and method:
                # Server-initiated request (approval etc): decline so the turn continues.
                self.send({"jsonrpc": "2.0", "id": ev["id"], "result": {"decision": "decline"}})
                return None
            if ev.get("id") == rid and "error" in ev:
                return str(ev["error"])[:200]
            if method == "item/completed":
                item = (ev.get("params") or {}).get("item") or {}
                kind = item.get("type", "")
                if kind in ("commandExecution", "mcpToolCall", "fileChange", "webSearch"):
                    self.tool_uses += 1
                if kind == "agentMessage":
                    self.last_result = str(item.get("text"))[:200]
            if method == "turn/completed":
                turn = (ev.get("params") or {}).get("turn") or {}
                return "" if turn.get("status") in (None, "completed") else str(turn.get("error"))[:200]
            return None

        return self.read_until(done, timeout)


class PiSession(JsonLineProc):
    """`pi --mode rpc`: one process per session."""

    def __init__(self, pi: str, cwd: str, env: dict[str, str], model: str):
        provider = "openai" if os.environ.get("OPENAI_API_KEY") else "openai-codex"
        argv = [pi, "--mode", "rpc", "--no-session", "--provider", provider]
        if model:
            argv += ["--model", model]
        super().__init__(argv, cwd, env)

    def turn(self, prompt: str, timeout: float = 600) -> str | None:
        self.send({"type": "prompt", "message": prompt})

        def done(ev: dict):
            kind = ev.get("type")
            if kind == "response" and ev.get("success") is False:
                return str(ev.get("error"))[:200]
            if kind == "tool_execution_start":
                self.tool_uses += 1
            if kind == "agent_end":
                msgs = ev.get("messages") or []
                last = msgs[-1] if msgs else {}
                self.last_result = json.dumps(last)[:200]
                if last.get("stopReason") == "error" or last.get("errorMessage"):
                    return str(last.get("errorMessage") or "pi turn failed")[:200]
                return ""
            return None

        return self.read_until(done, timeout)


def run_stdio_tool(name: str, factory, sessions: int, turns: int) -> dict:
    procs = []
    samples = []
    errors: list[str] = []
    try:
        procs = [factory() for _ in range(sessions)]
        time.sleep(3.0)
        roots = [p.proc.pid for p in procs]
        pgids = [p.pgid for p in procs]
        samples.append(("idle", *sum_tree_pss(roots, pgids)))
        log(f"{name} sessions={sessions} idle pss={samples[-1][1]} MB")
        for t in range(turns):
            prompt = TURNS[t % len(TURNS)]

            def one(p) -> None:
                try:
                    err = p.turn(prompt)
                except Exception as exc:  # noqa: BLE001
                    err = str(exc)[:200]
                if err:
                    errors.append(f"turn {t + 1}: {err}")

            threads = [threading.Thread(target=one, args=(p,)) for p in procs]
            for th in threads:
                th.start()
            for th in threads:
                th.join()
            time.sleep(1.0)
            samples.append((f"turn{t + 1}", *sum_tree_pss(roots, pgids)))
            log(f"{name} sessions={sessions} turn {t + 1} pss={samples[-1][1]} MB")
        return {"tool": name, "sessions": sessions, "samples": samples, "errors": errors,
                "checks": {"tool_uses": procs[0].tool_uses, "last_response": procs[0].last_result}}
    finally:
        for p in procs:
            p.close()


def run_codex(sessions: int, turns: int, cwd: str, model: str, env: dict[str, str], binary: str) -> dict:
    result = run_stdio_tool("Codex CLI", lambda: CodexSession(binary, cwd, env, model), sessions, turns)
    result["version"] = subprocess.run([binary, "--version"], capture_output=True, text=True, env=env).stdout.strip()
    return result


def run_pi(sessions: int, turns: int, cwd: str, model: str, env: dict[str, str], binary: str) -> dict:
    result = run_stdio_tool("pi", lambda: PiSession(binary, cwd, env, model), sessions, turns)
    result["version"] = subprocess.run([binary, "--version"], capture_output=True, text=True, env=env).stdout.strip()
    return result


def http_json(method: str, url: str, body: dict | None = None, timeout: float = 600):
    import urllib.request

    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method, headers={"content-type": "application/json"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read()
    return json.loads(raw) if raw else None


def run_opencode(sessions: int, turns: int, cwd: str, model: str, env: dict[str, str], binary: str) -> dict:
    """One `opencode serve` server hosting N sessions, the same shape as jcode's daemon."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    server = subprocess.Popen(
        [binary, "serve", "--port", str(port), "--hostname", "127.0.0.1"], cwd=cwd, env=env,
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, preexec_fn=os.setsid,
    )
    pgid = os.getpgid(server.pid)
    samples = []
    errors: list[str] = []
    tool_uses = 0
    last = ""
    try:
        deadline = time.time() + 60
        while True:
            try:
                http_json("GET", f"{base}/session", timeout=5)
                break
            except Exception:
                if time.time() > deadline:
                    raise RuntimeError("opencode server not ready")
                time.sleep(0.25)
        ids = [http_json("POST", f"{base}/session", {})["id"] for _ in range(sessions)]
        time.sleep(1.0)
        samples.append(("idle", *sum_tree_pss([server.pid], [pgid])))
        log(f"opencode sessions={sessions} idle pss={samples[-1][1]} MB")
        model_ref = {"providerID": "openai", "modelID": model} if model else None
        for t in range(turns):
            prompt = TURNS[t % len(TURNS)]
            replies: dict[str, dict] = {}

            def one(sid: str) -> None:
                body = {"parts": [{"type": "text", "text": prompt}]}
                if model_ref:
                    body["model"] = model_ref
                try:
                    reply = http_json("POST", f"{base}/session/{sid}/message", body)
                    replies[sid] = reply or {}
                    err = (reply or {}).get("info", {}).get("error")
                    if err:
                        errors.append(f"turn {t + 1}: {str(err)[:200]}")
                except Exception as exc:  # noqa: BLE001
                    errors.append(f"turn {t + 1}: {exc}")

            threads = [threading.Thread(target=one, args=(sid,)) for sid in ids]
            for th in threads:
                th.start()
            for th in threads:
                th.join()
            first = replies.get(ids[0], {})
            parts = first.get("parts") or []
            texts = [p.get("text", "") for p in parts if p.get("type") == "text"]
            last = (texts[-1] if texts else last)[:200]
            time.sleep(1.0)
            samples.append((f"turn{t + 1}", *sum_tree_pss([server.pid], [pgid])))
            log(f"opencode sessions={sessions} turn {t + 1} pss={samples[-1][1]} MB")
        try:
            history = http_json("GET", f"{base}/session/{ids[0]}/message", timeout=30) or []
            tool_uses = sum(1 for m in history for p in (m.get("parts") or []) if p.get("type") == "tool")
        except Exception as exc:  # noqa: BLE001
            errors.append(f"history: {exc}")
        version = subprocess.run([binary, "--version"], capture_output=True, text=True, env=env).stdout.strip()
        return {"tool": "OpenCode", "sessions": sessions, "samples": samples, "errors": errors,
                "version": version, "checks": {"tool_uses": tool_uses, "last_response": last}}
    finally:
        terminate_pgroup(pgid)
