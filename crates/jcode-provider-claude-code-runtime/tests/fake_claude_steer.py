# Purpose: Run a scripted tool loop that takes, defers and withdraws steers like the real CLI.
# Invariants: Keep the lifecycle order recorded from claude 2.1.358 and let tests gate every tool.
# Outbound module/file tree:
# crates/jcode-provider-claude-code-runtime/tests/fake_claude_steer.py
# ├── external: os [test]
# ├── external: queue [test]
# ├── external: threading [test]
# └── external: time [test]
# Inbound consuming file tree:
# crates/jcode-provider-claude-code-runtime/tests/fake_claude_steer.py
# ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
# └── crates/jcode-provider-claude-code-runtime/tests/fake_claude.py
"""The `steps` command of fake_claude.py: a tool loop that takes steers.

Mirrors claude 2.1.358, probed 2026-12-25: a user line sent mid-turn is
acknowledged "queued" at once and "started" after the running tool's result. One
sent after the last tool starts right after the turn's `result`, as the next
command. `cancel_async_message` withdraws a queued one. An interrupt does not.

Options after `steps`: a tool count, then `nocancel` (withdrawing fails),
`late` (wait for a steer during the final text), `stuck` (late, but the
steer never starts), `dies` (late, but the process exits instead) or
`limited` (late, and the first steer's run is cut by the usage limit).
A tool runs until `<state>/step-N` exists, so tests control the timing.
"""

import os
import queue
import threading
import time

state_dir = os.environ.get("FAKE_CLAUDE_STATE", "/tmp")


class Steps:
    def __init__(self, send, read_line, assistant_text, result, session_id):
        self.send, self.assistant_text, self.result = send, assistant_text, result
        self.read_line, self.session_id = read_line, session_id

    def lifecycle(self, uuid, state):
        self.send({"type": "command_lifecycle", "command_uuid": uuid, "state": state})

    def poll(self, until, options):
        """Handle stdin until `until()` or an interrupt. True when interrupted."""
        while not until():
            try:
                msg = self.inbox.get(timeout=0.02)
            except queue.Empty:
                continue
            if msg["type"] == "user":
                text = " ".join(b["text"] for b in msg["message"]["content"] if b["type"] == "text")
                self.waiting.append((msg["uuid"], text))
                self.lifecycle(msg["uuid"], "queued")
            elif msg["type"] == "control_request":
                request, body = msg["request"], {}
                if request["subtype"] == "cancel_async_message":
                    uuid = request["message_uuid"]
                    known = any(w[0] == uuid for w in self.waiting) and "nocancel" not in options
                    if known:
                        self.waiting = [w for w in self.waiting if w[0] != uuid]
                        self.lifecycle(uuid, "cancelled")
                    body = {"cancelled": known}
                self.send({"type": "control_response", "response": {
                    "subtype": "success", "request_id": msg["request_id"], "response": body}})
                if request["subtype"] == "interrupt":
                    return True
        return False

    def take(self):
        """Start every waiting steer and return their texts."""
        taken, self.waiting = self.waiting, []
        for uuid, _ in taken:
            self.lifecycle(uuid, "started")
        return taken

    def run(self, prompt, options):
        self.inbox, self.waiting = queue.Queue(), []

        def pump():
            try:
                while True:
                    self.inbox.put(self.read_line())
            except SystemExit:
                os._exit(0)

        # The process keeps this reader: a `steps` turn is a child's last.
        threading.Thread(target=pump, daemon=True).start()
        self.lifecycle(prompt, "queued")
        self.lifecycle(prompt, "started")
        for step in range(1, int(options[0]) + 1):
            tool = f"toolu_step{step}"
            self.send({"type": "assistant", "parent_tool_use_id": None, "session_id": self.session_id,
                       "message": {"id": f"msg_step{step}", "role": "assistant", "content": [
                           {"type": "tool_use", "id": tool, "name": "Bash", "input": {"command": f"step {step}"}}]}})
            gate = os.path.join(state_dir, f"step-{step}")
            if self.poll(lambda: os.path.exists(gate), options):
                self.interrupted(prompt)
                return self.idle(options)
            self.send({"type": "user", "parent_tool_use_id": None, "session_id": self.session_id,
                       "message": {"role": "user", "content": [
                           {"tool_use_id": tool, "type": "tool_result", "content": f"step {step} done"}]}})
            for uuid, text in self.take():
                self.assistant_text(f"steered:{text}")
                self.lifecycle(uuid, "completed")
        self.assistant_text("final")
        if {"late", "stuck", "dies", "limited"} & set(options):
            self.poll(lambda: self.waiting, options)
        self.result(prompt)
        self.lifecycle(prompt, "completed")
        if "dies" in options:
            os._exit(1)
        self.idle(options)

    def interrupted(self, prompt):
        self.result(prompt, subtype="error_during_execution", is_error=True,
                    extra={"terminal_reason": "aborted_tools"})
        self.lifecycle(prompt, "cancelled")

    def idle(self, options):
        """Between turns, run whatever is queued as the next command."""
        while True:
            if "stuck" not in options and self.waiting:
                time.sleep(0.05)
                taken = self.take()
                for _, text in taken:
                    self.assistant_text(f"ran:{text}")
                ended = {"user_message_uuids": [uuid for uuid, _ in taken]}
                if "limited" in options:
                    options = [option for option in options if option != "limited"]
                    self.send({"type": "rate_limit_event", "rate_limit_info": {
                        "status": "rejected", "resetsAt": 4102444800, "rateLimitType": "five_hour"}})
                    ended |= {"is_error": True, "api_error_status": 429}
                self.result(taken[0][0], extra=ended)
                for uuid, _ in taken:
                    self.lifecycle(uuid, "completed")
            before = len(self.waiting)
            self.poll(lambda: len(self.waiting) > before or ("stuck" not in options and self.waiting), options)
