# Purpose: Simulate one-shot completion, initialization, usage queries and SDK MCP handshake.
# Invariants: Keep launch recording and response ids consistent across fresh and resumed sessions.
# Outbound module/file tree:
# crates/jcode-provider-claude-code-runtime/tests/fake_claude_startup.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: select [test]
# ├── external: subprocess [test]
# ├── external: sys [test]
# ├── external: threading [test]
# ├── external: time [test]
# └── external: uuid [test]
# Inbound consuming file tree:
# crates/jcode-provider-claude-code-runtime/tests/fake_claude_startup.py
# ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
# └── crates/jcode-provider-claude-code-runtime/tests/fake_claude.py
import json
import os
import select
import subprocess
import sys
import threading
import time
import uuid

send_lock = threading.Lock()


def send(obj):
    with send_lock:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()


def start(argv, log_path, state_dir):
    if log_path:
        with open(log_path, "a") as f:
            f.write(json.dumps({"argv": argv, "config_dir": os.environ.get("CLAUDE_CONFIG_DIR"), "cwd": os.getcwd(),
                                "lane": {k: os.environ.get(k) for k in ("AM_ME", "YARAN_HOME")},
                                "oauth_refresh": os.environ.get("CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH"),
                                "entrypoint": os.environ.get("CLAUDE_CODE_ENTRYPOINT"),
                                "fork_subagent": os.environ.get("CLAUDE_CODE_FORK_SUBAGENT")}) + "\n")

    if "deaf" in hanging(state_dir): hang(state_dir)
    if os.path.exists(os.path.join(state_dir, "cannot-start")):
        sys.stderr.write("fake claude cannot start\n")
        sys.exit(1)

    if "-p" in argv:
        # One-shot mode (`complete_simple`): prompt on stdin, JSON result on stdout.
        prompt = sys.stdin.read().strip()
        response = {"type": "result", "subtype": "success", "is_error": False,
                    "result": "oneshot:" + prompt,
                    "usage": {"input_tokens": 11, "output_tokens": 7,
                              "cache_read_input_tokens": 23, "cache_creation_input_tokens": 13},
                    "modelUsage": {"claude-haiku-4-5-20251001": {"inputTokens": 11}}}
        if prompt == "authfail":
            response.update(is_error=True, api_error_status=401, result="Invalid API key")
        print(json.dumps(response))
        sys.exit(3 if prompt == "exitfail" else 0)

    session_id = None
    resume = None
    model = "claude-opus-5-5"
    for i, arg in enumerate(argv):
        if arg.startswith("--session-id="):
            session_id = arg.split("=", 1)[1]
        elif arg.startswith("--resume="):
            resume = arg.split("=", 1)[1]
        elif arg == "--model" and i + 1 < len(argv):
            model = argv[i + 1]

    known_path = os.path.join(state_dir, "sessions.json")

    def load_known():
        try:
            with open(known_path) as f:
                return set(json.load(f))
        except Exception:
            return set()

    def save_known(ids):
        with open(known_path, "w") as f:
            json.dump(sorted(ids), f)

    known = load_known()
    if resume is not None:
        if resume not in known:
            print(json.dumps({"type": "result", "subtype": "error_during_execution", "is_error": True,
                              "num_turns": 0, "session_id": str(uuid.uuid4())}), flush=True)
            sys.stderr.write(f"No conversation found with session ID: {resume}\n")
            sys.exit(1)
        session_id = resume
    if session_id is None:
        session_id = str(uuid.uuid4())
    known.add(session_id)
    # Like the real CLI. A model probe beside a launch must not undo its entry.
    if "--no-session-persistence" not in argv: save_known(known)
    return session_id, resume, model, "--mcp-config" in argv


def before_exit(words, state_dir, next_prompt, read, control_request):
    # What it did besides talking: a finished tool, an open one, one whose
    # input it was still writing, a permission it asked for or a jcode tool.
    if "tool" in words: read("toolu_last")
    if "open" in words: read("toolu_last", None)
    if "writing" in words:
        send({"type": "stream_event", "parent_tool_use_id": None, "event": {
            "type": "content_block_start", "index": 1,
            "content_block": {"type": "tool_use", "id": "toolu_last", "name": "Bash", "input": {}}}})
    if "asks" in words:
        control_request({"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "true"},
                         "tool_use_id": "toolu_last"})
    if "calls" in words:
        control_request({"subtype": "mcp_message", "server_name": "jcode", "message": {
            "method": "tools/call", "jsonrpc": "2.0", "id": 9, "params": {"name": "echo", "arguments": {"text": "x"}}}})
    # `gated`: dies once `<state>/exit` exists.
    if "gated" in words:
        while not os.path.exists(os.path.join(state_dir, "exit")):
            time.sleep(0.02)
    elif "twice" in words and "late" not in words:
        next_prompt()
    else:
        time.sleep(0.3)


def crash(words, state_dir, lifecycle, control_request):
    # Dies before it answers, once. `queued`, `started`: what it reported of the
    # prompt. `asks`: it had asked to run a tool. `forget`: it had not stored its
    # session, so nothing resumes it.
    marker = os.path.join(state_dir, "crashed")
    if os.path.exists(marker):
        return
    open(marker, "w").close()
    for state in ("queued", "started"):
        if state in words: lifecycle(state)
    if "asks" in words:
        control_request({"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "true"},
                         "tool_use_id": "toolu_crash"})
    if "forget" in words: os.remove(os.path.join(state_dir, "sessions.json"))
    sys.stderr.write("fake claude crashed\n")
    sys.stderr.flush()
    os._exit(3)


def hanging(state_dir):
    path = os.path.join(state_dir, "hang-initialize")
    return open(path).read().split() if os.path.exists(path) else ["0"]


def hang(state_dir):
    # `hang-initialize` holds how many of the next launches never answer
    # `initialize`, `deaf` when they do not even read it, and `helper` to leave
    # a process of theirs behind. Probes do.
    path, words = os.path.join(state_dir, "hang-initialize"), hanging(state_dir)
    if words[0] == "0" or "--no-session-persistence" in sys.argv:
        return
    with open(path, "w") as f:
        f.write(" ".join([str(int(words[0]) - 1)] + words[1:]))
    if "helper" in words:
        quiet = subprocess.DEVNULL
        helper = subprocess.Popen(["sleep", "300"], stdin=quiet, stdout=quiet, stderr=quiet)
        with open(os.path.join(state_dir, "helpers"), "a") as f:
            f.write(f"{helper.pid}\n")
    with open(os.path.join(state_dir, "hung"), "a") as f:
        f.write(f"{os.getpid()}\n")
    time.sleep(300)


def stall(state_dir):
    # `stall`: reads nothing more once it answered a prompt, one launch only.
    path = os.path.join(state_dir, "stall")
    if os.path.exists(path):
        os.remove(path)
        deaf(state_dir)


def deaf(state_dir):
    # Alive, and reads nothing more.
    with open(os.path.join(state_dir, "hung"), "a") as f:
        f.write(f"{os.getpid()}\n")
    time.sleep(300)


def initialize(rid, state_dir):
    hang(state_dir)
    response = {"subtype": "success", "response": {
        "account": {"email": "fake@example.com", "subscriptionType": "Claude Max", "organization": "Fake Org"},
        "models": [{"value": "default", "resolvedModel": "claude-opus-5-5"},
                   {"value": "sonnet", "resolvedModel": "claude-sonnet-5"}],
        "commands": [], "current_permission_mode": "default"}}
    catalog_file = os.environ.get("FAKE_CLAUDE_CATALOG_FILE", os.path.join(state_dir, "initialize.json"))
    if os.path.exists(catalog_file):
        with open(catalog_file) as f:
            response = json.load(f)
    response["request_id"] = rid
    return response


def usage(rid):
    return {"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": {
        "subscription_type": "max", "rate_limits_available": True,
        "rate_limits": {"limits": [
            {"kind": "session", "percent": 42, "resets_at": "2026-10-05T02:00:00+00:00", "scope": None},
            {"kind": "weekly_all", "percent": 17, "resets_at": "2026-10-10T05:00:00+00:00", "scope": None},
            {"kind": "weekly_scoped", "percent": 3, "resets_at": "2026-10-10T05:00:00+00:00",
             "scope": {"model": {"display_name": "Fable"}}}]}}}}


def mcp_handshake(control_request, wait_response):
    # The real CLI handshakes with the SDK server before answering.
    r = control_request({"subtype": "mcp_message", "server_name": "jcode",
                         "message": {"method": "initialize", "params": {"protocolVersion": "2025-11-25", "capabilities": {}},
                                     "jsonrpc": "2.0", "id": 0}})
    wait_response(r)
    control_request({"subtype": "mcp_message", "server_name": "jcode",
                     "message": {"jsonrpc": "2.0", "method": "notifications/initialized"}})
    r = control_request({"subtype": "mcp_message", "server_name": "jcode",
                         "message": {"method": "tools/list", "jsonrpc": "2.0", "id": 1}})
    resp = wait_response(r)
    tools = resp["response"]["mcp_response"]["result"]["tools"]
    return [t["name"] for t in tools]


def agent_call(words, control_request, wait_response, finish):
    # The real CLI's PreToolUse callback for an Agent call (2.1.357):
    # `<callback id> <run_in_background as JSON | absent | no-input> [idle | own-turn]`,
    # or `<callback id> send <to>` for a SendMessage call.
    callback, flag, when = words[0], words[1], words[2:]
    request = {"subtype": "hook_callback", "callback_id": callback, "tool_use_id": "toolu_agent"}
    if flag != "no-input":
        tool_input = {"description": "d", "prompt": "p"}
        if flag not in ("absent", "send"):
            tool_input["run_in_background"] = json.loads(flag)
        request["input"] = {"hook_event_name": "PreToolUse", "tool_name": "Agent", "tool_input": tool_input}
    if flag == "send":
        request["input"] = {"hook_event_name": "PreToolUse", "tool_name": "SendMessage",
                            "tool_input": {"to": when.pop(), "message": "more"}}
    if when:
        finish("ended")
        time.sleep(0.3)
    if when == ["own-turn"]:
        finish("continued", end=False)
    reply = wait_response(control_request(request))
    if not when:
        finish(json.dumps(reply["response"]))


mode = [next((after for arg, after in zip(sys.argv, sys.argv[1:]) if arg == "--permission-mode"), "default")]


def flag_settings(request, state_dir):
    # Like the real CLI (probe with 2.1.337 to 2.1.358, 2026-12-27): only the
    # last `--settings` counts. `refuse-settings`: a CLI without these requests.
    if os.path.exists(os.path.join(state_dir, "refuse-settings")):
        return None
    given = [after for arg, after in zip(sys.argv, sys.argv[1:]) if arg == "--settings"]
    given += [arg.split("=", 1)[1] for arg in sys.argv if arg.startswith("--settings=")]
    given = given[-1] if given else "{}"
    settings = json.loads(given if given.startswith("{") else open(given).read())
    return {"sources": [{"source": "flagSettings", "settings": settings}]}


def set_mode(request, rid, state_dir):
    if request["subtype"] in ("get_settings", "apply_flag_settings") and (held := flag_settings(request, state_dir)):
        return {"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": held}}
    response = {"subtype": "error", "request_id": rid, "error": "unsupported"}
    if request["subtype"] == "set_permission_mode" and not os.path.exists(os.path.join(state_dir, "refuse-mode")):
        mode[0] = request["mode"]
        response = {"subtype": "success", "request_id": rid, "response": {"mode": mode[0]}}
    return {"type": "control_response", "response": response}


def late_host(state_dir, read_line, handle_host_control, control_request, wait_response, finish):
    # Like the real CLI (probe with 2.1.358, 2026-12-25): it runs each command
    # by the mode it has then, and a switch inside a turn counts from the next one.
    said = []
    for command in ("first", "second"):
        if command == "second" and select.select([sys.stdin], [], [], 5)[0]:
            handle_host_control(read_line())
            if mode[0] == "bypassPermissions":
                read_line()  # Refused: the host closes stdin, which ends us.
        behavior = "unasked"
        if mode[0] != "bypassPermissions":
            behavior = wait_response(control_request(
                {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": command},
                 "tool_use_id": "toolu_" + command}))["response"]["behavior"]
        if behavior != "deny":
            with open(os.path.join(state_dir, "ran"), "a") as f:
                f.write(command + "\n")
        said.append(command + " " + behavior)
    finish(", ".join(said))


def exit_with_receipt(lifecycle, control_request, read, assistant_text, result):
    lifecycle("started")
    control_request({"subtype": "mcp_message", "server_name": "jcode", "message": {
        "method": "tools/call", "jsonrpc": "2.0", "id": 9, "params": {"name": "echo", "arguments": {"text": "x"}}}})
    read("toolu_receipt")
    assistant_text("RECEIPT-ONE")
    result(None)
    lifecycle("completed")
    lifecycle("started")
    assistant_text("interrupted")
    os._exit(3)


def queued_once(state_dir, lifecycle, read, assistant_text):
    lifecycle("queued")
    path = os.path.join(state_dir, "once")
    if not os.path.exists(path):
        open(path, "w").close()
        read("toolu_other")
    assistant_text("other")
    time.sleep(0.2)
    os._exit(3)
