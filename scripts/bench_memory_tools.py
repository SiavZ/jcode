# Purpose: Describe the command line and version command of each benchmarked CLI.
# Invariants: Every tool name in the default list has a spec.
# Outbound module/file tree:
# scripts/bench_memory_tools.py
# ├── external: bash [runtime]
# ├── external: dataclasses [runtime]
# ├── external: npm [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# └── external: subprocess [runtime]
"""Command lines and versions of the CLIs measured by the memory benchmark."""

from __future__ import annotations

import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path


@dataclass
class ToolSpec:
    name: str
    argv: list[str]
    version_argv: list[str]
    env: dict[str, str] | None = None
    jcode: bool = False
    # Command-line substrings for detached daemons/workers that escape the
    # launched process tree (e.g. Prime Agent's daemon and Python kernels).
    extra_proc_patterns: tuple[str, ...] = ()


def shutil_which(name: str) -> str | None:
    return subprocess.run(
        ["bash", "-lc", f"command -v {name}"], capture_output=True, text=True, check=False
    ).stdout.strip() or None


def detect_pi_bin() -> str:
    direct = shutil_which("pi")
    if direct:
        return direct
    prefix = subprocess.check_output(["npm", "prefix", "-g"], text=True).strip()
    candidate = Path(prefix) / "bin" / "pi"
    if candidate.exists():
        return str(candidate)
    return "pi"


def build_specs() -> dict[str, ToolSpec]:
    jcode = shutil.which("jcode") or str(Path.home() / ".local/bin/jcode")
    codex = shutil.which("codex") or "/usr/bin/codex"
    opencode = shutil.which("opencode") or "/usr/bin/opencode"
    copilot = shutil.which("copilot") or str(Path.home() / ".local/bin/copilot")
    cursor_agent = shutil.which("cursor-agent") or str(Path.home() / ".local/bin/cursor-agent")
    claude = shutil.which("claude") or str(Path.home() / ".local/bin/claude")
    agy = shutil.which("agy") or str(Path.home() / ".local/bin/agy")
    prime_agent = shutil.which("prime-agent") or str(Path.home() / ".local/bin/prime-agent")
    specs = {
        "jcode_memory_off": ToolSpec(
            name="jcode_memory_off",
            argv=[jcode, "--no-update", "--no-selfdev"],
            version_argv=[jcode, "version"],
            env={"JCODE_NO_TELEMETRY": "1", "JCODE_MEMORY_ENABLED": "0"},
            jcode=True,
        ),
        "jcode_memory_on": ToolSpec(
            name="jcode_memory_on",
            argv=[jcode, "--no-update", "--no-selfdev"],
            version_argv=[jcode, "version"],
            env={"JCODE_NO_TELEMETRY": "1", "JCODE_MEMORY_ENABLED": "1"},
            jcode=True,
        ),
        "pi": ToolSpec(
            name="pi",
            argv=[detect_pi_bin()],
            version_argv=[detect_pi_bin(), "--version"],
        ),
        "prime_agent": ToolSpec(
            name="prime_agent",
            argv=[prime_agent],
            version_argv=[prime_agent, "--version"],
            extra_proc_patterns=(
                "/share/prime-agent/prime-agent",
                "/.prime/agent/kernel-venv/bin/python",
            ),
        ),
        "codex": ToolSpec(
            name="codex",
            argv=[codex],
            version_argv=[codex, "--version"],
        ),
        "opencode": ToolSpec(
            name="opencode",
            argv=[opencode],
            version_argv=[opencode, "--version"],
        ),
        "copilot_cli": ToolSpec(
            name="copilot_cli",
            argv=[copilot],
            version_argv=[copilot, "--version"],
        ),
        "cursor_agent": ToolSpec(
            name="cursor_agent",
            argv=[cursor_agent],
            version_argv=[cursor_agent, "--version"],
        ),
        "claude_code": ToolSpec(
            name="claude_code",
            argv=[claude],
            version_argv=[claude, "--version"],
        ),
        "antigravity_cli": ToolSpec(
            name="antigravity_cli",
            argv=[agy],
            version_argv=[agy, "--version"],
        ),
    }
    return specs
