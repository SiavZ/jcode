#!/usr/bin/env python3
# Purpose: Test the benchmark, repro and update rehearsal harnesses offline.
# Invariants: No jcode server, model or real login is used.
# Outbound module/file tree:
# scripts/test_benchmark_harnesses.py
# ├── external: argparse [test]
# ├── external: contextlib [test]
# ├── external: http [test]
# ├── external: io [test]
# ├── external: json [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: subprocess [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: threading [test]
# ├── external: time [test]
# ├── external: unittest [test]
# ├── external: urllib [test]
# ├── scripts/bench_memory_cli.py
# ├── scripts/bench_memory_sessions.py
# ├── scripts/bench_memory_tools.py
# ├── scripts/benchmark_swarm.py
# ├── scripts/headless_bench_openai_tools.py
# ├── scripts/live_duplicate_markers.py
# ├── scripts/repro_input_lag.py
# ├── scripts/repro_live_duplicate.py
# ├── scripts/spawn_profile_runs.py
# ├── scripts/swarm_benchmark_workspace.py
# ├── scripts/swarm_test_client.py
# └── scripts/update_rehearsal_server.py
"""Offline tests for the benchmark and repro harnesses. No server, model or real login is used."""
import argparse
import contextlib
import http.server
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import urllib.error
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))

import bench_memory_cli
import bench_memory_sessions
from bench_memory_tools import ToolSpec
import benchmark_swarm
import headless_bench_openai_tools as openai_tools
from live_duplicate_markers import StageResult
import repro_input_lag
import repro_live_duplicate
import spawn_profile_runs
import swarm_benchmark_workspace
import swarm_test_client
from update_rehearsal_server import make_handler, Scenario


class MemoryBench(unittest.TestCase):
    SPEC = ToolSpec("fake", [sys.executable, "-c", ""], [sys.executable, "--version"],
                    extra_proc_patterns=("fake-daemon",))

    def test_running_tool_is_refused_and_never_killed(self):
        with patch.object(bench_memory_cli, "build_specs", return_value={"fake": self.SPEC}), \
             patch.object(bench_memory_cli, "collect_pattern_pids", return_value={4242}), \
             patch.object(sys, "argv", ["bench", "--sessions", "1", "--tools", "fake"]), \
             patch.object(os, "kill") as kill, contextlib.redirect_stderr(io.StringIO()) as err, \
             self.assertRaises(SystemExit):
            bench_memory_cli.main()
        self.assertIn("already running (pid 4242)", err.getvalue())
        kill.assert_not_called()

    def test_cleanup_kills_only_processes_of_this_run(self):
        with patch.object(bench_memory_cli, "collect_pattern_pids", return_value={4242, 4343}), \
             patch.object(bench_memory_cli, "has_env_entry", side_effect=lambda pid, _: pid == 4343), \
             patch.object(bench_memory_cli, "sum_tree_pss", return_value=(1.0, 1)), \
             patch.object(bench_memory_cli, "sum_tree_rss", return_value=1.0), \
             patch.object(bench_memory_cli, "terminate_pgroup"), patch.object(os, "kill") as kill:
            bench_memory_cli.run_tool(self.SPEC, 1, Path.cwd(), 5, 0)
        self.assertEqual([call.args[0] for call in kill.call_args_list], [4343])

    def test_tool_that_exits_at_once_is_reported_not_ready(self):
        launch = bench_memory_sessions.launch_interactive(
            [sys.executable, "-c", ""], Path.cwd(), os.environ.copy(), 10, 0)
        os.close(launch.master_fd)
        self.assertFalse(launch.ready)
        self.assertEqual(launch.pgid, launch.root_pid)


class OpenAITools(unittest.TestCase):
    def test_refresh_token_is_never_copied(self):
        with tempfile.TemporaryDirectory() as temp:
            root, home = Path(temp) / "bench", Path(temp) / "home"
            (home / ".jcode").mkdir(parents=True)
            (home / ".jcode/openai-auth.json").write_text(json.dumps({
                "active_openai_account": "a", "openai_accounts": [{
                    "label": "a", "id_token": "id", "access_token": "access-secret",
                    "refresh_token": "refresh-secret", "account_id": "x", "expires_at": 1}]}))
            env = {k: v for k, v in os.environ.items() if k != "OPENAI_API_KEY"}
            with patch.dict(os.environ, dict(env, HOME=str(home)), clear=True):
                openai_tools.provision_openai_homes(root, None)
            files = [path.read_text() for path in root.rglob("auth.json")]
        self.assertEqual(len(files), 3)
        for text in files:
            self.assertIn("access-secret", text)
            self.assertNotIn("refresh-secret", text)

    def test_read_until_keeps_buffered_lines_and_times_out_on_silence(self):
        code = r"import time; print('{\"n\": 1}\n{\"n\": 2}', flush=True); time.sleep(60)"
        proc = openai_tools.JsonLineProc([sys.executable, "-c", code], os.getcwd(), os.environ.copy())
        self.addCleanup(proc.proc.stdout.close)
        self.addCleanup(proc.proc.wait)
        self.addCleanup(proc.proc.stdin.close)
        self.addCleanup(proc.proc.kill)
        for wanted in (1, 2):
            self.assertIsNone(proc.read_until(lambda ev: "" if ev["n"] == wanted else None, 10))
        started = time.monotonic()
        self.assertEqual(proc.read_until(lambda ev: None, 0.2), "timeout")
        self.assertLess(time.monotonic() - started, 5)


class SpawnProfile(unittest.TestCase):
    def test_detached_server_is_stopped_with_the_client(self):
        server = subprocess.Popen(["sleep", "60"])
        self.addCleanup(server.wait)
        self.addCleanup(server.kill)

        def find(env, exclude):
            return server.pid if server.poll() is None else None

        with patch.object(spawn_profile_runs, "find_child_server", side_effect=find):
            spawn_profile_runs.profile_client_spawn("/bin/cat", 0.01, 0.1)
        self.assertIsNotNone(server.poll())


class LiveDuplicate(unittest.TestCase):
    def test_stage_without_a_reading_is_not_clean(self):
        good = [StageResult(name, "c", 1, {}) for name in (
            "fresh-resume", "second-attach/after-B-attach", "post-reload", "detach-reattach/reattach")]
        unchecked = repro_live_duplicate.unchecked_stages
        self.assertEqual(unchecked(good), [])
        self.assertEqual(unchecked([]), list(repro_live_duplicate.STAGES))
        good[2].error = "non-JSON history"
        self.assertEqual(unchecked(good), ["post-reload"])


class SwarmBenchmark(unittest.TestCase):
    def test_missing_cycle_count_is_not_the_baseline(self):
        with tempfile.TemporaryDirectory() as workspace:
            self.assertIsNone(swarm_benchmark_workspace.get_cycles(workspace))

    def test_trial_without_a_cycle_count_is_an_error(self):
        with patch.object(benchmark_swarm, "get_cycles", return_value=None), \
             patch.object(benchmark_swarm, "send_cmd", return_value=(True, '{"status": "completed"}', "")), \
             contextlib.redirect_stdout(io.StringIO()), self.assertRaises(RuntimeError):
            benchmark_swarm.poll_job("job", "session", "/none", time.time(), 5, 0, "single")

    def test_failed_trial_cannot_win(self):
        results = {"single": {"cycles": benchmark_swarm.BASELINE, "time_seconds": 1, "error": "broken"},
                   "swarm": {"cycles": 200000, "time_seconds": 1}}
        with contextlib.redirect_stdout(io.StringIO()) as out:
            benchmark_swarm.print_comparison(results)
        self.assertNotIn("Winner", out.getvalue())
        self.assertIn("ERROR", out.getvalue())


class InputLag(unittest.TestCase):
    def test_session_id_from_json_or_bare_answer(self):
        for answer in ('{"session_id": "s1", "friendly_name": "fox"}', "s1\n", "created s1"):
            with patch.object(repro_input_lag, "dbg", return_value=answer):
                self.assertEqual(repro_input_lag.create_session(Path("unused")), "s1")


class SwarmTestSessions(unittest.TestCase):
    def test_leftover_sessions_are_destroyed(self):
        sent = []

        def send(cmd, *_):
            sent.append(cmd)
            return True, '{"session_id": "s%d"}' % len(sent), ""

        with patch.object(swarm_test_client, "send_cmd", side_effect=send):
            first = swarm_test_client.create_session()
            second = swarm_test_client.create_session()
            swarm_test_client.destroy_session(first)
            swarm_test_client.destroy_leftover_sessions()
        self.assertEqual(sent[2:], [f"destroy_session:{first}", f"destroy_session:{second}"])
        self.assertEqual(swarm_test_client.OPEN_SESSIONS, [])


class RehearsalServer(unittest.TestCase):
    def test_range_at_or_past_the_end_is_416(self):
        with tempfile.TemporaryDirectory() as temp:
            tarball = Path(temp) / "asset"
            tarball.write_bytes(b"0123456789")
            args = argparse.Namespace(server_log=str(Path(temp) / "log"), rate=0, drop_at=None)
            handler = make_handler(Scenario(args, tarball, "", "asset", "1.0.0"))
            server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                def get(start):
                    url = f"http://127.0.0.1:{server.server_port}/asset.tar.gz"
                    return urllib.request.urlopen(
                        urllib.request.Request(url, headers={"Range": f"bytes={start}-"}), timeout=5)

                with get(4) as response:
                    self.assertEqual((response.status, response.read()), (206, b"456789"))
                for start in (10, 11):
                    with self.assertRaises(urllib.error.HTTPError) as caught:
                        get(start)
                    self.assertEqual(caught.exception.code, 416)
                    self.assertEqual(caught.exception.headers["Content-Range"], "bytes */10")
                    caught.exception.close()
            finally:
                server.shutdown()
                server.server_close()
                thread.join(timeout=5)


if __name__ == "__main__":
    unittest.main()
