# Purpose: Hold the safety wrapper and the control program that run on the remote host.
# Invariants: The wrapper refuses every completion except a synthetic callback with a wrong state.
# Outbound module/file tree:
# tests/native_ssh_login/remote_scripts.py
# └── external: python3 [test]
"""Programs the login acceptance harness ships to the remote host over SSH."""

# This is a safety fixture, not a fake auth service. Every accepted invocation
# runs the actual deployed CLI. Login stderr is inspected only for a fixed state
# mismatch marker, never persisted or returned in an assertion diagnostic.
REMOTE_WRAPPER = r'''
import base64, hashlib, json, os, pathlib, subprocess, sys
from urllib.parse import parse_qs, urlsplit
root = pathlib.Path(ROOT)
env = {
    "PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": str(root / "home"),
    "USER": "jcode-login-acceptance", "LANG": "C.UTF-8", "TERM": "xterm-256color",
    "JCODE_HOME": str(root / "jcode"), "JCODE_RUNTIME_DIR": str(root / "runtime"),
    "XDG_RUNTIME_DIR": str(root / "runtime"),
    "XDG_CONFIG_HOME": str(root / "home" / ".config"),
    "XDG_CACHE_HOME": str(root / "home" / ".cache"),
    "JCODE_NO_BROWSER": "1", "NO_BROWSER": "1", "BROWSER": "/bin/false",
    "JCODE_NO_TELEMETRY": "1", "DO_NOT_TRACK": "1", "JCODE_WAKE_MODE": "external",
    "HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9",
    "ALL_PROXY": "http://127.0.0.1:9", "NO_PROXY": "",
}
os.umask(0o077)
args = sys.argv[1:]
if "login" not in args:
    os.execve(EXECUTABLE, [EXECUTABLE, *args], env)

def option(name):
    return args[args.index(name) + 1] if name in args and args.index(name) + 1 < len(args) else None

def refuse():
    print("Acceptance safety guard refused login invocation", file=sys.stderr)
    sys.exit(93)

provider = option("--provider")
if provider not in ("openai", "claude") or not option("--flow-id"):
    refuse()
flow = option("--flow-id")
import re
if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", flow):
    refuse()
if "--complete" in args or any(arg.startswith("--auth-code") for arg in args):
    refuse()
if provider == "claude" and any(arg.startswith("--callback-url") for arg in args):
    refuse()
record = {"flow_id": flow, "provider": provider}
payload = None
if "--callback-url" in args:
    if option("--callback-url") != "-":
        refuse()
    record["operation"] = "callback_stdin"
    payload = sys.stdin.buffer.readline(16385)
    try:
        parsed = urlsplit(payload.decode().strip())
        query = parse_qs(parsed.query, strict_parsing=True)
        states = [json.loads(p.read_text())["login"]["state"]
                  for p in (root / "jcode" / "pending-login").rglob("openai.json")]
        if (len(payload) > 16384 or parsed.scheme != "http" or
            parsed.hostname not in ("localhost", "127.0.0.1") or parsed.path != "/auth/callback" or
            len(query.get("state", [])) != 1 or len(query.get("code", [])) != 1 or
            not query["code"][0].startswith("JCODE_SSH_LOGIN_INVALID_") or not states or
            query["state"][0] in states):
            refuse()
    except (ValueError, KeyError, UnicodeError):
        refuse()
    record["mismatch_verified"] = True
elif "--print-auth-url" in args:
    record["operation"] = "start"
elif "--cancel" in args:
    record["operation"] = "cancel"
else:
    refuse()
flag = root / "fail-next-login"
if record["operation"] == "start" and flag.exists():
    # Deliberately sensitive stderr proves the TUI does not echo raw subprocess
    # errors. This is not an OAuth exchange or an application event mock.
    message = flag.read_bytes()
    flag.unlink()
    with (root / "login-audit.jsonl").open("a") as out:
        out.write(json.dumps({"operation": "injected_start_failure", "flow_id": flow,
                              "provider": provider, "exit_code": 72}) + "\n")
    sys.stderr.buffer.write(message)
    sys.exit(72)
result = subprocess.run([EXECUTABLE, *args], input=payload if payload is not None else b"",
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
record["exit_code"] = result.returncode
record["state_mismatch"] = b"OAuth state mismatch" in result.stderr
if record["operation"] == "start" and result.returncode == 0:
    try:
        prompt = json.loads(result.stdout)
        url = prompt["auth_url"]
        if provider == "openai":
            record["auth_url"] = url
        else:
            # Claude's legacy URL state equals its verifier. Never persist the
            # URL or return the verifier separately as observation metadata.
            login = json.loads((root / "jcode" / "pending-login" / "flows" /
                                flow / "claude.json").read_text())["login"]
            query = parse_qs(urlsplit(url).query)
            challenge = base64.urlsafe_b64encode(hashlib.sha256(
                login["verifier"].encode()).digest()).decode().rstrip("=")
            record["auth_url_sha256"] = hashlib.sha256(url.encode()).hexdigest()
            record["auth_url_length"] = len(url)
            record["pkce_matches"] = query.get("code_challenge") == [challenge]
            record["legacy_state_is_verifier"] = query.get("state") == [login["verifier"]]
    except (ValueError, KeyError):
        pass
with (root / "login-audit.jsonl").open("a") as out:
    out.write(json.dumps(record) + "\n")
sys.stdout.buffer.write(result.stdout)
sys.stderr.buffer.write(result.stderr)
sys.exit(result.returncode)
'''

# Executed by the remote system Python, not by jcode. It observes only the fresh
# acceptance root. No pending verifier or file content is sent back over SSH.
REMOTE_CONTROL = r'''
import base64, hashlib, json, os, pathlib, pwd, socket, stat, struct, tempfile, time
request = REQUEST
operation = request["operation"]
if operation == "create":
    executable = pathlib.Path(request["executable"])
    assert executable.is_absolute() and executable.is_file() and os.access(executable, os.X_OK)
    with executable.open("rb") as source:
        assert source.read(4) == b"\x7fELF", "Expected actual ELF, not a remote HOME-overriding wrapper"
    parent = pathlib.Path(pwd.getpwuid(os.getuid()).pw_dir) / ".cache" / "jcode-login-acceptance"
    parent.mkdir(parents=True, mode=0o700, exist_ok=True)
    root = pathlib.Path(tempfile.mkdtemp(prefix="run-", dir=parent))
    for name in ("home", "jcode", "runtime"):
        (root / name).mkdir(mode=0o700)
    (root / ".acceptance-owned").write_text(request["owner"])
    wrapper = root / "remote-jcode"
    wrapper.write_text("#!/usr/bin/python3\nROOT = " + repr(str(root)) +
                       "\nEXECUTABLE = " + repr(str(executable)) + "\n" + request["wrapper"])
    wrapper.chmod(0o700)
    pending = root / "jcode" / "pending-login"
    pending.mkdir(mode=0o700)
    # A disposable stand-in for another invocation's pending state.
    legacy = {"expires_at_ms": int(time.time() * 1000) + 3600000,
              "login": {"provider": "openai", "account_label": "acceptance-legacy",
                        "verifier": "legacy-never-use-verifier", "state": "legacy-never-use-state",
                        "redirect_uri": "http://localhost:1455/auth/callback"}}
    old = pending / "openai.json"
    old.write_text(json.dumps(legacy))
    old.chmod(0o600)
    print(json.dumps({"root": str(root), "wrapper": str(wrapper),
                      "socket": str(root / "runtime" / "server.sock"),
                      "legacy_sha256": hashlib.sha256(old.read_bytes()).hexdigest()}))
else:
    root = pathlib.Path(request["root"])
    assert root.is_absolute() and root.name.startswith("run-")
    assert root.parent.name == "jcode-login-acceptance"
    assert (root / ".acceptance-owned").read_text() == request["owner"]
    pending = root / "jcode" / "pending-login"
    if operation == "cleanup_pending":
        for path in pending.rglob("*.json"):
            assert path.resolve().is_relative_to(root.resolve())
            path.unlink()
        print(json.dumps({"cleaned": True}))
    elif operation == "inject_failure":
        (root / "fail-next-login").write_text(request["error_marker"])
        print(json.dumps({"armed": True}))
    elif operation == "inspect":
        records = []
        for path in (pending / "flows").rglob("*.json"):
            if path.name not in ("openai.json", "claude.json"):
                continue
            item = json.loads(path.read_text())
            login = item["login"]
            record = {"relative_path": str(path.relative_to(root / "jcode")),
                      "mode": stat.S_IMODE(path.stat().st_mode), "provider": path.stem}
            if path.stem == "openai":
                record.update(state=login["state"], redirect_uri=login["redirect_uri"],
                              challenge=base64.urlsafe_b64encode(hashlib.sha256(
                                  login["verifier"].encode()).digest()).decode().rstrip("="))
            records.append(record)
        leaks, credentials = [], []
        needles = [value.encode() for value in request.get("needles", [])]
        for path in root.rglob("*"):
            if path.is_symlink() or not path.is_file():
                continue
            assert path.stat().st_size <= 64 * 1024 * 1024, "Oversized acceptance artifact"
            relative = str(path.relative_to(root))
            if path.name in request["credential_names"]:
                credentials.append(relative)
            if needles and any(value in path.read_bytes() for value in needles):
                leaks.append(relative)
        old = pending / "openai.json"
        legacy = hashlib.sha256(old.read_bytes()).hexdigest() if old.exists() else None
        audit = root / "login-audit.jsonl"
        calls = [json.loads(line) for line in audit.read_text().splitlines()] if audit.exists() else []
        processes = []
        server_socket = root / "runtime" / "server.sock"
        if server_socket.is_socket():
            # Spawned daemons inherit the socket through their environment, not
            # necessarily argv. Kernel peer credentials identify the listener
            # without /proc environ access or broad process-name matching.
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
                connection.settimeout(5)
                connection.connect(str(server_socket))
                pid, uid, gid = struct.unpack("3i", connection.getsockopt(
                    socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i")))
            path = pathlib.Path("/proc") / str(pid)
            args = (path / "cmdline").read_bytes().split(b"\0")
            fields = (path / "stat").read_text().rsplit(")", 1)[1].split()
            processes.append({"pid": pid, "start_time": fields[19], "uid": uid,
                              "executable": os.fsdecode(args[0]), "server": True,
                              "identity_source": "isolated Unix socket SO_PEERCRED"})
        print(json.dumps({"pending": records, "legacy_sha256": legacy, "calls": calls,
                          "leaks": leaks, "credentials": credentials, "processes": processes}))
    else:
        raise AssertionError("Unknown acceptance control operation")
'''
