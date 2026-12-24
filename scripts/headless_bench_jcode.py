# Purpose: Measure one isolated jcode daemon with N headless sessions.
# Invariants: The daemon uses its own home and sockets and is stopped at the end.
# Outbound module/file tree:
# scripts/headless_bench_jcode.py
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: socket [runtime]
# ├── external: subprocess [runtime]
# ├── external: tempfile [runtime]
# ├── external: threading [runtime]
# ├── external: time [runtime]
# ├── scripts/bench_memory_cli.py
# └── scripts/headless_bench_turns.py
"""Measure one isolated jcode daemon with N headless sessions."""

from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path

from bench_memory_cli import sum_tree_pss, terminate_pgroup, wait_for_socket

from headless_bench_turns import log, TURNS

# ---------------------------------------------------------------------------
# jcode
# ---------------------------------------------------------------------------

def debug_cmd(sock_path: str, cmd: str, session_id: str | None = None, timeout: float = 600) -> str:
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(timeout)
    sock.connect(sock_path)
    req = {"type": "debug_command", "id": 1, "command": cmd}
    if session_id:
        req["session_id"] = session_id
    sock.sendall((json.dumps(req) + "\n").encode())
    data = b""
    deadline = time.time() + timeout
    while time.time() < deadline:
        chunk = sock.recv(1 << 20)
        if not chunk:
            break
        data += chunk
        # Responses are newline-delimited; skip non-final events.
        while b"\n" in data:
            line, data = data.split(b"\n", 1)
            if not line.strip():
                continue
            resp = json.loads(line)
            if resp.get("type") in (None, "debug_response") or "ok" in resp:
                sock.close()
                if not resp.get("ok", False):
                    raise RuntimeError(f"{cmd[:40]}: {resp.get('error') or resp.get('output')}")
                return resp.get("output", "")
    sock.close()
    raise TimeoutError(cmd[:40])


def run_jcode(sessions: int, turns: int, cwd: str, model: str, memory: bool) -> dict:
    jcode = os.environ.get("JCODE_BENCH_BIN") or shutil.which("jcode") or str(Path.home() / ".local/bin/jcode")
    temp_root = tempfile.mkdtemp(prefix="jcode-headless-bench-")
    home = Path(temp_root) / "home"
    run = Path(temp_root) / "run"
    home.mkdir()
    run.mkdir()
    real = Path.home() / ".jcode"
    for name in ("auth.json", "anthropic-auth.json", "openai-auth.json", "config.toml", "models"):
        if (real / name).exists():
            (home / name).symlink_to(real / name)
    env = os.environ.copy()
    env.update(
        {
            "JCODE_HOME": str(home),
            "JCODE_RUNTIME_DIR": str(run),
            "JCODE_TEMP_SERVER": "1",
            "JCODE_SERVER_OWNER_PID": str(os.getpid()),
            "JCODE_NO_TELEMETRY": "1",
            "JCODE_DEBUG_CONTROL": "1",
            "JCODE_MEMORY_ENABLED": "1" if memory else "0",
            "JCODE_EMBEDDING_IDLE_UNLOAD_SECS": "86400",
        }
    )
    main_sock = str(run / "bench.sock")
    dbg_sock = str(run / "bench-debug.sock")
    server = subprocess.Popen(
        [jcode, "--no-update", "--no-selfdev", "serve", "--socket", main_sock],
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=open(Path(temp_root) / "server.log", "w"),
        preexec_fn=os.setsid,
    )
    pgid = os.getpgid(server.pid)
    samples = []
    try:
        if not wait_for_socket(dbg_sock, 30):
            raise RuntimeError("jcode debug socket not ready")
        ids = []
        for _ in range(sessions):
            out = debug_cmd(dbg_sock, f"create_session:{cwd}", timeout=120)
            sid = json.loads(out)["session_id"]
            if model:
                debug_cmd(dbg_sock, f"set_model:{model}", sid, timeout=60)
            ids.append(sid)
        if memory:
            # Builds compiled with the optional local embedding stack keep the
            # shared model resident for the whole run (worst case). Default
            # builds recall memories remotely, so this is a recorded no-op.
            load = json.loads(debug_cmd(dbg_sock, "embeddings:load", timeout=120))
            embeddings_status = load.get("status") if load.get("status") == "loaded" else load.get("error")
        else:
            embeddings_status = "memory disabled"
        time.sleep(1.0)
        samples.append(("idle", *sum_tree_pss([server.pid], [pgid])))
        log(f"jcode sessions={sessions} idle pss={samples[-1][1]} MB")
        errors: list[str] = []
        for t in range(turns):
            prompt = TURNS[t % len(TURNS)]

            def one(sid: str) -> None:
                try:
                    debug_cmd(dbg_sock, f"message:{prompt}", sid, timeout=600)
                except Exception as exc:  # noqa: BLE001
                    errors.append(f"turn {t + 1} {sid[:16]}: {exc}")

            threads = [threading.Thread(target=one, args=(sid,)) for sid in ids]
            for th in threads:
                th.start()
            for th in threads:
                th.join()
            time.sleep(1.0)
            samples.append((f"turn{t + 1}", *sum_tree_pss([server.pid], [pgid])))
            log(f"jcode sessions={sessions} turn {t + 1} pss={samples[-1][1]} MB")
        version = subprocess.run([jcode, "--version"], capture_output=True, text=True).stdout.strip()
        checks = {"embeddings": embeddings_status}
        dump_dir = os.environ.get("JCODE_BENCH_MEMORY_DUMP")
        if dump_dir:
            try:
                Path(dump_dir).mkdir(parents=True, exist_ok=True)
                (Path(dump_dir) / f"server-memory-{sessions}.json").write_text(
                    debug_cmd(dbg_sock, "server:memory", timeout=60))
            except Exception as exc:  # noqa: BLE001
                checks["memory_dump_error"] = str(exc)[:200]
        try:
            hist = json.loads(debug_cmd(dbg_sock, "history", ids[0], timeout=30))
            checks["history_messages"] = len(hist) if isinstance(hist, list) else None
            # Rendered history emits one role="tool" row per executed tool call.
            checks["tool_uses"] = sum(1 for m in hist if isinstance(m, dict) and m.get("role") == "tool") \
                if isinstance(hist, list) else None
            checks["last_response"] = debug_cmd(dbg_sock, "last_response", ids[0], timeout=30)[:200]
        except Exception as exc:  # noqa: BLE001
            checks["error"] = str(exc)[:200]
        return {"tool": "jcode (memory on)" if memory else "jcode", "sessions": sessions,
                "samples": samples, "errors": errors, "version": version, "checks": checks}
    finally:
        terminate_pgroup(pgid)
        shutil.rmtree(temp_root, ignore_errors=True)
