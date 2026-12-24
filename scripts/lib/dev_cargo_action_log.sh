# Purpose: Write one JSON line for every Cargo action of the development wrapper.
# Invariants: A failed log write never changes the Cargo exit status.
# Outbound module/file tree:
# scripts/lib/dev_cargo_action_log.sh
# ├── external: date [build]
# └── external: python3 [build]
# shellcheck shell=bash
# Record every Cargo action of scripts/dev_cargo.sh in the Rust action log.

# Persist one record for every Cargo action routed through this wrapper. This is
# deliberately separate from session/tool history so compile and test latency
# can be inspected across sessions and after daemon restarts.
rust_action_log_started_ns=""
rust_action_log_started_at=""
rust_action_log_path=""
rust_action_log_execution="local"
cargo_gate_wait_ms=0

# Some BSD date versions print a literal N for %N. Try an optional subsecond
# clock before falling back to clearly identified whole-second precision.
now_ns() {
  local value
  value=$(date +%s%N)
  case "$value" in
    ''|*[!0-9]*) ;;
    *) printf '%s\n' "$value"; return ;;
  esac
  # Python is already optional for the action log. Missing interpreters,
  # unsupported versions and failed probes must never prevent Cargo running.
  if command -v python3 >/dev/null 2>&1 \
    && value=$(python3 -c 'import time; print(time.time_ns())' 2>/dev/null); then
    case "$value" in
      ''|*[!0-9]*) ;;
      *) printf '%s\n' "$value"; return ;;
    esac
  fi
  log "subsecond clock unavailable; elapsed timing has 1s precision"
  printf '%s000000000\n' "$(date +%s)"
}

start_rust_action_log() {
  case "${JCODE_RUST_ACTION_LOG:-1}" in
    0|false|no|off) return ;;
  esac

  local state_root="${JCODE_HOME:-${HOME:+$HOME/.jcode}}"
  [[ -n "$state_root" ]] || state_root="$repo_root/target/jcode-state"
  rust_action_log_path="${JCODE_RUST_ACTION_LOG_PATH:-$state_root/logs/rust-actions.jsonl}"
  rust_action_log_started_ns=$(now_ns)
  rust_action_log_started_at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  # Preserve the Cargo status even when Bash 3.2 exits after a special builtin.
  trap 'rust_action_exit=$?; record_rust_action_log "$rust_action_exit"; exit "$rust_action_exit"' EXIT
}

record_rust_action_log() {
  local exit_code="$1"
  # An EXIT trap also runs after a failed Cargo command. Disable errexit
  # inside this best-effort logger without changing the original exit status.
  set +e
  [[ -n "$rust_action_log_started_ns" && -n "$rust_action_log_path" ]] || return 0
  trap - EXIT

  local finished_ns duration_ms profile action
  finished_ns=$(now_ns)
  duration_ms=$(( (finished_ns - rust_action_log_started_ns) / 1000000 ))
  profile=$(selected_profile "${cargo_argv[@]}")
  action="${cargo_argv[0]:-unknown}"
  mkdir -p "$(dirname "$rust_action_log_path")" 2>/dev/null || return 0

  JCODE_LOG_STARTED_AT="$rust_action_log_started_at" \
  JCODE_LOG_DURATION_MS="$duration_ms" \
  JCODE_LOG_GATE_WAIT_MS="$cargo_gate_wait_ms" \
  JCODE_LOG_EXIT_CODE="$exit_code" \
  JCODE_LOG_ACTION="$action" \
  JCODE_LOG_PROFILE="$profile" \
  JCODE_LOG_REPO="$repo_root" \
  JCODE_LOG_EXECUTION="$rust_action_log_execution" \
  python3 - "$rust_action_log_path" "${cargo_argv[@]}" <<'PY' || true
import json
import os
import sys

path = sys.argv[1]
record = {
    "started_at": os.environ["JCODE_LOG_STARTED_AT"],
    "duration_ms": int(os.environ["JCODE_LOG_DURATION_MS"]),
    "gate_wait_ms": int(os.environ["JCODE_LOG_GATE_WAIT_MS"]),
    "execution_duration_ms": max(
        0,
        int(os.environ["JCODE_LOG_DURATION_MS"])
        - int(os.environ["JCODE_LOG_GATE_WAIT_MS"]),
    ),
    "exit_code": int(os.environ["JCODE_LOG_EXIT_CODE"]),
    "success": os.environ["JCODE_LOG_EXIT_CODE"] == "0",
    "action": os.environ["JCODE_LOG_ACTION"],
    "profile": os.environ["JCODE_LOG_PROFILE"],
    "repository": os.environ["JCODE_LOG_REPO"],
    "execution": os.environ["JCODE_LOG_EXECUTION"],
    "argv": sys.argv[2:],
}
line = (json.dumps(record, separators=(",", ":")) + "\n").encode()
fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
try:
    os.write(fd, line)
finally:
    os.close(fd)
PY
  return 0
}
