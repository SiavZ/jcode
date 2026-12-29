#!/usr/bin/env python3
# Purpose: Answer scripted prompts and emit controlled native task, tool, usage and failure events.
# Invariants: Keep protocol records on stdout and use the harness-provided directory for state.
# Outbound module/file tree:
# crates/jcode-provider-claude-code-runtime/tests/fake_claude.py
# ├── crates/jcode-provider-claude-code-runtime/tests/fake_claude_startup.py
# ├── crates/jcode-provider-claude-code-runtime/tests/fake_claude_steer.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: sys [test]
# ├── external: threading [test]
# ├── external: time [test]
# └── external: uuid [test]
# Inbound consuming file tree:
# crates/jcode-provider-claude-code-runtime/tests/fake_claude.py
# ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
# └── crates/jcode-provider-claude-code-runtime/tests/cases/windows_launcher.rs
"""Fake `claude` for jcode's Claude Code runtime tests.
Speaks the Agent SDK stream-json protocol the same way the real CLI does
(shapes copied from captures of claude 2.1.289). Behaviour is chosen by the
first word of each user prompt:
  text        -> stream "Hello from fake claude" and finish
  tool        -> Claude Code runs its own Read tool (assistant tool_use + user tool_result)
  perm        -> ask can_use_tool for Write, report the decision as text
  mcp         -> call the jcode SDK MCP tool `echo` and report its result
  ratelimit   -> rejected rate_limit_event, then park until interrupted
  limit       -> rejected rate_limit_event, then end the turn itself (the real CLI)
  bgagent     -> end the turn, then a background subagent calls the jcode MCP
                 tool, then a follow-up turn of the CLI's own (the real CLI)
  queuedlimit -> the CLI's own follow-up, queued ahead of ours, is rejected for a limit
  lateresult  -> a subagent's jcode MCP call is still open when the turn ends
  limitmid    -> our turn is rejected mid-round (a 2nd word: after a finished round), then the CLI's own
  selfdone    -> end the turn (a number: after that many tool rounds; selfstop: when interrupted;
                 no text, selfwork: at a limit, selfopen: a call open), then a self-started turn
  steps N     -> N tool calls, taking steers at each boundary like the real CLI;
                 steers left at the end run as the next command (see fake_claude_steer.py)
  acked       -> a plain answer, acknowledged with command_lifecycle (the real CLI)
  preack      -> a self-started turn's limit rejection lands before ours is acknowledged
  racefollow  -> a self-started turn's result (no uuids) lands inside our prompt's turn
  authfail    -> authentication_failed assistant error + 401 result
  crash       -> exit(3) before answering (only once per FAKE_CLAUDE_STATE dir, see `crash`)
  slow        -> park until interrupted
  session     -> reply with the argv session flags it was started with
  system      -> reply with the appendSystemPrompt from `initialize`
Every invocation's argv is appended to $FAKE_CLAUDE_LOG, and every stdin
message is recorded alongside its PID in $FAKE_CLAUDE_LOG.stdin.
"""
import json
import os
import sys
import threading
import time
import uuid
sys.dont_write_bytecode = True
from fake_claude_startup import (agent_call, before_exit, crash, deaf, initialize, late_host, mcp_handshake, send, set_mode, stall, start,
                                 exit_with_receipt, queued_once, usage)
from fake_claude_steer import Steps
log_path = os.environ.get("FAKE_CLAUDE_LOG")
state_dir = os.environ.get("FAKE_CLAUDE_STATE", "/tmp")
session_id, resume, model, expose_mcp = start(sys.argv[1:], log_path, state_dir)
counter = [0]

def control_request(request):
    counter[0] += 1
    rid = f"cli-{counter[0]}"
    send({"type": "control_request", "request_id": rid, "request": request})
    return rid


def read_line():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    message = json.loads(line)
    if log_path:
        with open(log_path + ".stdin", "a") as f:
            f.write(json.dumps({"pid": os.getpid(), "message": message}) + "\n")
    return message

interrupted = [False]

def wait_response(rid):
    """Read stdin until the control_response for rid arrives."""
    while True:
        msg = read_line()
        if msg.get("type") == "control_response" and msg["response"].get("request_id") == rid:
            return msg["response"]
        if msg.get("type") == "control_request":
            handle_host_control(msg)
            if interrupted[0]:
                return None


def next_prompt():
    while (msg := read_line()).get("type") != "user":
        if msg.get("type") == "control_request": handle_host_control(msg)

def handle_host_control(msg):
    req = msg["request"]
    sub = req.get("subtype")
    rid = msg["request_id"]
    if sub == "initialize":
        global append_system_prompt
        append_system_prompt = req.get("appendSystemPrompt", "")
        if req.get("sdkMcpServers") and expose_mcp:
            global mcp_tools
            mcp_tools = mcp_handshake(control_request, wait_response)
        send({"type": "control_response", "response": initialize(rid, state_dir)})
    elif sub == "interrupt":
        interrupted[0] = True
        send({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": {}}})
    elif sub == "set_model" and not os.path.exists(os.path.join(state_dir, "refuse-model")):
        global model
        model = req.get("model", model)
        send({"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": {}}})
    else:
        send(usage(rid) if sub == "get_usage" else set_mode(req, rid, state_dir))


mcp_tools, append_system_prompt, last_prompt = [], "", None

def assistant_text(text, msg_id=None):
    send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id,
          "message": {"id": msg_id or f"msg_{uuid.uuid4().hex[:12]}", "role": "assistant", "model": model,
                      "content": [{"type": "text", "text": text}],
                      "usage": {"input_tokens": 5, "output_tokens": 7}}})

def result(user_uuid, subtype="success", is_error=False, extra=None):
    body = {"type": "result", "subtype": subtype, "is_error": is_error, "num_turns": 1,
            "session_id": session_id, "stop_reason": "end_turn", "result": "",
            "usage": {"input_tokens": 5, "output_tokens": 7}}
    if user_uuid:
        body["user_message_uuids"] = [user_uuid]
    if extra:
        body.update(extra)
    send(body)


def park_until_interrupt(user_uuid):
    while not interrupted[0]:
        msg = read_line()
        if msg.get("type") == "control_request":
            handle_host_control(msg)
    result(user_uuid, subtype="error_during_execution", is_error=True,
           extra={"terminal_reason": "aborted_streaming", "errors": ["Request was aborted (interrupt)"]})
    interrupted[0] = False


def turn(msg):
    user_uuid = msg.get("uuid")
    content = msg["message"]["content"]
    text = content if isinstance(content, str) else " ".join(
        b.get("text", "") for b in content if b.get("type") == "text")
    # Read the command after any previous_conversation preamble.
    if "</previous_conversation>" in text:
        text = text.split("</previous_conversation>", 1)[1]
    # A test scripts the answer to a prompt it cannot word in `play-<first word>`.
    play = os.path.join(state_dir, "play-" + (text.split() or ["text"])[0])
    words = (open(play).read() if os.path.exists(play) else text).split()
    cmd = words[0] if words else "text"
    def lifecycle(state):
        send({"type": "command_lifecycle", "command_uuid": user_uuid, "state": state})
    limit = {"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": 4102444800, "rateLimitType": "five_hour"}}
    def read(tid, done="1\thello"):
        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id,
              "message": {"id": "msg_" + tid, "role": "assistant", "content": [
                  {"type": "tool_use", "id": tid, "name": "Read", "input": {"file_path": "/tmp/x.txt"}}]}})
        if done:
            send({"type": "user", "parent_tool_use_id": None, "session_id": session_id,
                  "message": {"role": "user", "content": [{"tool_use_id": tid, "type": "tool_result", "content": done}]}})
    global last_prompt
    last_prompt = msg["message"]["content"]
    send({"type": "system", "subtype": "init", "session_id": session_id, "model": model,
          "tools": ["Read", "Write", "Bash"] + [f"mcp__jcode__{t}" for t in mcp_tools]})

    if cmd == "late-host": return late_host(state_dir, read_line, handle_host_control, control_request, wait_response, lambda t: (assistant_text(t), result(user_uuid)))
    if cmd == "deaf":  # Stops reading inside its turn, a tool still open. `asks`: a jcode tool.
        lifecycle("started"), read("toolu_deaf", None) if "asks" not in words else control_request({"subtype": "mcp_message", "server_name": "jcode", "message": {
            "method": "tools/call", "jsonrpc": "2.0", "id": 4, "params": {"name": "echo", "arguments": {"text": "x"}}}})
        return deaf(state_dir)
    if cmd == "agent": return agent_call(words[1:], control_request, wait_response, lambda t, end=True: (assistant_text(t), end and result(user_uuid)))
    if cmd == "text":
        mid = "msg_text1"
        send({"type": "stream_event", "parent_tool_use_id": None, "session_id": session_id,
              "event": {"type": "message_start", "message": {"id": mid}}})
        send({"type": "stream_event", "parent_tool_use_id": None, "session_id": session_id,
              "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hello from "}}})
        send({"type": "stream_event", "parent_tool_use_id": None, "session_id": session_id,
              "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "fake claude"}}})
        assistant_text("Hello from fake claude", mid)
        send({"type": "stream_event", "parent_tool_use_id": None, "session_id": session_id,
              "event": {"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"input_tokens": 5, "output_tokens": 7}}})
        send({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "resetsAt": 1791576000,
              "rateLimitType": "five_hour", "utilization": 0.25,
              "unifiedWindows": {"five_hour": {"utilization": 0.25, "resetsAt": 1791576000},
                                 "seven_day": {"utilization": 0.5, "resetsAt": 1791900000}}}})
        result(user_uuid)
    elif cmd == "tool":
        read("toolu_read1")
        assistant_text("The file says hello")
        result(user_uuid)
    elif cmd == "perm":
        tool_name = words[1] if len(words) > 1 else "Write"
        rid = control_request({"subtype": "can_use_tool", "tool_name": tool_name,
                               "input": {"file_path": "/tmp/p.txt", "content": "x"}, "tool_use_id": "toolu_w"})
        resp = wait_response(rid)
        behavior = resp["response"]["behavior"]
        assistant_text(f"permission:{behavior}")
        result(user_uuid)
    elif cmd == "file-tools":
        assistant_text(json.dumps(mcp_tools))
        result(user_uuid)
    elif cmd == "host-write":
        arguments = json.loads(text.strip().split(" ", 1)[1])
        rid = control_request({"subtype": "mcp_message", "server_name": "jcode",
                               "message": {"method": "tools/call", "params": {"name": "write", "arguments": arguments},
                                           "jsonrpc": "2.0", "id": 3}})
        resp = wait_response(rid)
        out = resp["response"]["mcp_response"]["result"]
        assistant_text(json.dumps(out))
        result(user_uuid)
    elif cmd == "mcp":
        name = words[1] if len(words) > 1 else "echo"
        rid = control_request({"subtype": "can_use_tool", "tool_name": f"mcp__jcode__{name}",
                               "input": {"text": "MCPOK"}, "tool_use_id": "toolu_m"})
        perm = wait_response(rid)
        if perm["response"]["behavior"] != "allow":
            assistant_text("mcp:denied")
            result(user_uuid)
            return
        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id,
              "message": {"id": "msg_mcp1", "role": "assistant", "content": [
                  {"type": "tool_use", "id": "toolu_m", "name": f"mcp__jcode__{name}", "input": {"text": "MCPOK"}}]}})
        rid = control_request({"subtype": "mcp_message", "server_name": "jcode",
                               "message": {"method": "tools/call", "params": {"name": name, "arguments": {"text": "MCPOK"},
                                                                         "_meta": {"claudecode/toolUseId": "toolu_m"}},
                                           "jsonrpc": "2.0", "id": 2}})
        resp = wait_response(rid)
        if resp is None:
            park_until_interrupt(user_uuid)
            return
        res = resp["response"]["mcp_response"]["result"]
        out = res["content"][0]["text"]
        send({"type": "user", "parent_tool_use_id": None, "session_id": session_id,
              "message": {"role": "user", "content": [{"tool_use_id": "toolu_m", "type": "tool_result",
                                                        "content": [{"type": "text", "text": out}], "is_error": res.get("isError", False)}]}})
        assistant_text(f"mcp:{out}")
        result(user_uuid)
    elif cmd == "ratelimit":
        send({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": 4102444800, "rateLimitType": "five_hour", "utilization": 1.0}})
        park_until_interrupt(user_uuid)
    elif cmd == "limit":
        # Real CLI shapes at a usage limit (2026-12-02). `limit N` resets at N; `limit 0` sends no event.
        info = {"status": "rejected", "resetsAt": int(words[-1]) if words[-1].isdigit() else 4102444800,
                "rateLimitType": "five_hour", "overageStatus": "rejected", "isUsingOverage": False}
        if info["resetsAt"]: send({"type": "rate_limit_event", "rate_limit_info": info})
        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id,
              "error": "rate_limit", "api_error_status": 429,
              "message": {"id": "msg_limit", "role": "assistant", "model": "<synthetic>",
                          "content": [{"type": "text", "text": "You've hit your 5-hour limit"}]}})
        result(user_uuid, is_error=True, extra={"api_error_status": 429, "terminal_reason": "api_error",
                                                "result": "You've hit your 5-hour limit"})
    elif cmd == "oauthrefresh":
        state = words[1] if len(words) > 1 else "refused"
        if state != "idle":
            rid = control_request({"subtype": "mcp_message", "server_name": "jcode",
                                   "message": {"method": "tools/call", "params": {"name": "echo", "arguments": {}},
                                               "jsonrpc": "2.0", "id": 9}})
            wait_response(rid)
        else:
            assistant_text("idle")
            result(user_uuid)
        request = {"subtype": "oauth_token_refresh", "token_state": "not_refused" if state == "idle" else state}
        if state == "sessions":
            request["kind"] = "sessions"
        resp = wait_response(control_request(request))
        if resp["subtype"] == "success" and resp["response"].get("accessToken"):
            if state == "idle":
                open(os.path.join(state_dir, "idle-refreshed"), "w").close()
                return
            assistant_text("recovered")
            result(user_uuid)
        else:
            send({"type": "assistant", "error": "authentication_failed"})
            result(user_uuid, is_error=True, extra={"api_error_status": 401})
    elif cmd == "authfail":
        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id, "error": "authentication_failed",
              "message": {"id": "msg_auth", "role": "assistant", "content": [{"type": "text", "text": "Invalid API key"}]}})
        result(user_uuid, subtype="success", is_error=True, extra={"api_error_status": 401, "result": "Invalid API key"})
    elif cmd == "crash":
        crash(words, state_dir, lifecycle, control_request)
        assistant_text("recovered after crash")
        result(user_uuid)
    elif cmd == "slow":
        park_until_interrupt(user_uuid)
    elif cmd == "bgtask":
        # Like the real CLI: the task finishes after the turn's result, while
        # no host turn is listening.
        task = {"task_id": "bgfake1", "run_id": "r1", "task_type": "local_agent",
                "description": "Fake background agent"}
        send({"type": "system", "subtype": "background_tasks_changed", "tasks": [task]})
        send({"type": "system", "subtype": "task_started", "task_id": "bgfake1",
              "is_backgrounded": True, "task_type": "local_agent", "description": task["description"]})
        assistant_text("started")
        result(user_uuid)

        def finish():
            send({"type": "system", "subtype": "task_notification", "task_id": "bgfake1",
                  "status": "completed", "output_file": "/tmp/bgfake1.output",
                  "summary": "Agent \"Fake background agent\" completed"})
            send({"type": "system", "subtype": "background_tasks_changed", "tasks": []})
        threading.Timer(0.3, finish).start()
    elif cmd == "queued":
        # Like the real CLI when a background task just finished: its own
        # follow-up turn (no user_message_uuids) runs before ours starts.
        lifecycle("queued")
        assistant_text("follow-up")
        decision = wait_response(control_request({"subtype": "can_use_tool", "tool_name": "Bash",
                                                  "input": {"command": "true"}, "tool_use_id": "toolu_f1"}))
        assistant_text("follow-up tool " + decision["response"]["behavior"])
        result(None)
        lifecycle("started")
        assistant_text("answer")
        result(user_uuid)
        lifecycle("completed")
    elif cmd == "selfturn":
        # Like the real CLI when a background task finishes after the turn:
        # it runs a follow-up turn of its own while no host turn listens.
        assistant_text("started")
        result(user_uuid)
        time.sleep(0.3)
        send({"type": "command_lifecycle", "command_uuid": "notify-1", "state": "started"})
        assistant_text("continued")
        decision = wait_response(control_request({"subtype": "can_use_tool", "tool_name": "Bash",
                                                  "input": {"command": "true"}, "tool_use_id": "toolu_s1"}))
        assistant_text(" tool " + decision["response"]["behavior"])
        result("notify-1")
    elif cmd == "bgagent":
        # Line order recorded from the real CLI (2026-12-02): the subagent works
        # after our result, then the CLI runs its own turn with no
        # command_lifecycle and no user_message_uuids.
        agent = "toolu_agent1"
        def sub(content, kind="assistant"):
            send({"type": kind, "parent_tool_use_id": agent, "session_id": session_id,
                  "message": {"id": f"msg_{uuid.uuid4().hex[:12]}", "role": kind, "content": content}})
        assistant_text("launched")
        result(user_uuid)
        send({"type": "command_lifecycle", "command_uuid": user_uuid, "state": "completed"})
        time.sleep(0.3)
        send({"type": "system", "subtype": "task_progress", "task_id": "agent1", "tool_use_id": agent})
        sub([{"type": "tool_use", "id": "toolu_sub1", "name": "mcp__jcode__echo", "input": {"text": "from-subagent"}}])
        perm = wait_response(control_request({"subtype": "can_use_tool", "tool_name": "mcp__jcode__echo",
                                              "input": {"text": "from-subagent"}, "tool_use_id": "toolu_sub1"}))
        out = "denied"
        if perm["response"]["behavior"] == "allow":
            resp = wait_response(control_request({"subtype": "mcp_message", "server_name": "jcode",
                "message": {"method": "tools/call", "jsonrpc": "2.0", "id": 2,
                            "params": {"name": "echo", "arguments": {"text": "from-subagent"},
                                       "_meta": {"claudecode/toolUseId": "toolu_sub1"}}}}))
            out = resp["response"]["mcp_response"]["result"]["content"][0]["text"]
        sub([{"tool_use_id": "toolu_sub1", "type": "tool_result", "content": [{"type": "text", "text": out}]}], "user")
        sub([{"type": "text", "text": "finished"}])
        send({"type": "system", "subtype": "task_notification", "task_id": "agent1", "tool_use_id": agent,
              "status": "completed", "summary": "Agent completed"})
        send({"type": "system", "subtype": "init", "session_id": session_id, "tools": []})
        send({"type": "system", "subtype": "status", "status": "requesting", "session_id": session_id})
        assistant_text(" subagent said " + out)
        result(None)
    elif cmd == "queuedlimit":
        lifecycle("queued")
        send(limit)
        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id, "error": "authentication_failed",
              "message": {"id": "msg_fauth", "role": "assistant", "content": [{"type": "text", "text": "Invalid API key"}]}})
        result(None, is_error=True, extra={"api_error_status": 429, "result": "You've hit your 5-hour limit"})
        lifecycle("started")
        assistant_text("answer")
        result(user_uuid)
        lifecycle("completed")
    elif cmd == "lateresult":
        for rpc_id in (7, 8):
            control_request({"subtype": "mcp_message", "server_name": "jcode",
                             "message": {"method": "tools/call", "jsonrpc": "2.0", "id": rpc_id,
                                         "params": {"name": "echo", "arguments": {"text": "late"},
                                                    "_meta": {"claudecode/toolUseId": "toolu_late"}}}})
        assistant_text("ended")
        result(user_uuid)
    elif cmd == "steps":
        steps.run(user_uuid, words[1:])
    elif cmd in ("acked", "preack"):
        if cmd == "preack":
            send({"type": "system", "subtype": "init", "session_id": session_id, "tools": []})
            send(limit)
            result(None, is_error=True, extra={"api_error_status": 429, "result": "You've hit your 5-hour limit"})
        lifecycle("started")
        assistant_text("answer")
        result(user_uuid)
        lifecycle("completed")
    elif cmd == "queuedcancel":
        # Our prompt is cancelled while queued behind the CLI's own turn: that
        # turn's unnamed result comes first, our cancellation after it.
        lifecycle("queued")
        assistant_text("follow-up")
        while not interrupted[0]:
            msg = read_line()
            if msg.get("type") == "control_request":
                handle_host_control(msg)
        interrupted[0] = False
        result(None, subtype="error_during_execution", is_error=True)
        time.sleep(0.3)
        assistant_text("stale")
        lifecycle("cancelled")
    elif cmd == "blind":
        lifecycle("queued")
        lifecycle("started")
        with open(os.path.join(state_dir, "effects"), "a") as f:
            print(os.getpid(), file=f)
        os._exit(3)
    elif cmd == "queuedonce": queued_once(state_dir, lifecycle, read, assistant_text)
    elif cmd == "queuedexit":
        lifecycle("queued")
        assistant_text("follow-up")
        time.sleep(0.2)
        os._exit(3)
    elif cmd in ("selflimit", "limitmid"):
        # The CLI's own follow-up hits the usage limit, in the real CLI's order.
        assistant_text("started" if cmd == "selflimit" else "Order check")
        if cmd == "selflimit": result(user_uuid)
        else:
            # 2026-12-23: our own turn is rejected first, a tool call of its round still open.
            if words[1:]:  # after a round that finished
                read("toolu_done")
                assistant_text("Second look")
            read("toolu_open", None)
            send(limit)
            park_until_interrupt(user_uuid)
        time.sleep(0.3)
        if words[1:] != ["0"]: send(limit)  # `selflimit 0`: the rejection repeats with no new event.
        send({"type": "assistant", "parent_tool_use_id": None, "session_id": session_id,
              "error": "rate_limit", "api_error_status": 429,
              "message": {"id": "msg_slimit", "role": "assistant", "model": "<synthetic>",
                          "content": [{"type": "text", "text": "You've hit your 5-hour limit"}]}})
        result(None, is_error=True, extra={"api_error_status": 429, "result": "You've hit your 5-hour limit"})
    elif cmd in ("selfexit", "selfdone", "selfstop", "selfwork", "selfopen"):
        # The CLI starts its own turn, which wakes the session, then ends it or dies.
        for i in range(sum(int(word) for word in words[1:2] if word.isdigit())):
            read("toolu_many%d" % i)
        if "twice" in words or "acks" in words: lifecycle("started")
        send(limit) if cmd == "selfwork" else read("toolu_open", None) if cmd == "selfopen" else assistant_text("started")
        park_until_interrupt(user_uuid) if cmd in ("selfstop", "selfopen") else result(user_uuid)
        time.sleep(0.3)
        if "receipt" in words: exit_with_receipt(lifecycle, control_request, read, assistant_text, result)
        lifecycle("started") if "quiet" in words else assistant_text("continued")
        if cmd != "selfexit" and "dies" not in words: return result(None)
        # `twice`: dies when the next prompt is in. `late`: the second follow-up starts only then, too.
        if "late" in words: next_prompt()
        if "twice" in words: result(None), lifecycle("started") if "quiet" in words else assistant_text("second")
        before_exit(words, state_dir, next_prompt, read, control_request)
        os._exit(0)
    elif cmd == "racefollow":
        assistant_text("follow")
        result(None)
        assistant_text("answer")
        result(user_uuid)
    elif cmd == "idlemcp":
        # A jcode tool call arrives after the turn ended (e.g. a background subagent).
        assistant_text("ended")
        result(user_uuid)
        time.sleep(0.2)
        wait_response(control_request({"subtype": "mcp_message", "server_name": "jcode",
                                       "message": {"method": "tools/call", "jsonrpc": "2.0", "id": 9,
                                                   "params": {"name": "echo", "arguments": {"text": "x"}}}}))
    elif cmd == "session":
        assistant_text("session:" + ("resume" if resume else "new") + ":" + session_id)
        result(user_uuid)
    elif cmd == "echo-prompt":
        # Reply with the full text the host sent (checks transcript seeding).
        assistant_text(json.dumps(last_prompt))
        result(user_uuid)
    elif cmd == "system":
        assistant_text("system:" + append_system_prompt)
        result(user_uuid)
    elif cmd == "model":
        assistant_text("model:" + model)
        result(user_uuid)
    else:
        assistant_text("unknown command " + cmd)
        result(user_uuid)


steps = Steps(send, read_line, assistant_text, result, session_id)

while True:
    msg = read_line()
    kind = msg.get("type")
    if kind == "control_request":
        handle_host_control(msg)
    elif kind == "user":
        turn(msg)
        stall(state_dir)
