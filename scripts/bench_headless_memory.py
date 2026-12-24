#!/usr/bin/env python3
# Purpose: Compare the memory of N headless agent sessions per coding tool.
# Invariants: Every tool runs the same turns and results are printed as JSON.
# Outbound module/file tree:
# scripts/bench_headless_memory.py
# ├── external: argparse [runtime]
# ├── external: claude [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: signal [runtime]
# ├── external: subprocess [runtime]
# ├── external: sys [runtime]
# ├── external: tempfile [runtime]
# ├── external: threading [runtime]
# ├── external: time [runtime]
# ├── scripts/bench_memory_cli.py
# ├── scripts/headless_bench_jcode.py
# ├── scripts/headless_bench_openai_tools.py
# └── scripts/headless_bench_turns.py
"""Headless multi-turn memory benchmark: jcode vs Claude Code.

Swarm workers run headless, so this measures what matters for swarms: total
PSS of every process involved after N concurrent headless sessions have each
completed K real model turns (including tool calls).

By default, jcode is benchmarked with memory disabled so the numbers reflect
normal user configuration. Pass `jcode_memory_on` explicitly to measure the
extra resident footprint of the optional memory stack.

jcode:  one isolated `jcode serve` daemon, N headless sessions created over the
debug socket, turns sent with `message:` commands.
Claude: N persistent `claude -p --input-format stream-json` processes, turns
        sent as stream-json user messages.

PSS is summed over each tool's full process tree (server/children/MCP, etc).
Auth and config are borrowed read-only from the real homes. Prompts are
read-only so the benchmark never modifies the working directory.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bench_memory_cli import sum_tree_pss, terminate_pgroup  # noqa: E402
from headless_bench_turns import log, TURNS  # noqa: E402
from headless_bench_jcode import run_jcode  # noqa: E402
from headless_bench_openai_tools import (  # noqa: E402
    provision_openai_homes, resolve_bin, run_codex, run_opencode, run_pi,
)


# ---------------------------------------------------------------------------
# Claude Code
# ---------------------------------------------------------------------------

class ClaudeSession:
    def __init__(self, claude: str, cwd: str, model: str):
        argv = [claude, "-p", "--input-format", "stream-json", "--output-format", "stream-json",
                "--verbose", "--permission-mode", "bypassPermissions"]
        if model:
            argv += ["--model", model]
        self.proc = subprocess.Popen(
            argv, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, preexec_fn=os.setsid, text=True, bufsize=1,
        )
        self.pgid = os.getpgid(self.proc.pid)
        self.tool_uses = 0
        self.last_result = ""

    def turn(self, prompt: str, timeout: float = 600) -> str | None:
        msg = {"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": prompt}]}}
        self.proc.stdin.write(json.dumps(msg) + "\n")
        self.proc.stdin.flush()
        deadline = time.time() + timeout
        while time.time() < deadline:
            line = self.proc.stdout.readline()
            if not line:
                return "claude exited"
            try:
                ev = json.loads(line)
            except json.JSONDecodeError:
                continue
            if ev.get("type") == "assistant":
                self.tool_uses += json.dumps(ev).count('"tool_use"')
            if ev.get("type") == "result":
                self.last_result = str(ev.get("result"))[:200]
                return None if not ev.get("is_error") else str(ev.get("result"))[:200]
        return "timeout"


def run_claude(sessions: int, turns: int, cwd: str, model: str) -> dict:
    claude = shutil.which("claude") or str(Path.home() / ".local/bin/claude")
    procs = [ClaudeSession(claude, cwd, model) for _ in range(sessions)]
    samples = []
    errors: list[str] = []
    try:
        time.sleep(3.0)
        roots = [p.proc.pid for p in procs]
        pgids = [p.pgid for p in procs]
        samples.append(("idle", *sum_tree_pss(roots, pgids)))
        log(f"claude sessions={sessions} idle pss={samples[-1][1]} MB")
        for t in range(turns):
            prompt = TURNS[t % len(TURNS)]

            def one(p: ClaudeSession) -> None:
                err = p.turn(prompt)
                if err:
                    errors.append(f"turn {t + 1}: {err}")

            threads = [threading.Thread(target=one, args=(p,)) for p in procs]
            for th in threads:
                th.start()
            for th in threads:
                th.join()
            time.sleep(1.0)
            samples.append((f"turn{t + 1}", *sum_tree_pss(roots, pgids)))
            log(f"claude sessions={sessions} turn {t + 1} pss={samples[-1][1]} MB")
        version = subprocess.run([claude, "--version"], capture_output=True, text=True).stdout.strip()
        return {"tool": "Claude Code", "sessions": sessions, "samples": samples,
                "errors": errors, "version": version,
                "checks": {"tool_uses": procs[0].tool_uses, "last_response": procs[0].last_result}}
    finally:
        for p in procs:
            try:
                p.proc.stdin.close()
            except Exception:
                pass
            terminate_pgroup(p.pgid)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--sessions", type=int, nargs="+", default=[1, 5, 10, 20])
    ap.add_argument("--turns", type=int, default=5)
    ap.add_argument("--tools", nargs="+", default=["jcode", "claude"])
    ap.add_argument("--jcode-model", default="claude-sonnet-4-6")
    ap.add_argument("--claude-model", default="claude-sonnet-4-6")
    ap.add_argument("--openai-model", default="gpt-5.4",
                    help="model for codex, opencode and pi (all use ChatGPT OAuth)")
    ap.add_argument("--openai-account", help="jcode OpenAI account label to borrow (default: active)")
    ap.add_argument("--codex-bin")
    ap.add_argument("--opencode-bin")
    ap.add_argument("--pi-bin")
    ap.add_argument("--cwd", default=os.getcwd())
    ap.add_argument("--json-out")
    args = ap.parse_args()

    results = []
    auth_root = Path(tempfile.mkdtemp(prefix="headless-bench-auth-"))
    homes: dict[str, dict[str, str]] = {}
    if {"codex", "opencode", "pi"} & set(args.tools):
        homes = provision_openai_homes(auth_root, args.openai_account)
    try:
        return run_all(args, results, homes)
    finally:
        shutil.rmtree(auth_root, ignore_errors=True)


def run_all(args, results: list, homes: dict[str, dict[str, str]]) -> int:
    for n in args.sessions:
        for tool in args.tools:
            if tool == "jcode":
                results.append(run_jcode(n, args.turns, args.cwd, args.jcode_model, memory=False))
            elif tool == "jcode_memory_on":
                results.append(run_jcode(n, args.turns, args.cwd, args.jcode_model, memory=True))
            elif tool == "jcode_memory_off":
                results.append(run_jcode(n, args.turns, args.cwd, args.jcode_model, memory=False))
            elif tool == "claude":
                results.append(run_claude(n, args.turns, args.cwd, args.claude_model))
            elif tool in ("codex", "opencode", "pi"):
                runner = {"codex": run_codex, "opencode": run_opencode, "pi": run_pi}[tool]
                binary = resolve_bin(tool, getattr(args, f"{tool}_bin"))
                env = dict(os.environ, **homes[tool])
                results.append(runner(n, args.turns, args.cwd, args.openai_model, env, binary))
            else:
                raise SystemExit(f"unknown tool: {tool}")
            print(json.dumps(results[-1]), flush=True)
    if args.json_out:
        Path(args.json_out).write_text(json.dumps(results, indent=2))
    return 0


if __name__ == "__main__":
    signal.signal(signal.SIGINT, signal.default_int_handler)
    raise SystemExit(main())
