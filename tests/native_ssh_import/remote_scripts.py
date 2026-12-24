# Purpose: Hold the safety wrapper and the control program that run on the remote host.
# Invariants: Each program runs after the remote_common text and uses the names it defines.
# Outbound module/file tree:
# tests/native_ssh_import/remote_scripts.py
# └── external: python3 [test]
"""Programs the import acceptance harness ships to the remote host over SSH."""

REMOTE_WRAPPER = r'''
root = Path(ROOT)
os.umask(0o077)
args = sys.argv[1:]
env = isolated_env(root)
def audit(record, name="import-audit.jsonl"):
    with (root / name).open("a") as out:
        out.write(json.dumps(record) + "\n")
def refuse():
    audit({"operation": "guard_refusal"})
    print("Acceptance safety guard refused invocation", file=sys.stderr)
    sys.exit(93)
if any(TOKEN_RE.search(arg.encode()) for arg in args):
    refuse()
# Only native transport and the exact import/status forms are allowed.
index = 0
while index < len(args) and args[index].startswith("--"):
    if args[index] in ("--no-update", "--no-selfdev"):
        index += 1
    elif args[index] in ("--cwd", "--socket") and index + 1 < len(args):
        index += 2
    else:
        refuse()
tail = args[index:]
if tail == ["server", "stdio"]:
    os.execve(EXECUTABLE, [EXECUTABLE, *args], env)
if tail == ["auth", "status", "--json"]:
    os.execve(EXECUTABLE, [EXECUTABLE, *args], env)
if (len(tail) != 6 or tail[:3] != ["auth", "import", "--provider"]
        or tail[3] not in FILES or tail[4:] != ["--stdin", "--json"]):
    refuse()
provider = tail[3]
# Record BEFORE reading stdin. A canceled/blocked child cannot hide an early
# transfer merely by dying before the real CLI returns.
audit({"provider": provider}, "import-starts.jsonl")
payload = sys.stdin.buffer.read(MAX_PAYLOAD + 1)
try:
    expected = json.loads((root / "expected.json").read_text())
    check_payload(payload, provider, expected[provider])
except Exception:
    refuse()
result = subprocess.run([EXECUTABLE, *args], input=payload, env=env,
                        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
leak = bool(TOKEN_RE.search(result.stdout + result.stderr))
try:
    reply = json.loads(result.stdout)
    reply_status = reply.get("status")
    reply_provider = reply.get("provider")
except (ValueError, AttributeError):
    reply_status = reply_provider = None
audit({"operation": "import", "provider": provider, "stdin_bytes": len(payload),
       "selected_tokens_only": True, "exit_code": result.returncode, "output_leak": leak,
       "reply_status": reply_status if reply_status in ("imported", "error") else None,
       "reply_provider": reply_provider if reply_provider in FILES else None})
if leak:
    print("Acceptance detected secret output; contents withheld", file=sys.stderr)
    sys.exit(94)
sys.stdout.buffer.write(result.stdout)
sys.stderr.buffer.write(result.stderr)
sys.exit(result.returncode)
'''

REMOTE_CONTROL = r'''
import pwd, socket, struct, tempfile
request = REQUEST
os.umask(0o077)
if request["operation"] == "create":
    executable = Path(request["executable"])
    assert executable.is_absolute() and executable.is_file() and os.access(executable, os.X_OK)
    with executable.open("rb") as source:
        assert source.read(4) == b"\x7fELF", "Remote executable must be actual ELF"
    parent = Path(pwd.getpwuid(os.getuid()).pw_dir) / ".cache" / "jcode-import-acceptance"
    parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="run-", dir=parent))
    for name in ("home", "jcode", "runtime"):
        (root / name).mkdir(mode=0o700)
    (root / ".acceptance-owned").write_text(request["owner"])
    (root / "expected.json").write_text(json.dumps(request["expected"]))
    other = "claude" if request["provider"] == "openai" else "openai"
    store, _ = fixture(other)  # Independent VM fixture, NOT a copy from local HOME.
    seeded = root / "jcode" / FILES[other]
    seeded.write_text(json.dumps(store))
    seeded.chmod(0o600)
    wrapper = root / "remote-jcode"
    wrapper.write_text("#!/usr/bin/python3\nROOT=" + repr(str(root)) +
                      "\nEXECUTABLE=" + repr(str(executable)) + "\n" + request["wrapper"])
    wrapper.chmod(0o700)
    print(json.dumps({"root": str(root), "wrapper": str(wrapper),
                      "socket": str(root / "runtime" / "server.sock")}))
else:
    root = Path(request["root"])
    assert root.is_absolute() and root.name.startswith("run-")
    assert root.parent.name == "jcode-import-acceptance"
    assert (root / ".acceptance-owned").read_text() == request["owner"]
    assert request["operation"] == "inspect"
    stores = scan_files(root, {"jcode/" + name for name in FILES.values()})
    audit = root / "import-audit.jsonl"
    calls = [json.loads(line) for line in audit.read_text().splitlines()] if audit.exists() else []
    starts_path = root / "import-starts.jsonl"
    starts = [json.loads(line) for line in starts_path.read_text().splitlines()] if starts_path.exists() else []
    result = subprocess.run([str(root / "remote-jcode"), "--no-update", "--no-selfdev",
                             "auth", "status", "--json"], stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
    assert result.returncode == 0, "Real remote auth status failed"
    assert not TOKEN_RE.search(result.stdout + result.stderr), "Secret in auth status output"
    status = json.loads(result.stdout)
    states = {item["id"]: item["status"] for item in status["providers"] if item["id"] in FILES}
    assert all(value in ("available", "expired", "not_configured") for value in states.values())
    processes = []
    server_socket = root / "runtime" / "server.sock"
    if server_socket.is_socket():
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            connection.settimeout(5)
            connection.connect(str(server_socket))
            pid, uid, gid = struct.unpack("3i", connection.getsockopt(
                socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i")))
        process = Path("/proc") / str(pid)
        args = (process / "cmdline").read_bytes()
        assert not TOKEN_RE.search(args), "Secret in remote daemon argv"
        fields = (process / "stat").read_text().rsplit(")", 1)[1].split()
        processes.append({"pid": pid, "start_time": fields[19], "uid": uid,
                          "identity_source": "isolated Unix socket SO_PEERCRED"})
    # Scan again after status, which could otherwise conceal a status log leak.
    assert scan_files(root, {"jcode/" + name for name in FILES.values()}) == stores
    print(json.dumps({"stores": stores, "calls": calls, "starts": starts, "states": states, "processes": processes}))
'''
