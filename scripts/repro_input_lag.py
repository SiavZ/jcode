#!/usr/bin/env python3
# Purpose: Measure the time from a key press to the repaint of a live TUI.
# Invariants: Times come from one monotonic clock.
# Outbound module/file tree:
# scripts/repro_input_lag.py
# ├── external: argparse [runtime]
# ├── external: dataclasses [runtime]
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: signal [runtime]
# ├── external: statistics [runtime]
# ├── external: subprocess [runtime]
# ├── external: tempfile [runtime]
# ├── external: time [runtime]
# └── scripts/input_lag_client.py
"""
Reproduce and measure input-line lag in a freshly spawned jcode TUI.

Why this exists
---------------
Users report that a *newly spawned* jcode is laggy: the slash-command popup
stalls and each keystroke takes a visible moment to appear in the input line.
Unit tests render synthetically and never observe the real
"byte in -> repainted glyph out" latency of the live binary.

What it measures
----------------
For every keystroke we write raw bytes into a PTY master and then wait for the
*terminal output* to change (the repaint that carries the new input line). The
delay between write and first repaint byte, and between write and repaint
quiescence, is the latency the user actually feels.

Two scripted scenarios run against one freshly created session (not a resume,
so it reflects a brand-new spawn):

  plain   : typing "hello world" (no popup)
  slash   : typing "/model" (drives the slash-command suggestion popup)

Afterwards the client's own instrumentation (`slow-frames`, `draw-stats`) is
dumped so a slow scenario can be attributed to a render stage.

Usage
-----
  python3 scripts/repro_input_lag.py [--binary PATH] [--json] [-v]

Exit codes:
  0 = all scenarios within budget
  1 = a scenario exceeded the latency budget (lag reproduced)
  3 = setup failure
"""
from __future__ import annotations

import argparse
import json
import os
import signal
import statistics
import subprocess
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path

from input_lag_client import client_cmd, dbg, launch_client, LiveClient, settle, wait_for_socket

REPO_ROOT = Path(__file__).resolve().parent.parent

# Per-keystroke budget. 16ms would be one frame; anything above 80ms is
# perceptible lag, so that is where we call the bug reproduced.
BUDGET_P50_MS = 40.0
BUDGET_P95_MS = 120.0
# An idle TUI must not repaint continuously. Anything above a few repaints per
# second means every keystroke competes with an already-busy render loop, which
# is what users perceive as a laggy input line.
BUDGET_IDLE_CHUNKS_PER_S = 8.0


# ── measurement ─────────────────────────────────────────────────────────────
@dataclass
class Scenario:
    name: str
    text: str
    gap_s: float = 0.12
    # When true, do not wait for the UI to go quiet before each keystroke. This
    # is the realistic "typing at speed" case, where a slow frame from the
    # previous character queues up behind the next one.
    burst: bool = False


def measure(client: LiveClient, scenario: Scenario,
            timeout_s: float = 2.0, verbose: bool = False) -> dict:
    """Type each char and time write -> first repaint and -> repaint quiescence.

    First-byte latency can be a bare cursor move, so the number a user actually
    perceives is quiescence: when the client stops emitting output for this
    keystroke, i.e. the new input line is fully on screen.
    """
    latencies: list[float] = []
    settled: list[float] = []
    for ch in scenario.text:
        if not scenario.burst:
            # Let the UI go quiet so we attribute the next repaint to our
            # keystroke.
            quiet_until = time.monotonic() + scenario.gap_s
            while time.monotonic() < quiet_until:
                time.sleep(0.01)
        idx = client.mark()
        t0 = time.monotonic()
        client.send_bytes(ch.encode())
        deadline = t0 + timeout_s
        seen = None
        while time.monotonic() < deadline:
            seen = client.next_event_after(idx)
            if seen is not None:
                break
            time.sleep(0.001)
        if seen is None:
            latencies.append(timeout_s * 1000.0)
            settled.append(timeout_s * 1000.0)
            if verbose:
                print(f"      {ch!r}: NO REPAINT within {timeout_s}s")
            continue
        ms = (seen - t0) * 1000.0
        latencies.append(ms)
        # Follow the output until it stays quiet for 25ms (or we hit the
        # timeout): that is when this keystroke's repaint is done.
        last = seen
        while time.monotonic() < deadline:
            time.sleep(0.005)
            latest = client.last_event()
            if latest is not None and latest > last:
                last = latest
                continue
            if time.monotonic() - last > 0.025:
                break
        settle_ms = (last - t0) * 1000.0
        settled.append(settle_ms)
        if verbose:
            print(f"      {ch!r}: first={ms:7.1f} ms  settled={settle_ms:7.1f} ms")
    ordered = sorted(latencies)
    ordered_settled = sorted(settled)

    def pct(values: list[float], p: float) -> float:
        return values[max(0, int(len(values) * p) - 1)]

    return {
        "scenario": scenario.name,
        "text": scenario.text,
        "count": len(latencies),
        "p50_ms": round(statistics.median(ordered), 2),
        "p95_ms": round(pct(ordered, 0.95), 2),
        "max_ms": round(max(ordered), 2),
        "mean_ms": round(statistics.fmean(ordered), 2),
        "settled_p50_ms": round(statistics.median(ordered_settled), 2),
        "settled_p95_ms": round(pct(ordered_settled, 0.95), 2),
        "settled_max_ms": round(max(ordered_settled), 2),
        "samples_ms": [round(x, 2) for x in latencies],
        "settled_samples_ms": [round(x, 2) for x in settled],
    }


def slow_frame_summary(cmd_path: Path, resp_path: Path) -> dict:
    try:
        raw = client_cmd(cmd_path, resp_path, "slow-frames 32")
        payload = json.loads(raw)
    except Exception as e:  # noqa: BLE001
        return {"error": str(e)}
    frames = payload.get("frames") or payload.get("slow_frames") or []
    if isinstance(frames, list) and frames:
        return {
            "slow_frame_count": len(frames),
            "worst": sorted(
                (
                    {
                        "total_ms": f.get("total_ms"),
                        "prepare_ms": f.get("prepare_ms"),
                        "draw_ms": f.get("draw_ms"),
                        "messages_ms": f.get("messages_ms"),
                        "input_event": f.get("input_event"),
                    }
                    for f in frames
                    if isinstance(f, dict)
                ),
                key=lambda f: f.get("total_ms") or 0.0,
                reverse=True,
            )[:5],
        }
    return {"slow_frame_count": 0, "raw_keys": list(payload)[:8]}


def draw_stats_summary(cmd_path: Path, resp_path: Path) -> dict:
    """Ask the client why it is repainting, so a busy idle loop is attributable."""
    try:
        payload = json.loads(client_cmd(cmd_path, resp_path, "draw-stats 16"))
    except Exception as e:  # noqa: BLE001
        return {"error": str(e)}
    out = {"redraw_schedule": payload.get("redraw_schedule")}
    for key in ("summary", "idle_animation", "window_ms"):
        if key in payload:
            out[key] = payload[key]
    calls = payload.get("draw_calls") or payload.get("calls") or []
    if isinstance(calls, list) and calls:
        out["recent_draw_calls"] = calls[-6:]
        out["draw_call_count"] = len(calls)
    else:
        out["draw_stats_keys"] = list(payload)[:10]
    return out


def main() -> int:
    ap = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    default_bin = REPO_ROOT / "target" / "selfdev" / "jcode"
    if not default_bin.exists():
        default_bin = Path.home() / ".jcode" / "builds" / "current" / "jcode"
    ap.add_argument("--binary", default=str(default_bin))
    ap.add_argument("--json", action="store_true")
    ap.add_argument("-v", "--verbose", action="store_true")
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--repeat", type=int, default=1,
                    help="repeat each scenario N times (noise control)")
    ap.add_argument("--live", action="store_true",
                    help="measure against the user's real server/home instead of "
                         "a throwaway one (reproduces real-world spawn conditions)")
    ap.add_argument("--immediate", action="store_true",
                    help="start typing as soon as the client answers, without "
                         "letting startup work finish first")
    ap.add_argument("--background-clients", type=int, default=0,
                    help="spawn N extra live TUI clients first. Real users run "
                         "many jcode windows at once, and each one repaints on a "
                         "tick, so this reproduces the contention a lone client "
                         "never sees.")
    ap.add_argument("--no-idle-animation", action="store_true",
                    help="disable the decorative idle animation for this run. "
                         "Pair with a default run to A/B whether the donut is "
                         "what makes a fresh spawn feel laggy.")
    args = ap.parse_args()

    binary = str(Path(args.binary).resolve())
    if not Path(binary).exists():
        print(f"binary not found: {binary}")
        return 3

    root = Path(tempfile.mkdtemp(prefix="jcode-input-lag-"))
    home, run = root / "home", root / "run"
    home.mkdir(parents=True)
    run.mkdir(parents=True)

    env = os.environ.copy()
    if args.live:
        # Talk to whatever server the user already runs, with their real home,
        # config, sessions, and model catalog. This is the configuration the lag
        # report came from; the throwaway home is too clean to reproduce it.
        real_runtime = Path(env.get("JCODE_RUNTIME_DIR")
                            or f"/run/user/{os.getuid()}")
        env["JCODE_SOCKET"] = env.get("JCODE_SOCKET") or str(real_runtime / "jcode.sock")
        env["JCODE_DEBUG_CONTROL"] = "1"
        debug_sock = real_runtime / "jcode-debug.sock"
    else:
        env["JCODE_HOME"] = str(home)
        env["JCODE_RUNTIME_DIR"] = str(run)
        env["JCODE_SOCKET"] = str(run / "jcode.sock")
        env["JCODE_NO_TELEMETRY"] = "1"
        env["JCODE_DEBUG_CONTROL"] = "1"
        env["JCODE_TEMP_SERVER"] = "1"
        env["JCODE_SERVER_OWNER_PID"] = str(os.getpid())
        # The server refuses to boot without credentials. We never issue a real
        # request, so a dummy key keeps the throwaway home fully isolated.
        if not env.get("ANTHROPIC_API_KEY"):
            env["ANTHROPIC_API_KEY"] = "sk-ant-repro-input-lag"
        debug_sock = run / "jcode-debug.sock"
    # Pin the theme so the client never issues an OSC 11 background query.
    # The client consumes that reply from stdin itself; a harness that also
    # answers it races the client and the leftover bytes get decoded as
    # composer keystrokes (observed as `]11;rgb:...` text in the input line),
    # which silently invalidates every measurement taken afterwards.
    env["JCODE_THEME"] = "dark"
    if args.no_idle_animation:
        env["JCODE_IDLE_ANIMATION"] = "false"
    cmd_path, resp_path = run / "client_cmd", run / "client_resp"

    if not args.json:
        print("== jcode input-lag repro ==")
        print(f"  binary : {binary}")
        print(f"  mode   : {'live (real server/home)' if args.live else 'isolated'}")
        print(f"  socket : {env['JCODE_SOCKET']}")
        print(f"  dbgsock: {debug_sock}")

    server_log = root / "server.log"
    server = None
    if not args.live:
        server_log_fh = server_log.open("wb")
        server = subprocess.Popen(
            [binary, "serve", "--socket", env["JCODE_SOCKET"], "--debug-socket",
             "--no-update", "--no-selfdev"],
            env=env, stdout=server_log_fh, stderr=subprocess.STDOUT,
            preexec_fn=os.setsid,
        )

    client: LiveClient | None = None
    result: dict = {"binary": binary}
    try:
        try:
            wait_for_socket(Path(env["JCODE_SOCKET"]))
        except RuntimeError:
            print("server never bound its socket; log tail:")
            try:
                print(server_log.read_text()[-4000:])
            except OSError:
                pass
            return 3
        wait_for_socket(debug_sock)
        session_id = dbg(debug_sock, f"create_session:{REPO_ROOT}").strip()
        # `create_session` may answer with a JSON blob or a bare id.
        if session_id.startswith("{"):
            session_id = json.loads(session_id).get("session_id", "")
        session_id = session_id.split()[-1] if session_id else ""
        if not session_id:
            print("could not create a session")
            return 3
        if not args.json:
            print(f"  session: {session_id}")

        background: list[LiveClient] = []
        for i in range(max(0, args.background_clients)):
            bg_session = dbg(debug_sock, f"create_session:{REPO_ROOT}").strip()
            bg_session = bg_session.split()[-1] if bg_session else ""
            if not bg_session:
                break
            bg_cmd = run / f"bg_cmd_{i}"
            bg_resp = run / f"bg_resp_{i}"
            background.append(
                launch_client(binary, env, bg_session, bg_cmd, bg_resp))
        if background and not args.json:
            print(f"  background: {len(background)} extra live clients")
        if background:
            time.sleep(3.0)

        client = launch_client(binary, env, session_id, cmd_path, resp_path)
        spawn_t0 = time.monotonic()
        if not settle(cmd_path, resp_path, timeout_s=60.0):
            print("client never came up on the debug channel")
            return 3
        first_answer_ms = (time.monotonic() - spawn_t0) * 1000.0
        result["client_first_debug_answer_ms"] = round(first_answer_ms, 1)
        if not args.json:
            print(f"  client : up (PTY) after {first_answer_ms:.0f}ms\n")
        if not args.immediate:
            # Let startup churn (model catalog, auth probes) drain so the steady
            # state is measured separately from the spawn burst.
            time.sleep(2.0)

        scenarios = [
            # idle probe runs first so the busy-loop signal is not polluted by
            # our own typing.
            Scenario("plain-typing", "hello world"),
            Scenario("slash-popup", "/model"),
            Scenario("plain-after-slash", " gpt"),
            Scenario("plain-burst", "the quick brown fox", burst=True),
            Scenario("slash-burst", "/model gpt", burst=True),
        ]
        idle = client.idle_probe(2.0)
        result["idle"] = idle
        result["idle_draw_stats"] = draw_stats_summary(cmd_path, resp_path)
        if not args.json:
            print(f"  idle repaints: {idle['idle_chunks_per_s']}/s, "
                  f"{idle['idle_bytes_per_s']} B/s\n")
            print("  idle draw attribution:",
                  json.dumps(result["idle_draw_stats"], indent=2)[:3000], "\n")

        runs = []
        for _ in range(max(1, args.repeat)):
            for sc in scenarios:
                if not args.json:
                    print(f"  -- {sc.name}: typing {sc.text!r}")
                m = measure(client, sc, verbose=args.verbose)
                if not args.json:
                    print(f"     p50={m['p50_ms']}ms p95={m['p95_ms']}ms "
                          f"max={m['max_ms']}ms")
                runs.append(m)
                # clear the input buffer between scenarios
                client_cmd(cmd_path, resp_path, "set_input:")
                time.sleep(0.2)
        result["runs"] = runs
        result["slow_frames"] = slow_frame_summary(cmd_path, resp_path)

        worst_p50 = max(r["p50_ms"] for r in runs)
        worst_p95 = max(r["p95_ms"] for r in runs)
        worst_settled_p50 = max(r["settled_p50_ms"] for r in runs)
        worst_settled_p95 = max(r["settled_p95_ms"] for r in runs)
        result["budget"] = {"p50_ms": BUDGET_P50_MS, "p95_ms": BUDGET_P95_MS}
        result["budget"]["idle_chunks_per_s"] = BUDGET_IDLE_CHUNKS_PER_S
        # `settled_*` is reported for diagnosis only: while the client repaints
        # on an idle tick it never truly goes quiet, so quiescence cannot be
        # attributed to one keystroke. The verdict uses first-byte latency plus
        # the idle repaint rate, both of which are attributable.
        idle_busy = idle["idle_chunks_per_s"] > BUDGET_IDLE_CHUNKS_PER_S
        reproduced = (worst_p50 > BUDGET_P50_MS
                      or worst_p95 > BUDGET_P95_MS
                      or idle_busy)
        result["lag_reproduced"] = reproduced
        result["idle_loop_busy"] = idle_busy

        if args.json:
            print(json.dumps(result, indent=2))
        else:
            print("\n  slow frames:", json.dumps(result["slow_frames"], indent=2))
            if reproduced:
                print(f"\n  LAG REPRODUCED: first-byte p50={worst_p50}ms "
                      f"p95={worst_p95}ms (budget {BUDGET_P50_MS}/{BUDGET_P95_MS}), "
                      f"idle repaints={idle['idle_chunks_per_s']}/s "
                      f"(budget {BUDGET_IDLE_CHUNKS_PER_S}/s)")
                if idle_busy:
                    print("    -> the render loop repaints while idle; keystrokes "
                          "queue behind it.")
            else:
                print(f"\n  within budget: first-byte p50={worst_p50}ms "
                      f"p95={worst_p95}ms, idle repaints="
                      f"{idle['idle_chunks_per_s']}/s")
            print(f"  (diagnostic, confounded by idle repaints: settled "
                  f"p50={worst_settled_p50}ms p95={worst_settled_p95}ms)")
        return 1 if reproduced else 0
    finally:
        for bg in locals().get("background", []) or []:
            bg.shutdown()
        if client:
            client.shutdown()
        for sig in (signal.SIGTERM, signal.SIGKILL) if server else ():
            try:
                os.killpg(server.pid, sig)
                server.wait(timeout=3.0)
                break
            except (ProcessLookupError, PermissionError):
                break
            except Exception:
                continue
        if args.keep:
            print(f"\n  (kept temp dir: {root})")
        else:
            import shutil
            shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
