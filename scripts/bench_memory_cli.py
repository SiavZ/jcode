#!/usr/bin/env python3
# Purpose: Compare the process-tree memory of interactive coding CLIs.
# Invariants: Every process group it starts is stopped, also after an error.
# Outbound module/file tree:
# scripts/bench_memory_cli.py
# ├── external: argparse [runtime]
# ├── external: dataclasses [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: signal [runtime]
# ├── external: subprocess [runtime]
# ├── external: tempfile [runtime]
# ├── external: time [runtime]
# ├── scripts/bench_memory_processes.py
# ├── scripts/bench_memory_sessions.py
# └── scripts/bench_memory_tools.py
from __future__ import annotations

import argparse
import json
import os
import shutil
import signal
import subprocess
import tempfile
import time
from dataclasses import asdict, dataclass
from pathlib import Path

from bench_memory_tools import build_specs, ToolSpec
from bench_memory_sessions import launch_interactive, SessionLaunch, wait_for_socket
from bench_memory_processes import (
    collect_pattern_pids, has_env_entry, sum_tree_pss, sum_tree_rss, terminate_pgroup,
)
from bench_memory_sessions import reply_queries  # noqa: F401
from bench_memory_processes import collect_descendants  # noqa: F401

RUN_MARKER = "JCODE_MEMORY_BENCH_RUN"
DEFAULT_TIMEOUT_S = 20.0
DEFAULT_SETTLE_S = 1.0
DEFAULT_TOOLS = [
    "jcode_memory_off",
    "jcode_memory_on",
    "pi",
    "prime_agent",
    "codex",
    "opencode",
    "copilot_cli",
    "cursor_agent",
    "claude_code",
    "antigravity_cli",
]


@dataclass
class ToolRunResult:
    tool: str
    sessions: int
    pss_mb: float
    process_count: int
    version: str
    notes: list[str]


def version_for(spec: ToolSpec) -> str:
    proc = subprocess.run(spec.version_argv, capture_output=True, text=True, check=False)
    output = (proc.stdout + proc.stderr).strip().splitlines()
    return output[0] if output else f"exit {proc.returncode}"


def run_tool(spec: ToolSpec, sessions: int, cwd: Path, timeout_s: float, settle_s: float) -> ToolRunResult:
    notes: list[str] = []
    version = version_for(spec)
    launches: list[SessionLaunch] = []
    cleanup_pgids: list[int] = []
    temp_root: str | None = None
    try:
        if spec.jcode:
            temp_root = tempfile.mkdtemp(prefix="jcode-memory-bench-")
            env = os.environ.copy()
            if spec.env:
                env.update(spec.env)
            env["JCODE_HOME"] = os.path.join(temp_root, "home")
            env["JCODE_RUNTIME_DIR"] = os.path.join(temp_root, "run")
            env["JCODE_TEMP_SERVER"] = "1"
            env["JCODE_SERVER_OWNER_PID"] = str(os.getpid())
            os.makedirs(env["JCODE_HOME"], exist_ok=True)
            os.makedirs(env["JCODE_RUNTIME_DIR"], exist_ok=True)
            for auth_name in (
                "anthropic-auth.json",
                "openai-auth.json",
                "antigravity_oauth.json",
                "gemini_oauth.json",
                "config.toml",
            ):
                real_auth = Path.home() / ".jcode" / auth_name
                bench_auth = Path(env["JCODE_HOME"]) / auth_name
                if real_auth.exists() and not bench_auth.exists():
                    bench_auth.symlink_to(real_auth)
            if spec.name == "jcode_memory_on":
                real_models = Path.home() / ".jcode" / "models"
                bench_models = Path(env["JCODE_HOME"]) / "models"
                if real_models.exists() and not bench_models.exists():
                    bench_models.symlink_to(real_models)
            socket_path = os.path.join(env["JCODE_RUNTIME_DIR"], "bench.sock")
            server_proc = subprocess.Popen(
                [spec.argv[0], "--no-update", "--no-selfdev", "serve", "--socket", socket_path],
                cwd=str(cwd),
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                preexec_fn=os.setsid,
            )
            cleanup_pgids.append(os.getpgid(server_proc.pid))
            if not wait_for_socket(socket_path, timeout_s):
                raise RuntimeError("jcode server did not become ready")
            if spec.name == "jcode_memory_on":
                time.sleep(max(settle_s, 5.0))
            per_session_settle = max(settle_s, 2.0) if spec.name == "jcode_memory_on" else settle_s
            for _ in range(sessions):
                launches.append(
                    launch_interactive(
                        [spec.argv[0], "--no-update", "--no-selfdev", "--socket", socket_path],
                        cwd,
                        env,
                        timeout_s,
                        per_session_settle,
                    )
                )
                cleanup_pgids.append(launches[-1].pgid)
            root_pids = [server_proc.pid] + [launch.root_pid for launch in launches]
            sample_pgids = cleanup_pgids.copy()
        else:
            env = os.environ.copy()
            if spec.env:
                env.update(spec.env)
            env[RUN_MARKER] = str(os.getpid())
            for _ in range(sessions):
                launches.append(launch_interactive(spec.argv, cwd, env, timeout_s, settle_s))
                cleanup_pgids.append(launches[-1].pgid)
            root_pids = [launch.root_pid for launch in launches]
            sample_pgids = cleanup_pgids.copy()

        for idx, launch in enumerate(launches, start=1):
            if not launch.ready:
                notes.append(f"session {idx}: no meaningful screen content before timeout")
            elif launch.excerpt:
                notes.append(f"session {idx}: {launch.excerpt}")
        pss_mb, process_count = sum_tree_pss(root_pids, sample_pgids, spec.extra_proc_patterns)
        rss_mb = sum_tree_rss(root_pids, sample_pgids, spec.extra_proc_patterns)
        notes.append(f"rss_mb={rss_mb}")
        return ToolRunResult(
            tool=spec.name,
            sessions=sessions,
            pss_mb=pss_mb,
            process_count=process_count,
            version=version,
            notes=notes,
        )
    finally:
        for launch in launches:
            try:
                os.close(launch.master_fd)
            except Exception:
                pass
        for pgid in reversed(cleanup_pgids):
            terminate_pgroup(pgid)
        for pid in collect_pattern_pids(spec.extra_proc_patterns):
            # The user may have started the same tool meanwhile; leave that alone.
            if not has_env_entry(pid, f"{RUN_MARKER}={os.getpid()}"):
                continue
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        if temp_root:
            shutil.rmtree(temp_root, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Benchmark interactive CLI memory using process-tree PSS")
    parser.add_argument("--sessions", type=int, required=True)
    parser.add_argument("--tools", nargs="*", default=DEFAULT_TOOLS)
    parser.add_argument("--timeout", type=float, default=DEFAULT_TIMEOUT_S)
    parser.add_argument("--settle", type=float, default=DEFAULT_SETTLE_S)
    parser.add_argument("--cwd", default=os.getcwd())
    parser.add_argument("--json-out", default=None)
    args = parser.parse_args()

    specs = build_specs()
    for name in args.tools:
        running = collect_pattern_pids(specs[name].extra_proc_patterns)
        if running:
            parser.error(f"{name} is already running (pid {', '.join(map(str, sorted(running)))}); "
                         "stop it or leave it out of --tools")
    cwd = Path(args.cwd).resolve()
    results = []
    for name in args.tools:
        spec = specs[name]
        print(f"=== {name} ({args.sessions} session{'s' if args.sessions != 1 else ''}) ===", flush=True)
        result = run_tool(spec, args.sessions, cwd, args.timeout, args.settle)
        print(json.dumps(asdict(result), indent=2), flush=True)
        results.append(asdict(result))
    payload = {"cwd": str(cwd), "sessions": args.sessions, "results": results}
    if args.json_out:
        Path(args.json_out).write_text(json.dumps(payload, indent=2))
    else:
        print(json.dumps(payload, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
