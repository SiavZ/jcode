#!/usr/bin/env python3
# Purpose: Check swarm coordination through the debug socket.
# Invariants: It needs a running server and exits with an error when a test failed.
# Outbound module/file tree:
# scripts/test_swarm.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: shutil [test]
# ├── external: sys [test]
# ├── external: traceback [test]
# ├── scripts/swarm_test_client.py
# └── scripts/swarm_test_plan_cases.py
"""
Test swarm coordination features via the debug socket.

Uses debug commands directly (not tool:communicate) to avoid
blocking I/O issues with the main socket.

Tests:
1. Coordinator election (first-created session gets coordinator)
2. Communication (broadcast, DM via debug commands)
3. Invalid DM recipient validation
4. Swarm_id for non-git directories
5. Plan approval workflow
6. Plan rejection workflow
7. Coordinator-only approval enforcement
"""

import json
import os
import sys

from swarm_test_client import (
    create_session, DEBUG_SOCKET, destroy_leftover_sessions, destroy_session, get_coordinator,
    get_swarm_id, send_cmd, TEST_DIR,
)
from swarm_test_plan_cases import test_coordinator_only_approval, test_plan_approval, test_plan_rejection


def test_coordinator_election():
    """Test that the first-created session becomes coordinator."""
    print("\n" + "=" * 60)
    print("Test: Coordinator Election")
    print("=" * 60)

    os.makedirs(TEST_DIR, exist_ok=True)

    s1 = create_session()
    s2 = create_session()
    swarm_id = get_swarm_id()

    print(f"Session 1 (first): {s1[:20]}...")
    print(f"Session 2 (second): {s2[:20]}...")

    # First-created session should be coordinator
    actual_coordinator = get_coordinator(swarm_id)
    print(f"Actual coordinator: {actual_coordinator[:20]}...")

    success = actual_coordinator == s1
    if success:
        print("✓ First-created session is the coordinator")
    else:
        print("✗ Coordinator is not the first-created session")

    # Also verify via swarm:roles
    ok, output, _ = send_cmd("swarm:roles")
    if ok:
        roles = json.loads(output)
        coord_roles = [r for r in roles if r.get('is_coordinator')]
        if coord_roles:
            print(f"  Role-based coordinator: {coord_roles[0]['session_id'][:20]}...")
        else:
            print("  Warning: No coordinator found via swarm:roles")

    destroy_session(s1)
    destroy_session(s2)
    return success


def test_communication():
    """Test broadcast and DM communication via debug commands."""
    print("\n" + "=" * 60)
    print("Test: Communication (broadcast, DM, members)")
    print("=" * 60)

    os.makedirs(TEST_DIR, exist_ok=True)

    s1 = create_session()
    s2 = create_session()
    swarm_id = get_swarm_id()

    print(f"Session 1: {s1[:20]}...")
    print(f"Session 2: {s2[:20]}...")

    success = True

    # Test broadcast
    ok, output, err = send_cmd(f"swarm:broadcast:{swarm_id} Hello swarm!", s1)
    print(f"Broadcast: ok={ok}")
    if ok:
        data = json.loads(output)
        print(f"  Sent to {data.get('sent_to', 0)} members")
    else:
        print(f"  Error: {err or output}")
        success = False

    # Test DM (notify)
    ok, output, err = send_cmd(f"swarm:notify:{s2} Hello agent!", s1)
    print(f"DM: ok={ok}")
    if ok:
        data = json.loads(output)
        print(f"  Sent to: {data.get('sent_to', '')[:20]}...")
    else:
        print(f"  Error: {err or output}")
        success = False

    # Test list members
    ok, output, err = send_cmd("swarm:members")
    print(f"Members list: ok={ok}")
    if ok:
        members = json.loads(output)
        member_ids = [m['session_id'] for m in members]
        if s1 in member_ids and s2 in member_ids:
            print(f"  Both sessions found in {len(members)} members")
        else:
            print("  ✗ Missing sessions in member list")
            success = False

    destroy_session(s1)
    destroy_session(s2)

    if success:
        print("✓ Communication tests passed")
    else:
        print("✗ Communication tests had failures")
    return success


def test_invalid_dm():
    """Test that DM to non-existent session returns error."""
    print("\n" + "=" * 60)
    print("Test: Invalid DM Recipient")
    print("=" * 60)

    os.makedirs(TEST_DIR, exist_ok=True)

    s1 = create_session()
    print(f"Session: {s1[:20]}...")

    fake_session = "nonexistent_session_12345"
    ok, output, err = send_cmd(f"swarm:notify:{fake_session} Hello?", s1)

    print(f"DM to fake session: ok={ok}")
    combined = (err + output).lower()
    if not ok:
        print(f"  Error (expected): {output[:80]}")

    success = not ok and ("unknown session" in combined or "not in swarm" in combined)

    destroy_session(s1)

    if success:
        print("✓ Invalid DM correctly rejected")
    else:
        print("✗ Invalid DM was not properly rejected")
    return success


def test_swarm_id_non_git():
    """Test that non-git directories get a raw path swarm_id (not .git-based)."""
    print("\n" + "=" * 60)
    print("Test: Non-Git Directory Swarm ID")
    print("=" * 60)

    non_git_dir = "/tmp/non-git-test"
    os.makedirs(non_git_dir, exist_ok=True)

    import shutil
    git_dir = os.path.join(non_git_dir, ".git")
    if os.path.exists(git_dir):
        shutil.rmtree(git_dir)

    try:
        s1 = create_session(non_git_dir)
        print(f"Session: {s1[:20]}...")

        # Check swarm:id — non-git dirs get raw path, is_git_repo=false
        ok, output, _ = send_cmd(f"swarm:id:{non_git_dir}")
        print(f"Swarm ID check: ok={ok}")
        not_git = False
        if ok:
            data = json.loads(output)
            not_git = data.get('is_git_repo') == False
            print(f"  swarm_id: {data.get('swarm_id')}")
            print(f"  is_git_repo: {data.get('is_git_repo')}")
            print(f"  source: {data.get('source')}")

        # Verify the session's swarm_id doesn't contain .git
        ok2, output2, _ = send_cmd(f"swarm:session:{s1}")
        no_git_in_swarm = False
        if ok2:
            sess_data = json.loads(output2)
            swarm_id = sess_data.get('swarm_id') or ''
            no_git_in_swarm = '.git' not in swarm_id
            print(f"  Session swarm_id: {swarm_id}")

        destroy_session(s1)

        success = not_git and no_git_in_swarm
        if success:
            print("✓ Non-git directory correctly identified")
        else:
            print("✗ Non-git directory handling incorrect")
        return success

    except Exception as e:
        print(f"✗ Error: {e}")
        return False


def main():
    """Run all tests."""
    print("=" * 60)
    print("Swarm Integration Tests")
    print("=" * 60)

    if not os.path.exists(DEBUG_SOCKET):
        print(f"Error: Debug socket not found: {DEBUG_SOCKET}")
        print("Make sure jcode server is running with debug_control enabled:")
        print("  touch ~/.jcode/debug_control")
        print("  jcode serve")
        sys.exit(1)

    results = []

    tests = [
        ("Coordinator Election", test_coordinator_election),
        ("Communication", test_communication),
        ("Invalid DM", test_invalid_dm),
        ("Non-Git Swarm ID", test_swarm_id_non_git),
        ("Plan Approval", test_plan_approval),
        ("Plan Rejection", test_plan_rejection),
        ("Coordinator-Only Approval", test_coordinator_only_approval),
    ]

    for name, test_fn in tests:
        try:
            result = test_fn()
            results.append((name, result))
        except Exception as e:
            print(f"✗ {name} failed with exception: {e}")
            import traceback
            traceback.print_exc()
            results.append((name, False))
        finally:
            destroy_leftover_sessions()

    # Summary
    print("\n" + "=" * 60)
    print("Summary")
    print("=" * 60)

    passed = sum(1 for _, r in results if r)
    total = len(results)

    for name, result in results:
        status = "✓ PASS" if result else "✗ FAIL"
        print(f"  {status}: {name}")

    print(f"\n{passed}/{total} tests passed")

    if passed == total:
        print("\nAll tests passed!")
        sys.exit(0)
    else:
        print("\nSome tests failed.")
        sys.exit(1)


if __name__ == "__main__":
    main()
