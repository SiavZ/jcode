#!/usr/bin/env python3
"""Offline tests for bench_headless_memory.py. No tool, model or login is used."""

import os
import sys
import time
import unittest

import bench_headless_memory


class JsonLineProcTests(unittest.TestCase):
    def test_read_until_keeps_buffered_lines_and_times_out_on_silence(self):
        code = r"import time; print('{\"n\": 1}\n{\"n\": 2}', flush=True); time.sleep(60)"
        proc = bench_headless_memory.JsonLineProc(
            [sys.executable, "-c", code], os.getcwd(), os.environ.copy())
        self.addCleanup(proc.proc.stdout.close)
        self.addCleanup(proc.proc.wait)
        self.addCleanup(proc.proc.stdin.close)
        self.addCleanup(proc.proc.kill)
        for wanted in (1, 2):
            self.assertIsNone(proc.read_until(lambda ev: "" if ev["n"] == wanted else None, 10))
        started = time.monotonic()
        self.assertEqual(proc.read_until(lambda ev: None, 0.2), "timeout")
        self.assertLess(time.monotonic() - started, 5)


if __name__ == "__main__":
    unittest.main()
