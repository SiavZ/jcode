#!/usr/bin/env bash
# Purpose: Run Cargo with the memory, linker, feature and toolchain policy of this repository.
# Invariants: The Cargo exit status is preserved and a caller in another checkout gets plain Cargo.
# Outbound module/file tree:
# scripts/dev_cargo.sh
# ├── Cargo.toml
# ├── external: cargo [build]
# ├── external: git [build]
# ├── external: justrust [build]
# ├── external: sccache [build]
# ├── scripts/lib/dev_cargo_action_log.sh
# ├── scripts/lib/dev_cargo_features.sh
# ├── scripts/lib/dev_cargo_jobs.sh
# ├── scripts/lib/dev_cargo_linker.sh
# ├── scripts/lib/dev_cargo_remote.sh
# ├── scripts/lib/dev_cargo_run.sh
# ├── scripts/lib/dev_cargo_tmpdir.sh
# ├── scripts/remote_build.sh
# ├── scripts/remote_config.sh
# └── scripts/rustc-parallel-frontend
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)

# `selfdev test` installs a shell-level `cargo` shim so raw `cargo test/check`
# commands receive this wrapper's memory, linker, feature, and toolchain policy.
# Exporting this recursion guard makes the final `cargo` invocation below bypass
# that shim and resolve the real Cargo binary.
export JCODE_IN_DEV_CARGO=1

# Agent builds routinely saturate every core. At equal priority they starve
# interactive UI threads (Jcode Desktop measured 100-260 ms input latency
# during parallel test builds). Lower this build's priority once, inherited by
# Cargo and every rustc child. Set JCODE_CARGO_NICE=0 to opt out.
if [[ -z "${JCODE_CARGO_NICED:-}" ]]; then
  export JCODE_CARGO_NICED=1
  renice -n "${JCODE_CARGO_NICE:-10}" -p $$ >/dev/null 2>&1 || true
fi

# The exported BashTool shim survives `cd` and child shells. Do not redirect
# Cargo back here when the caller has moved to a different checkout. Compare
# physical paths so entering this checkout through a symlink still works.
case "$(pwd -P)" in
  "$repo_root"|"$repo_root"/*) cd "$repo_root" ;;
  *) exec cargo "$@" ;;
esac

# Self-dev builds launched by the daemon may not carry JCODE_SESSION_ID.
# Explicitly ask the installed justrust Cargo shim to apply hosted routing,
# while preserving caller opt-outs and nested-run recursion protection.
export JUSTRUST_CARGO_ROUTE="${JUSTRUST_CARGO_ROUTE:-1}"

# shellcheck source=scripts/remote_config.sh
source "$repo_root/scripts/remote_config.sh"
jcode_load_remote_config

log() {
  printf 'dev_cargo: %s\n' "$*" >&2
}

# shellcheck source=scripts/lib/dev_cargo_action_log.sh
source "$repo_root/scripts/lib/dev_cargo_action_log.sh"
# shellcheck source=scripts/lib/dev_cargo_features.sh
source "$repo_root/scripts/lib/dev_cargo_features.sh"
# shellcheck source=scripts/lib/dev_cargo_jobs.sh
source "$repo_root/scripts/lib/dev_cargo_jobs.sh"
# shellcheck source=scripts/lib/dev_cargo_linker.sh
source "$repo_root/scripts/lib/dev_cargo_linker.sh"
# shellcheck source=scripts/lib/dev_cargo_remote.sh
source "$repo_root/scripts/lib/dev_cargo_remote.sh"
# shellcheck source=scripts/lib/dev_cargo_tmpdir.sh
source "$repo_root/scripts/lib/dev_cargo_tmpdir.sh"
# shellcheck source=scripts/lib/dev_cargo_run.sh
source "$repo_root/scripts/lib/dev_cargo_run.sh"

selected_linker_mode="not-configured"
selected_linker_desc=""
sccache_status="disabled"
selfdev_low_memory_status="disabled"
feature_profile_status="default"
build_jobs_status="cargo-default"
git_meta_status="not-configured"
build_tmpdir_status="system-default"

selected_profile() {
  # Print the Cargo profile selected by the args, defaulting to "dev" (cargo's
  # default for build/check) when no --profile/--release is present.
  local expect_profile_name="false"
  local profile="dev"
  for arg in "$@"; do
    if [[ "$expect_profile_name" == "true" ]]; then
      profile="$arg"
      expect_profile_name="false"
      continue
    fi
    case "$arg" in
      --release|-r) profile="release" ;;
      --profile=*) profile="${arg#--profile=}" ;;
      --profile) expect_profile_name="true" ;;
    esac
  done
  printf '%s\n' "$profile"
}

# Determine whether the effective build will use incremental compilation.
# sccache cannot cache incremental units, so this gates whether sccache is
# useful at all. CARGO_INCREMENTAL (if set) wins; otherwise infer from the
# profile's incremental setting in Cargo.toml.
build_is_incremental() {
  case "${CARGO_INCREMENTAL:-}" in
    0|false|no|off) return 1 ;;
    1|true|yes|on) return 0 ;;
  esac
  case "$(selected_profile "$@")" in
    # Non-incremental profiles (see Cargo.toml): sccache can produce hits here.
    release-lto) return 1 ;;
    # selfdev/dev/release/test and unknown profiles default to incremental.
    *) return 0 ;;
  esac
}

maybe_enable_sccache() {
  # Explicit wrappers, including empty disable overrides, belong to the caller.
  if [[ ${RUSTC_WRAPPER+x} || ${CARGO_BUILD_RUSTC_WRAPPER+x} ]]; then
    sccache_status="external:${RUSTC_WRAPPER-${CARGO_BUILD_RUSTC_WRAPPER-}}"
    return
  fi

  case "${SCCACHE_DISABLE:-}" in
    1|true|yes|on)
      sccache_status="disabled-by-env"
      log "sccache disabled by SCCACHE_DISABLE"
      return
      ;;
  esac

  # sccache cannot cache incremental compilations, so for our default
  # incremental profiles it produces 0% hits while adding wrapper overhead and
  # misleading "enabled" status. Skip it for incremental builds unless the
  # caller explicitly forces it via JCODE_SCCACHE=1/on/force.
  local force_sccache="${JCODE_SCCACHE:-auto}"
  case "$force_sccache" in
    1|true|yes|on|force) force_sccache="1" ;;
    0|false|no|off|never)
      sccache_status="disabled-by-jcode-sccache"
      log "sccache disabled by JCODE_SCCACHE"
      return
      ;;
    *) force_sccache="auto" ;;
  esac

  if [[ "$force_sccache" != "1" ]] && build_is_incremental "$@"; then
    sccache_status="skipped-incremental"
    log "sccache skipped for incremental build (it cannot cache incremental units; set JCODE_SCCACHE=on to force, or use a non-incremental profile)"
    return
  fi

  if command -v sccache >/dev/null 2>&1; then
    sccache --start-server >/dev/null 2>&1 || true
    export RUSTC_WRAPPER=sccache
    sccache_status="enabled"
    log "using sccache"
  else
    sccache_status="not-found"
    log "sccache not found; using direct rustc"
  fi
}

uses_selfdev_profile() {
  local expect_profile_name="false"
  for arg in "$@"; do
    if [[ "$expect_profile_name" == "true" ]]; then
      [[ "$arg" == "selfdev" ]] && return 0
      expect_profile_name="false"
      continue
    fi

    case "$arg" in
      --profile=selfdev)
        return 0
        ;;
      --profile)
        expect_profile_name="true"
        ;;
    esac
  done
  return 1
}

# Keep `jcode-build-meta`'s embedded git metadata in lockstep with HEAD without
# making it watch `.git` mtimes.
#
# `jcode-build-meta/build.rs` deliberately does NOT declare `.git/HEAD`/`.git/index`
# as `rerun-if-changed` inputs, because their mtimes change on every `git add`,
# `git status`, commit, and concurrent-agent git op -- which would force a
# full-tree recompile (base -> app-core -> tui -> cli) on every incremental
# build. The trade-off was that after a commit the binary kept embedding the
# previous short hash, so the self-dev publish guard rejected it with
# "binary was built from git hash X, but source state is Y" until someone
# manually touched Cargo.toml.
#
# Instead, export the *value* of the current git hash/date. build.rs declares
# `cargo:rerun-if-env-changed=JCODE_BUILD_GIT_HASH` (and _DATE), so cargo reruns
# the build script ONLY when these values change -- i.e. exactly when HEAD moves
# -- and never on a bare `git add`/`status` or repeated builds on the same
# commit. This keeps the embedded hash correct after every commit while keeping
# same-commit incremental builds fully incremental. We intentionally do NOT
# export JCODE_BUILD_GIT_DIRTY here: the dirty flag flips on every edit and would
# reintroduce per-build churn; the publish guard validates dirty builds via the
# source fingerprint / mtime path instead of the embedded flag.
export_git_build_metadata() {
  # Hosted snapshots have no Git history. Describe against the package's base
  # tag so build.rs can recover exactly the same commit offset remotely.
  if [[ -z "${JCODE_BUILD_GIT_TAG+x}" ]] && command -v git >/dev/null 2>&1; then
    local base_version description
    base_version="$(awk '/^\[package\]/{package=1; next} /^\[/{package=0} package && /^version *=/{gsub(/"/, "", $3); print $3; exit}' "$repo_root/Cargo.toml")"
    if [[ -n "$base_version" ]] && description="$(git -C "$repo_root" describe --tags --long --match "v${base_version}" HEAD 2>/dev/null)"; then
      export JCODE_BUILD_GIT_TAG="$description"
    fi
  fi
  # Hosted source snapshots do not include .git. Forward the history alongside
  # the identity metadata so /changelog is populated in hosted self-dev builds.
  # Preserve explicit caller overrides, including an intentionally empty one.
  if [[ -z "${JCODE_BUILD_CHANGELOG_RAW+x}" ]] && command -v git >/dev/null 2>&1; then
    local changelog
    if changelog="$(git -C "$repo_root" log -700 --format='%h|%ct|%D|%s' 2>/dev/null)"; then
      export JCODE_BUILD_CHANGELOG_RAW="$changelog"
    fi
  fi
  # Respect any value the caller already set (e.g. release/CI pipelines).
  if [[ -n "${JCODE_BUILD_GIT_HASH:-}" ]]; then
    git_meta_status="external:${JCODE_BUILD_GIT_HASH}"
    return
  fi
  if ! command -v git >/dev/null 2>&1; then
    git_meta_status="git-not-found"
    return
  fi
  local hash date
  hash="$(git -C "$repo_root" rev-parse --short HEAD 2>/dev/null || true)"
  if [[ -z "$hash" ]]; then
    git_meta_status="no-head"
    return
  fi
  export JCODE_BUILD_GIT_HASH="$hash"
  date="$(git -C "$repo_root" log -1 --format=%ci 2>/dev/null || true)"
  if [[ -n "$date" ]]; then
    export JCODE_BUILD_GIT_DATE="$date"
  fi
  git_meta_status="hash=${hash}"
}

maybe_configure_low_memory_selfdev() {
  if ! uses_selfdev_profile "$@"; then
    selfdev_low_memory_status="not-selfdev"
    return
  fi

  local mode="${JCODE_SELFDEV_LOW_MEMORY:-auto}"
  case "$mode" in
    1|true|yes|on|force)
      ;;
    0|false|no|off|never)
      selfdev_low_memory_status="disabled-by-env"
      return
      ;;
    auto|"")
      if ! selfdev_low_memory_default_needed; then
        selfdev_low_memory_status="auto-not-needed"
        return
      fi
      ;;
    *)
      printf 'error: unsupported JCODE_SELFDEV_LOW_MEMORY=%s (expected auto|on|off)\n' "$mode" >&2
      exit 1
      ;;
  esac

  export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
  export CARGO_PROFILE_SELFDEV_INCREMENTAL="${CARGO_PROFILE_SELFDEV_INCREMENTAL:-true}"
  export CARGO_PROFILE_SELFDEV_CODEGEN_UNITS="${CARGO_PROFILE_SELFDEV_CODEGEN_UNITS:-256}"
  # The low-memory profile deliberately keeps incremental compilation enabled
  # to avoid repeatedly rebuilding large root crates. sccache rejects Cargo
  # incremental builds, so default to direct rustc unless the caller opts out
  # of low-memory mode entirely.
  export SCCACHE_DISABLE="${SCCACHE_DISABLE:-1}"
  selfdev_low_memory_status="enabled:incremental=${CARGO_PROFILE_SELFDEV_INCREMENTAL},codegen-units=${CARGO_PROFILE_SELFDEV_CODEGEN_UNITS}"
  log "using low-memory selfdev overrides (${selfdev_low_memory_status#enabled:})"
}

# Enable rustc's parallel front-end (`-Zthreads`) for the unoptimized
# iteration profiles (dev/selfdev/test). The jcode monoliths spend most of an
# opt-level 0 compile in the single-threaded front-end (type/borrow checking),
# so extra front-end threads are the highest-leverage compile-time lever.
#
# Measured on a 16-thread Intel Core Ultra X9 388H, full re-check of one crate:
#   jcode-base      29.3s -> 8.8s   (-Zthreads=8, +0.08 GiB RSS)
#   jcode-app-core  25.7s -> 8.9s   (-Zthreads=8, +0.2 GiB RSS)
#
# This is applied through Cargo's RUSTC_WRAPPER
# (scripts/rustc-parallel-frontend), not RUSTFLAGS or RUSTC_WORKSPACE_WRAPPER:
#   - only local crates (sources outside CARGO_HOME) get the flag, so registry
#     and git dependency artifacts are untouched;
#   - RUSTC_WRAPPER is not hashed into crate metadata or fingerprints, so raw
#     `cargo` (rust-analyzer, CI) and wrapped builds share the same artifacts;
#   - it works on the stable toolchain (the wrapper sets RUSTC_BOOTSTRAP=1 for
#     those rustc invocations only), so no nightly install is required;
#   - optimized compiles (release/release-lto/publish) are passed through.
# Keep it stable between builds: rustc's incremental cache is keyed on the
# flags, so flipping it recompiles the affected crates once.
#
# Controls:
#   JCODE_PARALLEL_FRONTEND=auto|0     (default auto = on for dev/selfdev/test)
#   JCODE_FRONTEND_THREADS=<n>         (default min(8, CPUs))
parallel_frontend_status="disabled"

configure_parallel_frontend() {
  local profile
  profile=$(selected_profile "$@")
  case "$profile" in
    dev|selfdev|test) ;;
    *)
      parallel_frontend_status="skipped-profile:${profile}"
      return 0
      ;;
  esac

  if [[ ${RUSTC_WRAPPER+x} || ${CARGO_BUILD_RUSTC_WRAPPER+x} ]]; then
    parallel_frontend_status="skipped-external-rustc-wrapper:${RUSTC_WRAPPER-${CARGO_BUILD_RUSTC_WRAPPER-}}"
    return 0
  fi

  export RUSTC_WRAPPER="$repo_root/scripts/rustc-parallel-frontend"
  case "${JCODE_PARALLEL_FRONTEND:-auto}" in
    0|false|no|off)
      parallel_frontend_status="disabled-by-env:wrapper-passthrough"
      return 0
      ;;
  esac
  parallel_frontend_status="enabled:rustc-wrapper:threads=${JCODE_FRONTEND_THREADS:-auto}"
  log "using parallel rustc front-end for local crates (-Zthreads=${JCODE_FRONTEND_THREADS:-auto})"
}

print_setup() {
  if [[ -n "${JCODE_DEV_FEATURE_PROFILE:-}" && "${JCODE_DEV_FEATURE_PROFILE}" != "default" ]]; then
    feature_profile_status="${JCODE_DEV_FEATURE_PROFILE}"
  fi
  local cargo_gate_mode="${JCODE_CARGO_GATE:-on}"
  local cargo_gate_dir="${JCODE_CARGO_GATE_DIR:-${XDG_RUNTIME_DIR:-${TMPDIR:-/tmp}}}"
  cat <<EOF
repo_root=$repo_root
os=$(uname -s)
arch=$(uname -m)
sccache_status=$sccache_status
selfdev_low_memory_status=$selfdev_low_memory_status
parallel_frontend_status=$parallel_frontend_status
build_jobs_status=$build_jobs_status
cargo_build_jobs=${CARGO_BUILD_JOBS:-<unset>}
cargo_gate_mode=$cargo_gate_mode
cargo_gate_path=${JCODE_CARGO_GATE_PATH:-$cargo_gate_dir/jcode-cargo-build.lock}
build_tmpdir_status=$build_tmpdir_status
tmpdir=${TMPDIR:-<unset>}
feature_profile_status=$feature_profile_status
git_meta_status=$git_meta_status
build_git_hash=${JCODE_BUILD_GIT_HASH:-<unset>}
rustc_wrapper=${RUSTC_WRAPPER:-<unset>}
linker_mode=$selected_linker_mode
linker_desc=${selected_linker_desc:-<none>}
linker=${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER:-<unset>}
rustflags=${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-<unset>}
EOF
}

validate_feature_profile
configure_build_tmpdir
export_git_build_metadata
maybe_configure_low_memory_selfdev "$@"
maybe_enable_sccache "$@"
configure_parallel_frontend "$@"

if [[ "$(uname -s)" == "Linux" ]] && [[ "$(uname -m)" == "x86_64" ]]; then
  configure_linux_linker
fi

if [[ "${1:-}" == "--print-setup" ]]; then
  select_build_jobs
  print_setup
  exit 0
fi

cargo_argv=()
while IFS= read -r -d '' arg; do
  cargo_argv+=("$arg")
done < <(build_cargo_argv "$@")

start_rust_action_log

# Tests restore JCODE_HOME to whatever they found. Without this, "unset" makes
# every restore point at the user's live ~/.jcode auth. Set after the action
# log so its path still follows the caller's home.
if [[ "${cargo_argv[0]:-}" == "test" && -z "${JCODE_HOME:-}" ]]; then
  dev_cargo_test_home=$(mktemp -d "${TMPDIR:-/tmp}/jcode-test-home.XXXXXX")
  # Stores refuse symlinked paths, and macOS TMPDIR sits under the /var symlink.
  JCODE_HOME=$(cd "$dev_cargo_test_home" && pwd -P)
  export JCODE_HOME
  trap 'rust_action_exit=$?; rm -rf "$dev_cargo_test_home"; record_rust_action_log "$rust_action_exit"; exit "$rust_action_exit"' EXIT
fi

# Self-dev builds compile the whole jcode binary, which saturates every core
# for minutes and drains a laptop battery. When `cargo` is the justrust proxy
# and the caller has not picked a route, force them onto hosted build
# machines; justrust brings the optimized binary back into target/selfdev.
# Opt out with JUSTRUST_REMOTE=off JUSTRUST_LOCAL_REASON=<why>.
if [[ -z "${JUSTRUST_REMOTE:-}" && "${cargo_argv[0]:-}" == "build" ]] \
  && [[ " ${cargo_argv[*]} " == *" --profile selfdev "* || " ${cargo_argv[*]} " == *" --profile=selfdev "* ]] \
  && command -v justrust >/dev/null 2>&1; then
  export JUSTRUST_REMOTE=force JUSTRUST_REMOTE_REQUIRED=1
  log "selfdev build: routing to hosted justrust (JUSTRUST_REMOTE=force)"
fi

if [[ "${JCODE_REMOTE_CARGO:-0}" == "1" ]]; then
  if remote_cargo_preflight; then
    log "using remote cargo via scripts/remote_build.sh"
    rust_action_log_execution="remote"
    "$repo_root/scripts/remote_build.sh" "${cargo_argv[@]}"
    exit $?
  fi
  if [[ "$(remote_cargo_fallback_mode)" == "local" ]]; then
    log "remote cargo unavailable; falling back to local cargo (set JCODE_REMOTE_CARGO_FALLBACK=error to fail instead)"
  else
    log "remote cargo unavailable and fallback disabled"
    exit 75
  fi
fi

acquire_cargo_gate
# Size the in-process parallelism only after competing jcode Cargo processes
# have drained. Measuring before the wait would preserve an unnecessarily low
# one-job decision even after memory becomes available.
select_build_jobs
run_local_cargo
