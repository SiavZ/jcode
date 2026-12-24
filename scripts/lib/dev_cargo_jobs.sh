# Purpose: Size the Cargo job count from the memory that is free now.
# Invariants: An explicit job count wins and a failed probe leaves the Cargo default.
# Outbound module/file tree:
# scripts/lib/dev_cargo_jobs.sh
# ├── external: awk [build]
# ├── external: pgrep [build]
# ├── external: sed [build]
# └── external: vm_stat [build]
# shellcheck shell=bash
# Size the Cargo job count of scripts/dev_cargo.sh from the memory that is free now.

meminfo_kib() {
  local key="$1"
  awk -v key="$key" '$1 == key ":" { print $2; exit }' /proc/meminfo 2>/dev/null || true
}

macos_available_memory_kib() {
  command -v vm_stat >/dev/null 2>&1 || return 1

  local stats page_size free_pages inactive_pages speculative_pages
  stats=$(LC_ALL=C vm_stat 2>/dev/null) || return 1
  page_size=$(printf '%s\n' "$stats" \
    | sed -n '1s/.*page size of \([0-9][0-9]*\) bytes.*/\1/p')
  free_pages=$(printf '%s\n' "$stats" \
    | awk '$1 == "Pages" && $2 == "free:" { sub(/\.$/, "", $3); print $3; exit }')
  inactive_pages=$(printf '%s\n' "$stats" \
    | awk '$1 == "Pages" && $2 == "inactive:" { sub(/\.$/, "", $3); print $3; exit }')
  speculative_pages=$(printf '%s\n' "$stats" \
    | awk '$1 == "Pages" && $2 == "speculative:" { sub(/\.$/, "", $3); print $3; exit }')

  [[ "$page_size" =~ ^[0-9]+$ && "$page_size" -gt 0 ]] || return 1
  [[ "$free_pages" =~ ^[0-9]+$ ]] || return 1
  [[ "$inactive_pages" =~ ^[0-9]+$ ]] || return 1
  [[ "$speculative_pages" =~ ^[0-9]+$ ]] || return 1

  # Inactive and speculative pages are reclaimable without swapping. Purgeable
  # pages are intentionally not added because they can already be represented in
  # those categories, and double-counting would make the job limit less safe.
  printf '%s\n' "$(( (free_pages + inactive_pages + speculative_pages) * page_size / 1024 ))"
}

available_memory_kib() {
  local value
  case "$(uname -s)" in
    Linux)
      [[ -r /proc/meminfo ]] || return 1
      value=$(meminfo_kib MemAvailable)
      ;;
    Darwin)
      value=$(macos_available_memory_kib) || return 1
      ;;
    *)
      return 1
      ;;
  esac
  [[ "$value" =~ ^[0-9]+$ && "$value" -gt 0 ]] || return 1
  printf '%s\n' "$value"
}

selfdev_low_memory_default_needed() {
  [[ "$(uname -s)" == "Linux" ]] || return 1
  [[ -r /proc/meminfo ]] || return 1
  command -v pgrep >/dev/null 2>&1 || return 1
  pgrep -x earlyoom >/dev/null 2>&1 || return 1

  local mem_total_kib mem_available_kib swap_total_kib
  mem_total_kib=$(meminfo_kib MemTotal)
  mem_available_kib=$(meminfo_kib MemAvailable)
  swap_total_kib=$(meminfo_kib SwapTotal)
  [[ -n "$mem_total_kib" && -n "$mem_available_kib" && -n "$swap_total_kib" ]] || return 1

  # On small no-swap machines, earlyoom can terminate the root jcode rustc
  # around 1-3 GiB RSS before the kernel OOM killer would report anything.
  # Keep this adaptive so larger workstations, and currently-idle smaller
  # workstations with enough headroom, retain the faster inherited selfdev
  # profile by default.
  (( swap_total_kib == 0 && mem_total_kib < 24576 * 1024 && mem_available_kib < 8192 * 1024 ))
}

cpu_count() {
  local n
  n=$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)
  [[ "$n" =~ ^[0-9]+$ && "$n" -ge 1 ]] || n=1
  printf '%s\n' "$n"
}

# Choose a Cargo job count from *currently available* memory so concurrent
# builds (e.g. several self-dev agents on one machine) self-throttle instead of
# all assuming the full core count and tripping earlyoom/OOM.
#
# After the monolith was split into the jcode-base/app-core/tui/cli crate DAG,
# the largest single rustc unit is jcode-base, which has grown back to a
# measured ~1.6 GiB RSS peak (selfdev profile, sampled VmRSS while building the
# lib), down from the old 2.5-3 GiB monolith but above the original ~1.28 GiB
# post-split figure. We budget ~1.75 GiB of currently-available memory per job:
# a deliberate cushion above the measured peak (rustc's true VmHWM can exceed a
# coarse sample, and jcode-base keeps growing) so a fresh build under load backs
# off before earlyoom SIGTERMs it. Clamp into [1, cpus]. On an idle 15 GiB
# machine this still uses ~7 of 8 cores; under memory pressure a fresh build
# backs off further. An explicit CARGO_BUILD_JOBS / JCODE_BUILD_JOBS always
# wins. Linux reads MemAvailable; macOS conservatively sums reclaimable vm_stat
# pages. Unsupported hosts and failed probes fall back to Cargo's configuration.
select_build_jobs() {
  # Respect an explicit override from either env var.
  local override="${JCODE_BUILD_JOBS:-${CARGO_BUILD_JOBS:-}}"
  if [[ -n "$override" ]]; then
    if [[ "$override" =~ ^[0-9]+$ && "$override" -ge 1 ]]; then
      export CARGO_BUILD_JOBS="$override"
      build_jobs_status="override:$override"
      return
    fi
    # Invalid override: warn and fall through to adaptive sizing.
    log "ignoring invalid job override '$override' (expected a positive integer); using adaptive sizing"
    unset CARGO_BUILD_JOBS
  fi

  local mem_available_kib
  if ! mem_available_kib=$(available_memory_kib); then
    build_jobs_status="cargo-default"
    return
  fi

  local cpus mib_per_job_default mib_per_job
  cpus=$(cpu_count)

  # Per-job memory budget (MiB). Sized with a cushion above the largest measured
  # rustc unit (jcode-base, ~1.6 GiB RSS sampled) so an idle machine uses nearly
  # every core while a memory-pressured one backs off before earlyoom kills a
  # build. Tunable per host via JCODE_BUILD_MIB_PER_JOB.
  mib_per_job_default=1792
  mib_per_job="${JCODE_BUILD_MIB_PER_JOB:-$mib_per_job_default}"
  [[ "$mib_per_job" =~ ^[0-9]+$ && "$mib_per_job" -ge 256 ]] || mib_per_job="$mib_per_job_default"

  local mem_available_mib jobs_by_mem jobs
  mem_available_mib=$(( mem_available_kib / 1024 ))
  jobs_by_mem=$(( mem_available_mib / mib_per_job ))
  (( jobs_by_mem < 1 )) && jobs_by_mem=1

  # Final job count is the smaller of "fits in memory" and core count.
  jobs="$jobs_by_mem"
  (( jobs > cpus )) && jobs="$cpus"
  (( jobs < 1 )) && jobs=1

  export CARGO_BUILD_JOBS="$jobs"
  build_jobs_status="adaptive:${jobs} (cpus=${cpus}, mem_avail=${mem_available_mib}MiB, budget=${mib_per_job}MiB/job)"
  if (( jobs < cpus )); then
    log "limiting cargo to ${jobs} job(s) under memory pressure (${mem_available_mib}MiB available, ~${mib_per_job}MiB/job); override with JCODE_BUILD_JOBS"
  fi
}
