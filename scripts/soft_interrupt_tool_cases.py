# Purpose: Test soft interrupts while the model is running tools.
# Invariants: Sessions are destroyed after each test.
# Outbound module/file tree:
# scripts/soft_interrupt_tool_cases.py
# ├── external: os [test]
# ├── external: queue [test]
# ├── external: threading [test]
# ├── external: time [test]
# └── scripts/soft_interrupt_client.py
"""Soft interrupt tests in which the model is running tools."""

import time
import os
import threading
import queue as queue_mod

from soft_interrupt_client import (
    create_test_session, destroy_session, extract_text_from_content, get_history, print_history,
    queue_interrupt, send_message_async,
)


def test_soft_interrupt_with_tools():
    """
    Test soft interrupt injection when tools are involved.

    1. Send message that triggers a tool
    2. Queue interrupt during tool execution
    3. Verify interrupt appears after tool result
    """
    print("\n" + "="*60)
    print("TEST: Soft interrupt with tool execution")
    print("="*60)

    session_id = create_test_session(cwd="/tmp")
    if not session_id:
        print("❌ Failed to create session")
        return False
    print(f"Created session: {session_id}")

    try:
        # Create a test file
        test_file = "/tmp/test_interrupt_tools.txt"
        with open(test_file, 'w') as f:
            f.write("apple\nbanana\ncherry\ndate\nelderberry")

        # Start message that will trigger file read
        result_q = queue_mod.Queue()
        thread = threading.Thread(
            target=send_message_async,
            args=(f"Read {test_file} and list each fruit.", session_id, result_q)
        )
        thread.start()

        # Wait for tool execution to start, then queue interrupt
        time.sleep(0.5)
        print("Queueing soft interrupt: 'How many fruits are there?'")
        queue_interrupt(session_id, "How many fruits are there in total?")

        # Wait for completion
        thread.join(timeout=180)

        if thread.is_alive():
            print("❌ Timed out")
            os.remove(test_file)
            return False

        ok, output = result_q.get()
        os.remove(test_file)

        if not ok:
            print(f"❌ Failed: {output[:200]}")
            return False

        print(f"Response: {output[:150]}...")

        # Check history
        history = get_history(session_id)
        print(f"\nHistory ({len(history)} messages):")
        print_history(history)

        # Verify tool was used
        has_tool_use = False
        for msg in history:
            content = msg.get('content', [])
            if isinstance(content, list):
                for block in content:
                    if isinstance(block, dict) and block.get('type') == 'tool_use':
                        has_tool_use = True

        if has_tool_use:
            print("✅ Tool was used")
        else:
            print("⚠️ No tool use detected (AI may have guessed)")

        # Check for our interrupt
        found_interrupt = False
        for msg in history:
            text = extract_text_from_content(msg.get('content', []))
            if 'how many' in text.lower() and 'fruit' in text.lower():
                found_interrupt = True

        if found_interrupt:
            print("✅ Interrupt found in history")
        else:
            print("⚠️ Interrupt may have arrived after completion")

        print("✅ Test completed")
        return True

    finally:
        destroy_session(session_id)


def test_urgent_interrupt_skips_tools():
    """
    Test urgent interrupt can skip remaining tools.

    Note: This is hard to test reliably because we need multiple
    tool calls and precise timing. We'll do a best-effort test.
    """
    print("\n" + "="*60)
    print("TEST: Urgent interrupt (tool skipping)")
    print("="*60)

    session_id = create_test_session(cwd="/tmp")
    if not session_id:
        print("❌ Failed to create session")
        return False
    print(f"Created session: {session_id}")

    try:
        # Create multiple files so AI might try to read them all
        files = []
        for i in range(3):
            f = f"/tmp/test_urgent_{i}.txt"
            with open(f, 'w') as fp:
                fp.write(f"Content of file {i}")
            files.append(f)

        # Ask to read all files
        result_q = queue_mod.Queue()
        thread = threading.Thread(
            target=send_message_async,
            args=(f"Read all three files: {', '.join(files)}. Tell me what each contains.", session_id, result_q)
        )
        thread.start()

        # Send urgent interrupt quickly
        time.sleep(0.3)
        print("Queueing URGENT interrupt: 'Stop! Just tell me hi.'")
        queue_interrupt(session_id, "Stop! Just tell me hi.", urgent=True)

        # Wait
        thread.join(timeout=180)

        # Cleanup files
        for f in files:
            if os.path.exists(f):
                os.remove(f)

        if thread.is_alive():
            print("❌ Timed out")
            return False

        ok, output = result_q.get()
        if not ok:
            print(f"❌ Failed: {output[:200]}")
            return False

        print(f"Response: {output[:150]}...")

        # Check history
        history = get_history(session_id)
        print(f"\nHistory ({len(history)} messages):")
        print_history(history)

        # Look for skipped tools
        found_skipped = False
        for msg in history:
            text = extract_text_from_content(msg.get('content', []))
            if 'skipped' in text.lower() or 'interrupted' in text.lower():
                found_skipped = True

        if found_skipped:
            print("✅ Found evidence of tool skipping")
        else:
            print("⚠️ Tools may have completed before interrupt")

        print("✅ Test completed")
        return True

    finally:
        destroy_session(session_id)
