#!/usr/bin/env python3
# Purpose: Profile how long and how much memory a jcode server or client start takes.
# Invariants: Every run uses a temporary home.
# Outbound module/file tree:
# scripts/profile_spawn.py
# ├── external: argparse [runtime]
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: statistics [runtime]
# ├── external: subprocess [runtime]
# ├── external: sys [runtime]
# └── scripts/spawn_profile_runs.py
"""Benchmark + profile the time and resource utilization of a jcode spawn.

A jcode "spawn" is the full cold-launch path of the interactive client:

    process start -> tokio runtime -> startup setup -> arg parse
        -> (cold) spawn the background server daemon -> connect TUI client.

This profiler complements scripts/bench_startup.py (which only measures time)
by also attributing RESOURCE UTILIZATION to each spawned process:

  * wall-clock time (and the built-in startup-profile phase breakdown)
  * peak / final RSS, anon vs file-backed RSS, PSS, swap
  * CPU time (user + system) and average %CPU over the spawn window
  * thread count high-water mark
  * open file descriptors high-water mark
  * minor / major page faults
  * voluntary / involuntary context switches
  * block I/O bytes read/written

Everything runs under an isolated JCODE_HOME / JCODE_RUNTIME_DIR / JCODE_SOCKET
so it never touches the user's real shared server, logs, sessions, or creds.

Two spawn shapes are profiled:

  server : the background daemon (`jcode serve`) on a private socket. This is
           the heavy half of a cold spawn and owns the long-lived footprint.
  client : the cold interactive client launched in a PTY, which itself spawns
           the server when none is running. We sample BOTH the client and the
           daemon it spawns.

Usage:
    python3 scripts/profile_spawn.py [BINARY] [--runs N] [--json out.json]
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
from pathlib import Path

from spawn_profile_runs import _HAVE_PTY, profile_client_spawn, profile_server_spawn


# --------------------------------------------------------------------------- #
# Aggregation / reporting
# --------------------------------------------------------------------------- #
def mb(n) -> str:
    if not n:
        return "    -"
    return f"{n / (1024 * 1024):6.1f}"


def agg(values: list[float]) -> dict:
    vals = [v for v in values if v is not None]
    if not vals:
        return {"min": None, "median": None, "max": None, "mean": None}
    return {
        "min": min(vals),
        "median": statistics.median(vals),
        "max": max(vals),
        "mean": statistics.mean(vals),
    }


def median_field(runs: list[dict], key: str) -> float | None:
    vals = [r[key] for r in runs if r and r.get(key) is not None]
    return statistics.median(vals) if vals else None


def print_resource_block(title: str, runs: list[dict]) -> None:
    runs = [r for r in runs if r]
    if not runs:
        print(f"\n{title}: no data")
        return
    print(f"\n{title}  (median of {len(runs)} runs)")
    rows = [
        ("Peak RSS (MB)", "peak_rss_bytes", lambda v: f"{v/1048576:.1f}"),
        ("Final RSS (MB)", "final_rss_bytes", lambda v: f"{v/1048576:.1f}"),
        ("Peak anon RSS (MB)", "peak_rss_anon_bytes", lambda v: f"{v/1048576:.1f}"),
        ("Peak PSS (MB)", "peak_pss_bytes", lambda v: f"{v/1048576:.1f}"),
        ("Peak threads", "peak_threads", lambda v: f"{v:.0f}"),
        ("Peak open FDs", "peak_fds", lambda v: f"{v:.0f}"),
        ("CPU user (ms)", "cpu_user_s", lambda v: f"{v*1000:.1f}"),
        ("CPU sys  (ms)", "cpu_sys_s", lambda v: f"{v*1000:.1f}"),
        ("CPU total (ms)", "cpu_total_s", lambda v: f"{v*1000:.1f}"),
        ("Avg CPU (%)", "cpu_pct", lambda v: f"{v:.0f}"),
        ("Minor faults", "minflt", lambda v: f"{v:.0f}"),
        ("Major faults", "majflt", lambda v: f"{v:.0f}"),
        ("Vol ctx switch", "vol_ctxt", lambda v: f"{v:.0f}"),
        ("Invol ctx switch", "nonvol_ctxt", lambda v: f"{v:.0f}"),
        ("Block read (KB)", "io_read_bytes", lambda v: f"{v/1024:.0f}"),
        ("Block write (KB)", "io_write_bytes", lambda v: f"{v/1024:.0f}"),
    ]
    for label, key, fmt in rows:
        med = median_field(runs, key)
        if med is None:
            continue
        print(f"  {label:<20} {fmt(med):>10}")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    default_bin = os.environ.get("JCODE_BENCH_BIN") or shutil.which("jcode") or "./target/release/jcode"
    ap.add_argument("binary", nargs="?", default=default_bin)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--sample-interval-ms", type=float, default=2.0)
    ap.add_argument("--client-hold-s", type=float, default=2.5,
                    help="how long to keep the cold client alive while sampling")
    ap.add_argument("--json", type=str, default=None, help="write full results to a JSON file")
    ap.add_argument("--skip-client", action="store_true")
    ap.add_argument("--skip-server", action="store_true")
    args = ap.parse_args()

    binary = args.binary
    if not os.path.exists(binary):
        resolved = shutil.which(binary)
        if resolved:
            binary = resolved
        else:
            print(f"Binary not found: {binary}", file=sys.stderr)
            return 1
    binary = os.path.realpath(binary)

    size = os.path.getsize(binary)
    print("=" * 64)
    print("jcode spawn profile: time + resource utilization")
    print("=" * 64)
    print(f"Binary : {binary}")
    print(f"Size   : {size/1048576:.1f} MB")
    print(f"Runs   : {args.runs}   sample interval: {args.sample_interval_ms} ms")
    print(f"Host   : {os.cpu_count()} CPUs, isolated JCODE_HOME per run")

    interval = args.sample_interval_ms / 1000.0
    results: dict = {"binary": binary, "binary_size_bytes": size, "runs": args.runs}

    # warm the page cache / binary load
    subprocess.run([binary, "--version"], capture_output=True, check=False)

    if not args.skip_server:
        print(f"\n[1/2] Profiling server daemon spawn ({args.runs} runs)...")
        server_runs = []
        ready = []
        for i in range(args.runs):
            r = profile_server_spawn(binary, interval)
            if r:
                server_runs.append(r)
                if r.get("ready_ms"):
                    ready.append(r["ready_ms"])
            print(f"  run {i+1}: ready={r.get('ready_ms') or 0:.1f}ms "
                  f"peak_rss={mb(r.get('peak_rss_bytes')).strip()}MB "
                  f"threads={r.get('peak_threads')} fds={r.get('peak_fds')}")
        results["server"] = server_runs
        if ready:
            print(f"\n  Server ready (socket connectable): "
                  f"min={min(ready):.1f} median={statistics.median(ready):.1f} "
                  f"max={max(ready):.1f} ms")
        print_resource_block("Server daemon resource footprint", server_runs)

    if not args.skip_client and _HAVE_PTY:
        print(f"\n[2/2] Profiling cold client spawn in PTY ({args.runs} runs)...")
        client_runs = []
        spawned_server_runs = []
        totals = []
        ready = []
        for i in range(args.runs):
            r = profile_client_spawn(binary, interval, args.client_hold_s)
            if not r:
                continue
            client_runs.append(r["client"])
            if r.get("server"):
                spawned_server_runs.append(r["server"])
            sp = r.get("startup_profile")
            if sp and sp.get("total_ms"):
                totals.append(sp["total_ms"])
            if r.get("server_ready_ms"):
                ready.append(r["server_ready_ms"])
            results.setdefault("client_full", []).append(r)
            print(f"  run {i+1}: startup_profile_total={sp['total_ms'] if sp else 0:.1f}ms "
                  f"client_peak_rss={mb(r['client'].get('peak_rss_bytes')).strip()}MB "
                  f"server_ready={r.get('server_ready_ms') or 0:.1f}ms")
        if totals:
            print(f"\n  Startup-profile total (in-process marks): "
                  f"min={min(totals):.1f} median={statistics.median(totals):.1f} "
                  f"max={max(totals):.1f} ms")
        if ready:
            print(f"  Server ready from client launch: "
                  f"min={min(ready):.1f} median={statistics.median(ready):.1f} "
                  f"max={max(ready):.1f} ms")
        # phase breakdown
        if client_runs:
            full = results.get("client_full", [])
            phase_keys = [
                "args_parse", "selfdev_git_hash", "tui_client_enter",
                "tui_terminal_init", "server_spawn_start", "server_ready",
                "app_new_for_remote",
            ]
            print("\n  Startup phase breakdown (median ms):")
            for k in phase_keys:
                vals = [
                    f["startup_profile"]["deltas_ms"].get(k)
                    for f in full
                    if f.get("startup_profile")
                    and f["startup_profile"]["deltas_ms"].get(k) is not None
                ]
                if vals:
                    print(f"    {k:<22} {statistics.median(vals):7.2f}")
        print_resource_block("Cold client process resource footprint", client_runs)
        if spawned_server_runs:
            print_resource_block("Server daemon (spawned by client) footprint", spawned_server_runs)

    if args.json:
        Path(args.json).write_text(json.dumps(results, indent=2))
        print(f"\nWrote full results to {args.json}")

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
