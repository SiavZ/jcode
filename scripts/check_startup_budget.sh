#!/usr/bin/env bash
# Purpose: Apply the startup benchmark budget to a selected executable.
# Invariants: A missing executable fails before the three-run budget check.
# Outbound module/file tree:
# scripts/check_startup_budget.sh
# ├── external: python3 [test]
# └── scripts/bench_startup.py
# Inbound consuming file tree:
# scripts/check_startup_budget.sh
# └── scripts/test_fast.sh
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
binary=${1:-"$repo_root/target/release/jcode"}

if [[ ! -x "$binary" ]]; then
  echo "Binary not found or not executable: $binary" >&2
  echo "Build it first with: cargo build --release" >&2
  exit 1
fi

exec python3 "$repo_root/scripts/bench_startup.py" "$binary" --check --runs 3
