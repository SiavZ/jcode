# Purpose: Run local Cargo behind the host-wide build gate.
# Invariants: Cargo failures are preserved and an explicit test filter must match a test.
# Outbound module/file tree:
# scripts/lib/dev_cargo_run.sh
# ├── external: cargo [build]
# ├── external: flock [build]
# ├── external: grep [build]
# └── external: tee [build]
# shellcheck shell=bash
# Run local Cargo for scripts/dev_cargo.sh behind the host-wide build gate.

cargo_test_has_explicit_filter() {
  [[ "${1:-}" == "test" ]] || return 1

  local expect_value=""
  shift
  for arg in "$@"; do
    if [[ -n "$expect_value" ]]; then
      expect_value=""
      continue
    fi

    case "$arg" in
      --)
        return 1
        ;;
      --bench|--bin|--example|--features|--manifest-path|--message-format|--package|-p|--profile|--target|--target-dir)
        expect_value="$arg"
        ;;
      --bench=*|--bin=*|--example=*|--features=*|--manifest-path=*|--message-format=*|--package=*|-p=*|--profile=*|--target=*|--target-dir=*)
        ;;
      --*)
        ;;
      -*)
        ;;
      *)
        return 0
        ;;
    esac
  done
  return 1
}

run_local_cargo() {
  if cargo_test_has_explicit_filter "${cargo_argv[@]}" && [[ "${JCODE_DEV_CARGO_ALLOW_ZERO_TESTS:-0}" != "1" ]]; then
    local output_file
    output_file=$(mktemp "${TMPDIR:-/tmp}/jcode-dev-cargo.XXXXXX")
    local status=0
    cargo "${cargo_argv[@]}" 2>&1 | tee "$output_file" || status=${PIPESTATUS[0]}
    if [[ "$status" -eq 0 ]] \
      && grep -qE '^running 0 tests$' "$output_file" \
      && ! grep -qE '^running [1-9][0-9]* tests?$' "$output_file"; then
      printf 'dev_cargo: explicit cargo test filter matched zero tests; check the test path/name or set JCODE_DEV_CARGO_ALLOW_ZERO_TESTS=1 to allow this intentionally\n' >&2
      rm -f "$output_file"
      return 97
    fi
    rm -f "$output_file"
    return "$status"
  fi

  if [[ "${JUSTRUST_REMOTE:-}" == "force" ]]; then
    local attempt=1
    local max_attempts=2
    local err_file
    err_file=$(mktemp "${TMPDIR:-/tmp}/jcode-dev-cargo-remote.XXXXXX")
    while true; do
      local status=0
      cargo "${cargo_argv[@]}" 2> >(tee "$err_file" >&2) || status=$?
      if [[ "$status" -eq 0 ]]; then
        rm -f "$err_file"
        return 0
      fi
      if [[ "$attempt" -lt "$max_attempts" ]] && grep -qE \
        'did not acknowledge the sync|another connection changed the source mirror|Resolving timed out|cannot open an ssh session|connection to the remote machine was lost|rsync: connection unexpectedly closed' \
        "$err_file" 2>/dev/null; then
        log "transient hosted justrust error; retrying once (attempt $((attempt + 1))/$max_attempts)..."
        attempt=$((attempt + 1))
        sleep 2
        continue
      fi
      rm -f "$err_file"
      return "$status"
    done
  fi

  cargo "${cargo_argv[@]}"
}

cargo_action_needs_gate() {
  case "${cargo_argv[0]:-}" in
    build|check|clippy|test|bench|run|rustc|rustdoc) return 0 ;;
    *) return 1 ;;
  esac
}

# Cargo's own package-cache and target-dir locks only coordinate processes that
# happen to share those exact directories. Jcode agents also build from scratch
# worktrees, different target directories, and different toolchains, so several
# memory-heavy rustc processes can still run at once. On this 15 GiB development
# machine that makes every build slower and can trigger earlyoom.
#
# Serialize compile-capable local Cargo actions across all jcode worktrees. A
# single Cargo invocation can still use all jobs selected by select_build_jobs,
# so this trades harmful process-level competition for useful crate-level
# parallelism. Nested wrapper calls inherit JCODE_CARGO_GATE_HELD and cannot
# deadlock. Set JCODE_CARGO_GATE=off for an intentional concurrency experiment.
acquire_cargo_gate() {
  cargo_gate_status="not-needed"
  cargo_gate_wait_ms=0
  cargo_action_needs_gate || return 0

  case "${JCODE_CARGO_GATE:-on}" in
    0|false|no|off|disabled)
      cargo_gate_status="disabled"
      return 0
      ;;
  esac
  if [[ "${JCODE_CARGO_GATE_HELD:-0}" == "1" ]]; then
    cargo_gate_status="inherited"
    return 0
  fi
  if ! command -v flock >/dev/null 2>&1; then
    cargo_gate_status="unavailable"
    log "flock is unavailable; running without the host-wide Cargo gate"
    return 0
  fi

  local gate_dir gate_path wait_started_ns wait_finished_ns waited_seconds
  gate_dir="${JCODE_CARGO_GATE_DIR:-${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}}"
  mkdir -p "$gate_dir"
  gate_path="${JCODE_CARGO_GATE_PATH:-$gate_dir/jcode-cargo-build.lock}"
  # Reserve FD 9 for this invocation. Dynamic {var} allocation needs Bash 4.1,
  # but macOS ships Bash 3.2. Keep the FD open until Cargo finishes.
  exec 9>"$gate_path"
  if ! flock -n 9; then
    log "waiting for the host-wide Cargo gate ($gate_path)"
    wait_started_ns=$(now_ns)
    waited_seconds=0
    # Avoid one silent, unbounded flock call. Periodic notes make it clear that
    # the process is alive and blocked behind another compiler rather than hung.
    while ! flock -w 30 9; do
      waited_seconds=$((waited_seconds + 30))
      log "still waiting for the host-wide Cargo gate (${waited_seconds}s elapsed)"
    done
    wait_finished_ns=$(now_ns)
    cargo_gate_wait_ms=$(( (wait_finished_ns - wait_started_ns) / 1000000 ))
  fi
  export JCODE_CARGO_GATE_HELD=1
  cargo_gate_status="acquired"
  log "acquired host-wide Cargo gate (waited ${cargo_gate_wait_ms}ms)"
}
