# Purpose: Create synthetic credentials and check payloads and files for leaks, locally and on the remote host.
# Invariants: remote_common ships the source of these functions, so they may use only the names it also defines.
# Outbound module/file tree:
# tests/native_ssh_import/fixtures.py
# ├── external: hashlib [test]
# ├── external: inspect [test]
# ├── external: json [test]
# ├── external: pathlib [test]
# ├── external: re [test]
# ├── external: stat [test]
# ├── external: uuid [test]
# └── tests/test_native_ssh_cli.py
"""Synthetic credentials and leak checks, used locally and shipped to the remote host."""

import hashlib
import inspect
import json
from pathlib import Path
import re
import stat
import uuid

import test_native_ssh_cli as native

PREFIX = native.PREFIX
require = native.require
MAX_PAYLOAD = 65536
TOKEN_PREFIX = "JCODE_SYNTHETIC_IMPORT_"
TOKEN_RE = re.compile(rb"JCODE_SYNTHETIC_IMPORT_[a-z]+_[0-9a-f]{32}")
FILES = {"openai": "openai-auth.json", "claude": "auth.json"}
EXPIRES = 4102444800000


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fixture(provider):
    """Only generated, deliberately invalid credentials. Never load user files."""
    access = TOKEN_PREFIX + "access_" + uuid.uuid4().hex
    refresh = TOKEN_PREFIX + "refresh_" + uuid.uuid4().hex
    if provider == "openai":
        credential = {"access_token": access, "refresh_token": refresh,
                      "id_token": None, "account_id": None, "expires_at": EXPIRES}
        store = {"openai_accounts": [{"label": "openai-otter", **credential}],
                 "active_openai_account": "openai-otter"}
    else:
        require(provider == "claude", "Unsupported synthetic provider")
        credential = {"access": access, "refresh": refresh, "expires": EXPIRES,
                      "scopes": [], "subscription_type": None}
        store = {"anthropic_accounts": [{"label": "claude-otter", **credential}],
                 "active_anthropic_account": "claude-otter"}
    return store, {"version": 1, "provider": provider, "credential": credential}


def token_hashes(data):
    return sorted({digest(token) for token in TOKEN_RE.findall(data)})


def isolated_env(root):
    root = Path(root)
    return {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": str(root / "home"),
            "USER": "jcode-import-acceptance", "LANG": "C.UTF-8", "TERM": "xterm-256color",
            "JCODE_HOME": str(root / "jcode"), "JCODE_RUNTIME_DIR": str(root / "runtime"),
            "XDG_RUNTIME_DIR": str(root / "runtime"),
            "XDG_CONFIG_HOME": str(root / "home" / ".config"),
            "XDG_CACHE_HOME": str(root / "home" / ".cache"),
            "JCODE_NO_BROWSER": "1", "NO_BROWSER": "1", "BROWSER": "/bin/false",
            "JCODE_NO_TELEMETRY": "1", "DO_NOT_TRACK": "1", "JCODE_WAKE_MODE": "external",
            "HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9",
            "ALL_PROXY": "http://127.0.0.1:9", "NO_PROXY": "",
            "http_proxy": "http://127.0.0.1:9", "https_proxy": "http://127.0.0.1:9",
            "all_proxy": "http://127.0.0.1:9", "no_proxy": ""}


def check_payload(payload, provider, expected):
    """Gate before invoking a real CLI. Errors never contain payload contents."""
    require(0 < len(payload) <= MAX_PAYLOAD, "Invalid synthetic payload size")
    item = json.loads(payload)
    require(set(item) == {"version", "provider", "credential"}
            and item["version"] == 1 and item["provider"] == provider,
            "Unexpected transfer envelope")
    credential = item["credential"]
    access, refresh, expiry = (("access_token", "refresh_token", "expires_at")
                               if provider == "openai" else ("access", "refresh", "expires"))
    allowed = ({access, refresh, expiry, "id_token", "account_id"} if provider == "openai"
               else {access, refresh, expiry, "scopes", "subscription_type"})
    require(set(credential).issubset(allowed) and credential.get(expiry) == EXPIRES,
            "Unexpected synthetic credential fields")
    for key in (access, refresh):
        require(isinstance(credential.get(key), str)
                and TOKEN_RE.fullmatch(credential[key].encode()) is not None,
                "Refusing non-synthetic credentials")
    require(all(credential.get(key) is None for key in ("id_token", "account_id", "subscription_type"))
            and credential.get("scopes", []) == [], "Unexpected credential identity")
    require(token_hashes(payload) == expected, "Payload is not selected local synthetic provider")


def scan_files(root, allowed):
    """Inspect all private artifacts, exempting only exact expected auth stores."""
    stores = {}
    for path in Path(root).rglob("*"):
        require(not path.is_symlink(), "Unexpected symlink in isolated acceptance state")
        if not path.is_file():
            continue
        require(path.stat().st_size <= 64 * 1024 * 1024, "Oversized acceptance artifact")
        relative = str(path.relative_to(root))
        data = path.read_bytes()
        hashes = token_hashes(data)
        if relative in allowed:
            stores[relative] = {"sha256": digest(data), "mode": stat.S_IMODE(path.stat().st_mode),
                                "tokens": hashes}
        else:
            require(not hashes, "Synthetic token leaked outside expected credential stores")
    return stores


# Ship only source code and expected token HASHES over setup/control stdin.
# Local source tokens do not cross SSH until the actual TUI confirmation.
def remote_common():
    return ("import hashlib,json,os,pathlib,re,stat,subprocess,sys,uuid\n"
            "from pathlib import Path\n" +
            f"MAX_PAYLOAD={MAX_PAYLOAD!r}\nTOKEN_PREFIX={TOKEN_PREFIX!r}\n"
            f"TOKEN_RE=re.compile({TOKEN_RE.pattern!r})\nFILES={FILES!r}\nEXPIRES={EXPIRES!r}\n" +
            "\n".join(inspect.getsource(fn) for fn in
                      (require, digest, fixture, token_hashes, isolated_env, check_payload, scan_files)))
