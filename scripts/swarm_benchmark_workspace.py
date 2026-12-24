# Purpose: Prepare the task workspace and read its cycle count.
# Invariants: A trial never changes the task source.
# Outbound module/file tree:
# scripts/swarm_benchmark_workspace.py
# ├── external: git [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: shutil [runtime]
# ├── external: subprocess [runtime]
# └── external: sys [runtime]
"""The take-home task: its workspace copy, its prompt and its cycle count."""

import os
import shutil
import subprocess
import sys
from pathlib import Path

TAKEHOME_SOURCE = os.environ.get(
    "TAKEHOME_SOURCE", str(Path.home() / "original_performance_takehome")
)
BENCHMARK_DIR = "/tmp/takehome-benchmark"
BASELINE = 147734


# ---------------------------------------------------------------------------
# Workspace helpers
# ---------------------------------------------------------------------------

def setup_workspace(name: str) -> str:
    """Create a clean copy of the take-home challenge."""
    workspace = os.path.join(BENCHMARK_DIR, name)
    if os.path.exists(workspace):
        shutil.rmtree(workspace)
    shutil.copytree(TAKEHOME_SOURCE, workspace)
    # Initialize a git repo so swarm_id detection works
    subprocess.run(["git", "init"], cwd=workspace, capture_output=True)
    subprocess.run(["git", "add", "."], cwd=workspace, capture_output=True)
    subprocess.run(
        ["git", "commit", "-m", "initial"],
        cwd=workspace,
        capture_output=True,
        env={**os.environ, "GIT_AUTHOR_NAME": "bench", "GIT_AUTHOR_EMAIL": "b@b",
             "GIT_COMMITTER_NAME": "bench", "GIT_COMMITTER_EMAIL": "b@b"},
    )
    return workspace


def get_cycles(workspace: str) -> "int | None":
    """Run submission_tests.py and extract cycle count, or None without one."""
    try:
        result = subprocess.run(
            [sys.executable, "tests/submission_tests.py", "-v"],
            cwd=workspace,
            capture_output=True,
            text=True,
            timeout=120,
        )
        for line in (result.stdout + result.stderr).split("\n"):
            if "CYCLES:" in line:
                return int(line.split("CYCLES:")[1].strip())
    except Exception as e:
        print(f"  Error getting cycles: {e}")
    return None


def get_test_summary(workspace: str) -> str:
    """Run submission tests and return the full output summary."""
    try:
        result = subprocess.run(
            [sys.executable, "tests/submission_tests.py", "-v"],
            cwd=workspace,
            capture_output=True,
            text=True,
            timeout=120,
        )
        return result.stdout + result.stderr
    except Exception as e:
        return f"Error: {e}"


# ---------------------------------------------------------------------------
# Optimization prompt
# ---------------------------------------------------------------------------

OPTIMIZATION_PROMPT_TEMPLATE = """Optimize the build_kernel() method in perf_takehome.py to minimize cycle count \
on the VLIW SIMD machine simulator. The baseline is 147,734 cycles.

IMPORTANT: You MUST work in this directory: {workspace}
All file paths should be relative to or within this directory.

Key files (in {workspace}):
- problem.py: Defines the Machine, instruction set, slot limits, engines
- perf_takehome.py: Contains KernelBuilder.build_kernel() - THIS is what you optimize
- tests/submission_tests.py: Run to verify correctness and see cycle count. DO NOT modify tests/.

Machine details (read problem.py for full spec):
- VLEN=8 vector width, N_CORES=1
- VLIW bundles: multiple operations per cycle, subject to slot limits per engine
- Engines: load, store, alu, flow, debug, vload, vstore, valu
- Scratch memory for temporaries (SCRATCH_SIZE limit)

Focus on these optimization strategies:
1. Vectorization - use VALU/VLOAD/VSTORE engines with VLEN=8 to process 8 elements at once
2. VLIW instruction packing - bundle independent operations into the same cycle
3. Loop structure - unroll loops, reduce iteration overhead
4. Hash function optimization - it runs many times; pack hash stages
5. Efficient memory access patterns - batch loads/stores, reduce address computation

After each change, verify with: cd {workspace} && python tests/submission_tests.py

Work efficiently - focus on the highest-impact optimizations first."""
