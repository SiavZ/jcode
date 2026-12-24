# Purpose: Keep the build temp directory on disk instead of in memory.
# Invariants: A TMPDIR set by the caller is kept.
# Outbound module/file tree:
# scripts/lib/dev_cargo_tmpdir.sh
# ├── external: findmnt [build]
# └── external: stat [build]
# shellcheck shell=bash
# Keep the build temp directory of scripts/dev_cargo.sh on disk instead of in memory.

path_is_memory_backed() {
  local path="$1"
  local fs_type=""
  if command -v findmnt >/dev/null 2>&1; then
    fs_type=$(findmnt -n -o FSTYPE --target "$path" 2>/dev/null || true)
  elif [[ "$(uname -s)" == "Linux" ]]; then
    fs_type=$(stat -f -c '%T' "$path" 2>/dev/null || true)
  fi
  case "$fs_type" in
    tmpfs|ramfs) return 0 ;;
    *) return 1 ;;
  esac
}

configure_build_tmpdir() {
  local candidate="${JCODE_BUILD_TMPDIR:-}"
  if [[ -n "$candidate" ]]; then
    build_tmpdir_status="explicit"
  elif [[ -n "${TMPDIR:-}" ]]; then
    build_tmpdir_status="inherited"
    return
  elif ! path_is_memory_backed /tmp; then
    return
  elif [[ -n "${JCODE_SCRATCH_DIR:-}" ]]; then
    candidate="$JCODE_SCRATCH_DIR/cargo-tmp"
    build_tmpdir_status="jcode-scratch"
  elif [[ -n "${JCODE_HOME:-}" ]]; then
    candidate="$JCODE_HOME/scratch/cargo-tmp"
    build_tmpdir_status="jcode-home"
  elif [[ -n "${HOME:-}" ]]; then
    candidate="$HOME/.jcode/scratch/cargo-tmp"
    build_tmpdir_status="home-scratch"
  else
    candidate="$repo_root/target/jcode-scratch/cargo-tmp"
    build_tmpdir_status="target-scratch"
  fi

  if mkdir -p "$candidate" 2>/dev/null; then
    export TMPDIR="$candidate"
    log "using disk-backed build temp directory: $TMPDIR"
  else
    build_tmpdir_status="fallback-system-default"
    log "could not create build temp directory $candidate; using system default"
  fi
}
