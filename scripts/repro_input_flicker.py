#!/usr/bin/env python3
# Purpose: Reproduce composer flicker in a live TUI and report wrong frames.
# Invariants: It uses an isolated home and socket and stops its clients.
# Outbound module/file tree:
# scripts/repro_input_flicker.py
# ├── external: argparse [runtime]
# ├── external: dataclasses [runtime]
# ├── external: jcode [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: signal [runtime]
# ├── external: subprocess [runtime]
# ├── external: tempfile [runtime]
# ├── external: time [runtime]
# └── scripts/input_flicker_client.py
"""
Reproduce the "typed character flickers in and out" bug in a live jcode TUI.

The symptom
-----------
Spawn a fresh jcode, press `/`, and the slash appears, vanishes, and reappears.
Something repaints the composer from a state that does not yet contain the
keystroke, so the character is briefly erased after it was already drawn.

Why the existing harnesses miss it
----------------------------------
`repro_input_lag.py` measures *timing* (how long until some output arrives) and
unit tests render single synthetic frames. Neither one reads the screen the way
a user does. A frame that correctly contains the `/`, followed by a frame that
has lost it, followed by one that has it again, looks perfectly healthy to a
latency probe: bytes arrived promptly every time.

What this does instead
----------------------
Runs the real binary under a PTY and feeds its output into a `pyte` terminal
emulator, i.e. an actual screen model. After each keystroke we sample the
composer line repeatedly and record the sequence of values it held. The bug is
then directly observable as a non-monotonic sequence: the typed prefix appears,
then a later sample has lost it.

This distinguishes three different things a timing probe conflates:

  * `flicker`   the character was shown, then un-shown (the reported bug)
  * `late`      the character took a long time to first appear
  * `clean`     the character appeared and stayed

Usage
-----
  python3 scripts/repro_input_flicker.py [--binary PATH] [--live] [-v]

Exit codes:
  0 = no flicker observed
  1 = flicker reproduced (a typed character was erased after being drawn)
  3 = setup failure
"""
from __future__ import annotations

import argparse
import json
import os
import signal
import subprocess
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path


from input_flicker_client import (
    client_cmd, composer_shows, composer_text, create_session, EmulatedClient, launch_client,
    settle, wait_for_socket,
)
from input_flicker_client import COLS, dbg, ROWS  # noqa: F401

REPO_ROOT = Path(__file__).resolve().parent.parent


@dataclass
class KeystrokeObservation:
    typed: str
    # Every composer value the screen actually held after this keystroke.
    timeline: list[tuple[float, str | None]]
    first_seen_ms: float | None
    flickered: bool
    lost_after_ms: float | None
    # What the app itself thinks the input buffer holds. This separates "the
    # keystroke never reached the app" from "the app has it but the screen does
    # not show it", which are completely different bugs.
    app_input: str | None = None
    composer_on_screen: str | None = None
    # Cost of one trivial debug round-trip, i.e. how long the run loop took to
    # service a request that does no work. A slow value here means the loop itself
    # is not turning over promptly.
    loop_round_trip_ms: float | None = None


def observe_keystroke(client: EmulatedClient, ch: str, expect: str,
                      cmd_path: Path | None = None, resp_path: Path | None = None,
                      watch_s: float = 1.5, verbose: bool = False,
                      ) -> KeystrokeObservation:
    """Type one character, then read back every composer value the screen held.

    The timeline comes from the reader thread, so timestamps reflect when the
    client's bytes were rendered rather than when this loop happened to look.
    """
    mark = client.history_mark()
    t0 = time.monotonic()
    client.send_bytes(ch.encode())

    # Measure the debug channel's own round-trip cost once. Polling it to learn
    # "when did the app receive the key" is useless: the channel is a file
    # handshake serviced by the run loop, and it measured ~300ms per call, exactly
    # matching the "arrival" times it produced. That is the probe's latency, not
    # input delivery, so reporting it as arrival would indict the wrong subsystem.
    # It is still worth recording, because a run loop that needs 300ms to answer a
    # trivial request is itself evidence about responsiveness.
    probe_overhead_ms: float | None = None
    if cmd_path is not None and resp_path is not None:
        probe_start = time.monotonic()
        try:
            client_cmd(cmd_path, resp_path, "input", timeout_s=2.0)
            probe_overhead_ms = (time.monotonic() - probe_start) * 1000.0
        except Exception:
            probe_overhead_ms = None
    remaining = (t0 + watch_s) - time.monotonic()
    if remaining > 0:
        time.sleep(remaining)

    timeline = [
        (round((at - t0) * 1000.0, 1), value)
        for at, value in client.history_since(mark)
    ]

    first_seen_ms: float | None = None
    lost_after_ms: float | None = None
    flickered = False
    for at_ms, value in timeline:
        visible = value is not None and expect in value
        if visible and first_seen_ms is None:
            first_seen_ms = at_ms
        # A composer state that no longer contains the keystroke, after one that
        # did, is the reported bug: the character was drawn and then erased.
        elif first_seen_ms is not None and not visible and not flickered:
            flickered = True
            lost_after_ms = at_ms

    if verbose:
        steps = " -> ".join(f"{at}ms:{value!r}" for at, value in timeline) or "(no change)"
        probe = "?" if probe_overhead_ms is None else f"{probe_overhead_ms:.0f}ms"
        print(f"      typed {expect!r}: screen {steps}  (loop round-trip {probe})")

    app_input = None
    if cmd_path is not None and resp_path is not None:
        try:
            raw = client_cmd(cmd_path, resp_path, "input", timeout_s=3.0)
            app_input = raw.strip()
        except Exception as e:  # noqa: BLE001
            app_input = f"<unavailable: {e}>"

    return KeystrokeObservation(
        typed=expect,
        timeline=timeline,
        first_seen_ms=None if first_seen_ms is None else round(first_seen_ms, 1),
        flickered=flickered,
        lost_after_ms=None if lost_after_ms is None else round(lost_after_ms, 1),
        app_input=app_input,
        composer_on_screen=composer_text(client),
        loop_round_trip_ms=(None if probe_overhead_ms is None
                            else round(probe_overhead_ms, 1)),
    )


def main() -> int:
    ap = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    default_bin = REPO_ROOT / "target" / "selfdev" / "jcode"
    if not default_bin.exists():
        default_bin = Path.home() / ".jcode" / "builds" / "current" / "jcode"
    ap.add_argument("--binary", default=str(default_bin))
    ap.add_argument("--live", action="store_true",
                    help="use the user's real server/home instead of a throwaway "
                         "one, which is where the bug was reported")
    ap.add_argument("--repeat", type=int, default=3,
                    help="repeat the scenario N times; the flicker is racy, so a "
                         "single clean run proves nothing")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("-v", "--verbose", action="store_true")
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--dump-screen", action="store_true",
                    help="type '/' once and dump the before/after screens, so the "
                         "detector can be built against real output instead of a "
                         "guess about where the composer is")
    args = ap.parse_args()

    binary = str(Path(args.binary).resolve())
    if not Path(binary).exists():
        print(f"binary not found: {binary}")
        return 3

    root = Path(tempfile.mkdtemp(prefix="jcode-input-flicker-"))
    home, run = root / "home", root / "run"
    home.mkdir(parents=True)
    run.mkdir(parents=True)

    env = os.environ.copy()
    if args.live:
        real_runtime = Path(env.get("JCODE_RUNTIME_DIR") or f"/run/user/{os.getuid()}")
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
        if not env.get("ANTHROPIC_API_KEY"):
            env["ANTHROPIC_API_KEY"] = "sk-ant-repro-input-flicker"
        debug_sock = run / "jcode-debug.sock"
    cmd_path, resp_path = run / "client_cmd", run / "client_resp"

    if not args.json:
        print("== jcode input-flicker repro ==")
        print(f"  binary : {binary}")
        print(f"  mode   : {'live' if args.live else 'isolated'}")

    server = None
    server_log = root / "server.log"
    if not args.live:
        server = subprocess.Popen(
            [binary, "serve", "--socket", env["JCODE_SOCKET"], "--debug-socket",
             "--no-update", "--no-selfdev"],
            env=env, stdout=server_log.open("wb"), stderr=subprocess.STDOUT,
            preexec_fn=os.setsid,
        )

    result: dict = {"binary": binary, "runs": []}
    clients: list[EmulatedClient] = []
    try:
        wait_for_socket(Path(env["JCODE_SOCKET"]))
        wait_for_socket(debug_sock)

        for run_idx in range(max(1, args.repeat)):
            session_id = create_session(debug_sock, REPO_ROOT)

            # A *fresh spawn* is the reported condition, so each repetition gets a
            # brand new client rather than reusing a warmed-up one.
            rc_cmd = run / f"cmd_{run_idx}"
            rc_resp = run / f"resp_{run_idx}"
            client = launch_client(binary, env, session_id, rc_cmd, rc_resp)
            clients.append(client)
            if not settle(rc_cmd, rc_resp):
                # The emulated screen is the best evidence available here: it
                # shows whether the client crashed, is stuck on a prompt, or
                # simply never wired up its debug channel.
                print("client never came up on the debug channel; screen was:")
                for line in client.lines():
                    if line:
                        print(f"    | {line}")
                print(f"    (process alive: {client.proc.poll() is None}, "
                      f"output chunks: {client.frames})")
                if client.pump_error:
                    print("    reader thread crashed:")
                    for line in client.pump_error.splitlines():
                        print(f"    ! {line}")
                return 3

            if not args.json:
                print(f"\n  -- run {run_idx + 1}: fresh spawn, typing '/model'")

            observations = []
            typed = ""
            # Snapshot the untouched screen so the composer can be identified by
            # what changes, rather than by matching text that also appears in the
            # header and transcript.
            baseline = client.lines()

            # Negative control. If the detector reports the text as visible
            if args.dump_screen:
                print("  --- screen before typing ---")
                for y, line in enumerate(baseline):
                    if line:
                        print(f"  {y:3} | {line}")
                client.send_bytes(b"/")
                time.sleep(0.6)
                after = client.lines()
                print("  --- screen after typing '/' (* = changed) ---")
                for y, line in enumerate(after):
                    if line:
                        changed = y >= len(baseline) or line != baseline[y]
                        print(f"  {y:3}{'*' if changed else ' '}| {line}")
                client.shutdown()
                return 0

            # Negative control. If the detector reports the text as visible
            # *before* it is typed, then a later "clean" verdict means nothing.
            # This is what caught an earlier version of this harness matching the
            # `/` inside the header's path.
            if composer_shows(client, "/"):
                print("  detector has no discriminating power: it sees '/' "
                      "before anything was typed. Screen:")
                for line in client.lines():
                    if line:
                        print(f"    | {line}")
                return 3

            for ch in "/model":
                typed += ch
                obs = observe_keystroke(client, ch, typed, rc_cmd, rc_resp,
                                        verbose=args.verbose)
                observations.append(obs)

            run_result = {
                "run": run_idx + 1,
                "session_id": session_id,
                "keystrokes": [
                    {
                        "typed": o.typed,
                        "first_seen_ms": o.first_seen_ms,
                        "flickered": o.flickered,
                        "lost_after_ms": o.lost_after_ms,
                    }
                    for o in observations
                ],
                "flicker_count": sum(1 for o in observations if o.flickered),
                "never_appeared": [o.typed for o in observations
                                   if o.first_seen_ms is None],
            }
            result["runs"].append(run_result)

            if not args.json:
                for o in observations:
                    if o.flickered:
                        print(f"     {o.typed!r}: FLICKER "
                              f"(shown at {o.first_seen_ms}ms, "
                              f"erased at {o.lost_after_ms}ms)")
                    elif o.first_seen_ms is None:
                        print(f"     {o.typed!r}: NEVER APPEARED")
                    else:
                        print(f"     {o.typed!r}: ok (shown at {o.first_seen_ms}ms)")
                    print(f"        loop round-trip={o.loop_round_trip_ms}ms  "
                          f"screen={o.composer_on_screen!r}")

            # Ask this client why its frames were slow *before* stopping it, so a
            # long paint delay is attributed to a render stage instead of guessed.
            try:
                payload = json.loads(
                    client_cmd(rc_cmd, rc_resp, "draw-stats 16", timeout_s=5.0))
                run_result["draw_summary"] = payload.get("summary")
                run_result["redraw_schedule"] = payload.get("redraw_schedule")
                if not args.json:
                    print(f"     draw: {json.dumps(payload.get('summary'))}")
                    sched = payload.get("redraw_schedule") or {}
                    print(f"     sched: interval={sched.get('interval_ms')}ms "
                          f"reason={sched.get('current_full_frame_reason')} "
                          f"anim={sched.get('idle_animation_active')}")
            except Exception as e:  # noqa: BLE001
                if not args.json:
                    print(f"     (draw-stats unavailable: {e})")

            client.shutdown()

        total_flicker = sum(r["flicker_count"] for r in result["runs"])
        never = [t for r in result["runs"] for t in r["never_appeared"]]
        result["total_flicker"] = total_flicker
        result["flicker_reproduced"] = total_flicker > 0

        if args.json:
            print(json.dumps(result, indent=2))
        elif total_flicker:
            print(f"\n  FLICKER REPRODUCED: {total_flicker} keystroke(s) were "
                  f"drawn and then erased")
        elif never:
            print(f"\n  no flicker, but these never appeared: {never}")
        else:
            print("\n  clean: every keystroke appeared and stayed")
        return 1 if total_flicker else 0
    finally:
        for c in clients:
            c.shutdown()
        if server:
            for sig in (signal.SIGTERM, signal.SIGKILL):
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
