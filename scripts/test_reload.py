#!/usr/bin/env python3
# Purpose: Run the reload test suite against a running jcode server.
# Invariants: The exit status is not zero when a test failed.
# Outbound module/file tree:
# scripts/test_reload.py
# ├── external: argparse [test]
# ├── external: os [test]
# ├── external: sys [test]
# ├── scripts/reload_test_cases.py
# └── scripts/reload_test_client.py
"""
Comprehensive test suite for the selfdev reload mechanism.

Tests the full reload lifecycle to catch hangs and race conditions:
  1. Debug socket connectivity and sessions listing
  2. Reload context file I/O
  3. Graceful shutdown path: idle sessions skip quickly
  4. Multiple idle sessions - instantaneous shutdown check
  5. Canary binary path resolution
  6. Reload-info file write/read
  7. Rapid server requests (deadlock probe)
  8. selfdev status tool via debug socket
  9. Session shutdown_signals registration
  10. Watch channel semantics (signal not dropped)
  11. InterruptSignal pre-set fast path
  12. Graceful shutdown 2s timeout constant
  13. send_reload_signal non-blocking (fires and returns)
  14. Reload context session_id filtering
  15. Stale reload-info detection

Run with:
  python3 scripts/test_reload.py [--verbose]
"""

import argparse
import os
import sys

from reload_test_client import dbg, jcode_debug_socket
import reload_test_cases
from reload_test_cases import ALL_TESTS, results

POLL_INTERVAL = 0.05


# ── pre-flight ─────────────────────────────────────────────────────────────────

def check_server_up():
    dbg_sock = jcode_debug_socket()
    if not os.path.exists(dbg_sock):
        raise RuntimeError(
            f"Debug socket not found at {dbg_sock}.\n"
            "  Start jcode server first:\n"
            "    jcode serve   (or just launch jcode in the repo)"
        )
    try:
        r = dbg("sessions", timeout=5)
        if r.get("ok") is False:
            raise RuntimeError(f"sessions failed: {r}")
    except TimeoutError:
        raise RuntimeError("Debug socket exists but server not responding (timeout)")
    print(f"  Server up: {dbg_sock}")


# ── main ──────────────────────────────────────────────────────────────────────

def main():
    parser = argparse.ArgumentParser(
        description="Test jcode selfdev reload mechanism",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__
    )
    parser.add_argument("--verbose", "-v", action="store_true", help="Show detailed output")
    parser.add_argument("--test", "-t", metavar="FILTER",
                        help="Run only tests whose name contains FILTER")
    args = parser.parse_args()
    reload_test_cases.verbose = args.verbose

    print("\n╔══════════════════════════════════════════════════════════╗")
    print("║      jcode selfdev reload test suite                    ║")
    print("╚══════════════════════════════════════════════════════════╝\n")

    print("Pre-flight:")
    try:
        check_server_up()
    except RuntimeError as e:
        print(f"\n❌ Pre-flight failed: {e}")
        sys.exit(1)
    print()

    tests_to_run = ALL_TESTS
    if args.test:
        fil = args.test.lower()
        tests_to_run = [t for t in ALL_TESTS if fil in t._name.lower()]
        print(f"Running {len(tests_to_run)} tests matching '{args.test}':\n")
    else:
        print(f"Running {len(tests_to_run)} tests:\n")

    for fn in tests_to_run:
        fn()
        print(results[-1])

    passed = sum(1 for r in results if r.passed)
    failed = len(results) - passed
    total_time = sum(r.duration for r in results)

    print(f"\n{'─'*62}")
    print(f"  {passed}/{len(results)} passed  ({total_time:.2f}s total)")

    if failed:
        print(f"\n  Failed:")
        for r in results:
            if not r.passed:
                print(f"    • {r.name}")
                if r.error:
                    print(f"      {r.error}")

    print()
    sys.exit(0 if failed == 0 else 1)


if __name__ == "__main__":
    main()
