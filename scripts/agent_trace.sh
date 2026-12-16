#!/usr/bin/env bash
# Purpose: Trace a provider turn with a supplied prompt or the default tool exercise.
# Invariants: The release build runs only when missing and the temporary Jcode home is removed on exit.
# Outbound module/file tree:
# scripts/agent_trace.sh
# ├── external: jcode [test]
# └── scripts/cargo_exec.sh
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
prompt=${1:-"Use the bash tool to run 'pwd', then use the ls tool to list the current directory, then respond with DONE."}
provider=${JCODE_PROVIDER:-auto}
cargo_exec="$repo_root/scripts/cargo_exec.sh"

if [[ ! -x "$repo_root/target/release/jcode" ]]; then
  (cd "$repo_root" && "$cargo_exec" build --release)
fi

workdir=$(mktemp -d)
trap 'rm -rf "$workdir"' EXIT

JCODE_HOME="$workdir" PATH="$repo_root/target/release:$PATH" \
  jcode run --no-update --trace --provider "$provider" "$prompt"
