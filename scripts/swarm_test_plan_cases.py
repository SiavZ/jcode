# Purpose: Test plan approval and rejection between swarm sessions.
# Invariants: Only the coordinator may approve a plan.
# Outbound module/file tree:
# scripts/swarm_test_plan_cases.py
# ├── external: json [test]
# ├── external: os [test]
# └── scripts/swarm_test_client.py
"""Swarm integration tests for plan approval and rejection."""

import json
import os

from swarm_test_client import (
    create_session, destroy_session, get_coordinator, get_swarm_id, send_cmd, TEST_DIR,
)


def test_plan_approval():
    """Test plan proposal and approval workflow."""
    print("\n" + "=" * 60)
    print("Test: Plan Approval Workflow")
    print("=" * 60)

    os.makedirs(TEST_DIR, exist_ok=True)

    s1 = create_session()
    s2 = create_session()
    swarm_id = get_swarm_id()
    coordinator = get_coordinator(swarm_id)
    agent = s2 if coordinator == s1 else s1

    print(f"Coordinator: {coordinator[:20]}...")
    print(f"Agent: {agent[:20]}...")

    success = True

    # Get plan item count before approval
    ok, output, _ = send_cmd(f"swarm:plan_version:{swarm_id}")
    items_before = 0
    if ok:
        items_before = json.loads(output).get('item_count', 0)
        print(f"Plan items before: {items_before}")

    # Agent proposes a plan via shared context
    plan_items = [
        {"id": "approval_test_1", "content": "Implement feature X", "status": "pending", "priority": "normal"}
    ]
    plan_json = json.dumps(plan_items)
    proposal_key = f"plan_proposal:{agent}"

    ok, output, err = send_cmd(
        f"swarm:set_context:{agent} {proposal_key} {plan_json}"
    )
    print(f"Plan proposal shared: ok={ok}")
    if not ok:
        print(f"  Error: {err or output}")
        success = False

    # Verify proposal is in context
    ok, output, err = send_cmd(f"swarm:context:{swarm_id}:{proposal_key}")
    print(f"Read proposal: ok={ok}")
    if not ok:
        print(f"  Error: {err or output}")
        success = False

    # Coordinator approves
    ok, output, err = send_cmd(f"swarm:approve_plan:{coordinator} {agent}")
    print(f"Approve plan: ok={ok}")
    if ok:
        data = json.loads(output)
        print(f"  Items added: {data.get('items_added')}")
        print(f"  Plan version: {data.get('plan_version')}")
    else:
        print(f"  Error: {err or output}")
        success = False

    # Verify proposal was removed from context
    ok, _, _ = send_cmd(f"swarm:context:{swarm_id}:{proposal_key}")
    proposal_removed = not ok
    print(f"Proposal removed after approval: {proposal_removed}")
    if not proposal_removed:
        print("  ✗ Proposal still exists after approval")
        success = False

    # Verify plan grew
    ok, output, _ = send_cmd(f"swarm:plan_version:{swarm_id}")
    if ok:
        data = json.loads(output)
        items_after = data.get('item_count', 0)
        print(f"Plan items after: {items_after} (was {items_before})")
        if items_after <= items_before:
            print("  ✗ Plan did not grow after approval")
            success = False

    destroy_session(s1)
    destroy_session(s2)

    if success:
        print("✓ Plan approval workflow completed successfully")
    else:
        print("✗ Plan approval workflow had failures")
    return success


def test_plan_rejection():
    """Test plan rejection workflow."""
    print("\n" + "=" * 60)
    print("Test: Plan Rejection Workflow")
    print("=" * 60)

    os.makedirs(TEST_DIR, exist_ok=True)

    s1 = create_session()
    s2 = create_session()
    swarm_id = get_swarm_id()
    coordinator = get_coordinator(swarm_id)
    agent = s2 if coordinator == s1 else s1

    print(f"Coordinator: {coordinator[:20]}...")
    print(f"Agent: {agent[:20]}...")

    success = True

    # Get plan version before
    ok, output, _ = send_cmd(f"swarm:plan_version:{swarm_id}")
    version_before = 0
    if ok:
        version_before = json.loads(output).get('version', 0)

    # Share a plan proposal
    plan_items = [{"id": "reject_test_1", "content": "Bad idea", "status": "pending", "priority": "normal"}]
    plan_json = json.dumps(plan_items)
    proposal_key = f"plan_proposal:{agent}"

    ok, _, err = send_cmd(f"swarm:set_context:{agent} {proposal_key} {plan_json}")
    print(f"Plan proposal shared: ok={ok}")
    if not ok:
        print(f"  Error: {err}")
        success = False

    # Coordinator rejects the plan
    ok, output, err = send_cmd(
        f"swarm:reject_plan:{coordinator} {agent} Not aligned with goals"
    )
    print(f"Reject plan: ok={ok}")
    if ok:
        data = json.loads(output)
        print(f"  Rejected: {data.get('rejected')}")
    else:
        print(f"  Error: {err or output}")
        success = False

    # Verify proposal was removed
    ok, _, _ = send_cmd(f"swarm:context:{swarm_id}:{proposal_key}")
    proposal_removed = not ok
    print(f"Proposal removed after rejection: {proposal_removed}")
    if not proposal_removed:
        success = False

    # Verify plan version didn't change (rejected plans don't modify the plan)
    ok, output, _ = send_cmd(f"swarm:plan_version:{swarm_id}")
    if ok:
        version_after = json.loads(output).get('version', 0)
        plan_unchanged = version_after == version_before
        print(f"Plan version unchanged: {plan_unchanged} ({version_before} → {version_after})")
        if not plan_unchanged:
            success = False

    destroy_session(s1)
    destroy_session(s2)

    if success:
        print("✓ Plan rejection workflow completed successfully")
    else:
        print("✗ Plan rejection workflow had failures")
    return success


def test_coordinator_only_approval():
    """Test that non-coordinators cannot approve plans."""
    print("\n" + "=" * 60)
    print("Test: Coordinator-Only Approval")
    print("=" * 60)

    os.makedirs(TEST_DIR, exist_ok=True)

    s1 = create_session()
    s2 = create_session()
    swarm_id = get_swarm_id()
    coordinator = get_coordinator(swarm_id)
    non_coordinator = s2 if coordinator == s1 else s1

    print(f"Coordinator: {coordinator[:20]}...")
    print(f"Non-coordinator: {non_coordinator[:20]}...")

    # Try to approve from non-coordinator
    ok, output, err = send_cmd(
        f"swarm:approve_plan:{non_coordinator} {coordinator}"
    )
    print(f"Non-coordinator approve attempt: ok={ok}")
    if not ok:
        print(f"  Error (expected): {output[:80]}")

    combined = (err + output).lower()
    success = not ok and "coordinator" in combined

    destroy_session(s1)
    destroy_session(s2)

    if success:
        print("✓ Non-coordinator approval correctly rejected")
    else:
        print("✗ Non-coordinator was not properly rejected")
    return success
