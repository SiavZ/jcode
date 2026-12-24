# Purpose: Hold the prompts and the progress log of the headless memory benchmark.
# Invariants: Every tool gets the same turns in the same order.
# Outbound module/file tree:
# scripts/headless_bench_turns.py
# ├── external: sys [runtime]
# └── external: time [runtime]
"""The prompts and the progress log shared by the headless memory benchmark runners."""

from __future__ import annotations

import sys
import time

TURNS = [
    "Use a tool to list the files in the current directory, then reply with just the number of entries.",
    "Read the first 20 lines of README.md with a tool and reply with its top-level title only.",
    "Search the repository for the string 'fn main' with a tool and reply with how many files matched.",
    "In one sentence, summarize what you have learned about this repository so far.",
    "Reply with exactly the word: done",
]


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)
