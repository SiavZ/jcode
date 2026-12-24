#!/usr/bin/env python3
# Purpose: Reproduce duplicated chat messages in live TUI clients.
# Invariants: A stage counts a marker by what the client shows and stores.
# Outbound module/file tree:
# scripts/repro_live_duplicate.py
# ├── external: argparse [runtime]
# ├── external: jcode [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: signal [runtime]
# ├── external: subprocess [runtime]
# ├── external: tempfile [runtime]
# ├── external: time [runtime]
# ├── external: uuid [runtime]
# ├── scripts/live_duplicate_client.py
# └── scripts/live_duplicate_markers.py
"""
Reproduction / detection harness for GitHub issue #314:
  "Live transcript duplicates assistant commentary and tool calls"

Goal
----
We have no confirmed repro of #314. This harness builds a *programmatic,
read-back* environment for the live-render layer so duplication can be
detected objectively instead of by eyeballing a transcript.

Strategy
--------
The bug is a divergence between two layers:
  * server conversation history   -> source of truth (one copy per message)
  * client `display_messages`     -> what is actually rendered live

So the detector simply diffs the two. Each seeded assistant/tool/tool-result
carries a UNIQUE marker token ("MARK_xxxx"). If a marker shows up in more
display_messages than it appears in the server's history, that is the bug,
caught with the exact trigger isolated.

Everything runs in a throwaway JCODE_HOME / runtime dir / socket, so the
user's real server and sessions are never touched.

The suspected triggers (issue "Possible trigger" + "Notes") are exercised in
stages:
  1. fresh-resume            single headed client resumes the seeded session
  2. second-attach           a second headed client attaches to the same session
  3. reload                  client triggers /reload (server reload recovery path)
  4. detach-reattach         first client is killed, a new client reattaches

After each stage every live client's display history is read back and diffed
against server truth.

Usage
-----
  python3 scripts/repro_live_duplicate.py [--binary PATH] [--keep] [-v]

Exit code 0 = no duplication detected, 2 = duplication reproduced,
3 = the run proves nothing (failed self-test or a stage without a reading).
"""
from __future__ import annotations

import argparse
import os
import shutil
import signal
import subprocess
import tempfile
import time
import uuid
from pathlib import Path

from live_duplicate_client import dbg_output, launch_client, LiveClient, wait_for_socket
from live_duplicate_markers import count_markers_in_text, diff_stage, seed_session, StageResult

REPO_ROOT = Path(__file__).resolve().parent.parent
STAGES = ("fresh-resume", "second-attach", "post-reload", "detach-reattach")


# ──────────────────────────────────────────────────────────────────────────────
# orchestration
# ──────────────────────────────────────────────────────────────────────────────

def settle(debug_sock: Path, session_id: str, client_name_hint: str,
           verbose: bool, attempts: int = 60) -> bool:
    """Poll until a client for this session answers client:history."""
    for i in range(attempts):
        try:
            out = dbg_output(debug_sock, "client:history", session_id=session_id,
                             timeout=8.0)
            if out.strip().startswith("["):
                if verbose:
                    print(f"      [{client_name_hint}] client:history ready after {i} polls")
                return True
        except Exception as e:
            if verbose and i % 10 == 0:
                print(f"      [{client_name_hint}] waiting ({i}): {e}")
        time.sleep(0.5)
    return False


def read_client_history(debug_sock: Path, session_id: str) -> str:
    return dbg_output(debug_sock, "client:history", session_id=session_id, timeout=10.0)


def run_self_test(debug_sock: Path, session_id: str, verbose: bool) -> bool:
    """Positive control: force a real duplicate into a live client and confirm
    the detector flags it. Proves the instrument is not a no-op.

    Injecting the same assistant marker twice produces two display_messages
    (assistant role is never coalesced), so a working detector must report x2.
    """
    marker = f"MARK_SELFTEST_{uuid.uuid4().hex[:8]}"
    expected = {marker: 1}
    for _ in range(2):
        dbg_output(debug_sock, f"client:inject:assistant:{marker} injected duplicate",
                   session_id=session_id, timeout=10.0)
        time.sleep(0.3)
    hist = read_client_history(debug_sock, session_id)
    r = diff_stage("self-test", "control", hist, expected)
    if verbose:
        print(f"      self-test marker {marker}: display_count={r.display_count} "
              f"duplicates={r.duplicates}")
    # detector must have caught exactly the injected duplicate
    return r.duplicates.get(marker, 0) == 2


def unchecked_stages(results: list[StageResult]) -> list[str]:
    checked = {r.stage.split("/")[0] for r in results if not r.error}
    return [stage for stage in STAGES if stage not in checked]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    default_bin = Path.home() / ".jcode" / "builds" / "current" / "jcode"
    ap.add_argument("--binary", default=str(default_bin))
    ap.add_argument("--turns", type=int, default=3, help="tool-call turns to seed")
    ap.add_argument("--keep", action="store_true", help="keep temp home on exit")
    ap.add_argument("--self-test", action=argparse.BooleanOptionalAction, default=True,
                    help="run positive-control: force a real duplicate and confirm "
                         "the detector flags it (default: on)")
    ap.add_argument("-v", "--verbose", action="store_true")
    args = ap.parse_args()

    binary = str(Path(args.binary).resolve())
    if not Path(binary).exists():
        print(f"❌ binary not found: {binary}")
        return 1

    root = Path(tempfile.mkdtemp(prefix="jcode-repro314-"))
    home = root / "home"
    run = root / "run"
    home.mkdir(parents=True, exist_ok=True)
    run.mkdir(parents=True, exist_ok=True)

    env = os.environ.copy()
    env["JCODE_HOME"] = str(home)
    env["JCODE_RUNTIME_DIR"] = str(run)
    env["JCODE_SOCKET"] = str(run / "jcode.sock")
    env["JCODE_NO_TELEMETRY"] = "1"
    env["JCODE_DEBUG_CONTROL"] = "1"
    env["JCODE_TEMP_SERVER"] = "1"
    env["JCODE_SERVER_OWNER_PID"] = str(os.getpid())
    debug_sock = run / "jcode-debug.sock"

    print("╔══════════════════════════════════════════════════════════╗")
    print("║  repro #314: live transcript duplicate detector          ║")
    print("╚══════════════════════════════════════════════════════════╝")
    print(f"  binary : {binary}")
    print(f"  home   : {home}")
    print(f"  socket : {env['JCODE_SOCKET']}")

    server = subprocess.Popen(
        [binary, "serve", "--socket", env["JCODE_SOCKET"], "--debug-socket",
         "--no-update", "--no-selfdev"],
        env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        preexec_fn=os.setsid,
    )

    clients: list[LiveClient] = []
    results: list[StageResult] = []

    try:
        wait_for_socket(Path(env["JCODE_SOCKET"]))
        wait_for_socket(debug_sock)
        print("  server : up")

        seeded = seed_session(home, str(REPO_ROOT), turns=args.turns)
        print(f"  seeded : {seeded.session_id}  ({len(seeded.markers)} markers, "
              f"{args.turns} tool turns)")

        # cross-check server truth (each marker should be present once)
        try:
            server_hist = dbg_output(debug_sock, "history",
                                     session_id=seeded.session_id, timeout=10.0)
        except Exception:
            server_hist = ""
        # ── stage 1: fresh resume ───────────────────────────────────────────
        print("\n── stage 1: fresh-resume ─────────────────────────────────")
        c1 = launch_client(binary, env, seeded.session_id, "client-A")
        clients.append(c1)
        if not settle(debug_sock, seeded.session_id, "client-A", args.verbose):
            print("  ⚠ client-A never answered client:history")
        else:
            r = diff_stage("fresh-resume", "client-A",
                           read_client_history(debug_sock, seeded.session_id),
                           seeded.markers)
            results.append(r)
            report_stage(r, args.verbose)

        # ── stage 2: second concurrent attach ───────────────────────────────
        print("\n── stage 2: second-attach ────────────────────────────────")
        c2 = launch_client(binary, env, seeded.session_id, "client-B")
        clients.append(c2)
        settle(debug_sock, seeded.session_id, "client-B", args.verbose)
        time.sleep(1.0)
        # both clients now attached to the same session; read whichever the
        # server routes to (most-recent connection) plus re-read after a beat
        for label in ("after-B-attach", "after-B-attach-2"):
            try:
                r = diff_stage(f"second-attach/{label}", "active",
                               read_client_history(debug_sock, seeded.session_id),
                               seeded.markers)
                results.append(r)
                report_stage(r, args.verbose)
            except Exception as e:
                print(f"  ⚠ read failed: {e}")
            time.sleep(0.8)

        # ── stage 3: reload ─────────────────────────────────────────────────
        print("\n── stage 3: reload ───────────────────────────────────────")
        try:
            dbg_output(debug_sock, "client:reload", session_id=seeded.session_id,
                       timeout=10.0)
            print("  /reload triggered on active client")
        except Exception as e:
            print(f"  ⚠ reload trigger failed: {e}")
        time.sleep(2.0)
        if settle(debug_sock, seeded.session_id, "post-reload", args.verbose):
            r = diff_stage("post-reload", "active",
                           read_client_history(debug_sock, seeded.session_id),
                           seeded.markers)
            results.append(r)
            report_stage(r, args.verbose)

        # ── stage 4: detach + reattach ──────────────────────────────────────
        print("\n── stage 4: detach-reattach ──────────────────────────────")
        c1.shutdown()
        c2.shutdown()
        time.sleep(1.0)
        c3 = launch_client(binary, env, seeded.session_id, "client-C")
        clients.append(c3)
        if settle(debug_sock, seeded.session_id, "client-C", args.verbose):
            for label in ("reattach", "reattach-2"):
                r = diff_stage(f"detach-reattach/{label}", "client-C",
                               read_client_history(debug_sock, seeded.session_id),
                               seeded.markers)
                results.append(r)
                report_stage(r, args.verbose)
                time.sleep(0.8)

        # ── positive control: prove the detector can catch a real duplicate ──
        self_test_ok: bool | None = None
        if args.self_test:
            print("\n── self-test: positive control ───────────────────────────")
            try:
                self_test_ok = run_self_test(debug_sock, seeded.session_id,
                                             args.verbose)
            except Exception as e:
                print(f"  ⚠ self-test failed to run: {e}")
                self_test_ok = False
            if self_test_ok:
                print("  🟢 detector caught the forced duplicate (instrument live)")
            else:
                print("  🔴 detector MISSED a forced duplicate -> results untrustworthy")

        # ── summary ─────────────────────────────────────────────────────────
        print("\n" + "─" * 60)
        if args.self_test and not self_test_ok:
            print("  ⛔ INSTRUMENT INVALID: positive control failed.")
            print("     A clean run cannot be trusted because the detector did not")
            print("     flag a known-injected duplicate. Investigate the harness.")
            return 3
        reproduced = [r for r in results if r.duplicates]
        if reproduced:
            print("  🔴 DUPLICATION REPRODUCED")
            for r in reproduced:
                print(f"    stage={r.stage} client={r.client} "
                      f"display_count={r.display_count}")
                for marker, cnt in sorted(r.duplicates.items()):
                    print(f"        {marker}: rendered x{cnt} (expected x1)")
            return 2
        elif missing := unchecked_stages(results):
            print(f"  ⛔ INCOMPLETE: no usable reading for {', '.join(missing)}")
            return 3
        else:
            print("  🟢 no duplication detected across all stages")
            print(f"     stages checked: {len(results)}")
            if server_hist:
                sc = count_markers_in_text(server_hist, seeded.markers)
                bad = {m: c for m, c in sc.items() if c > 2}
                print(f"     server history marker check: "
                      f"{'clean' if not bad else bad}")
            return 0

    finally:
        for c in clients:
            c.shutdown()
        try:
            os.killpg(server.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        try:
            server.wait(timeout=3)
        except Exception:
            try:
                os.killpg(server.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        if args.keep:
            print(f"\n  (kept temp home: {root})")
        else:
            shutil.rmtree(root, ignore_errors=True)


def report_stage(r: StageResult, verbose: bool) -> None:
    if r.error:
        print(f"  {r.stage:28s} {r.client:10s} ERROR: {r.error}")
        return
    status = "🔴 DUP" if r.duplicates else "🟢 ok "
    print(f"  {status} {r.stage:28s} {r.client:10s} display_messages={r.display_count}")
    if r.duplicates:
        for marker, cnt in sorted(r.duplicates.items()):
            print(f"          ↳ {marker} x{cnt}")


if __name__ == "__main__":
    raise SystemExit(main())
