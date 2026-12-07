#!/usr/bin/env bash
# Purpose: refuse to deploy a build that breaks Claude Code auth, account failover or ACP session open.
# Auth/session regression gate. Every deploy path runs this before it repoints
# ~/.jcode/builds/current or shared-server, so a build that breaks Claude Code
# account routing, failover, or ACP session open never becomes the running
# binary. Exit 0 = safe to publish; anything else = leave the current build.
#
# Each check is one `cargo test` filter. A check that matches zero tests fails,
# so renaming or deleting a regression test cannot silently empty the gate.
#
# Env:
#   JCODE_SKIP_AUTH_GATE=1        skip the gate (loud warning; emergencies only)
#   JCODE_AUTH_GATE_CARGO         cargo command (default: scripts/dev_cargo.sh)
#   JCODE_AUTH_GATE_CARGO_ARGS    extra test args (default: --profile selfdev)
#   JCODE_HOME                    test home (default: a fresh temp dir, never ~/.jcode)
set -uo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$repo_root" || exit 1

if [[ "${JCODE_SKIP_AUTH_GATE:-0}" == "1" ]]; then
  cat >&2 <<'EOF'
############################################################################
# WARNING: JCODE_SKIP_AUTH_GATE=1 -- the auth/session regression gate was  #
# SKIPPED. This build may break Claude Code account routing, failover, or  #
# ACP session open and is being deployed anyway.                           #
############################################################################
EOF
  exit 0
fi

# Word splitting is intended: both values may hold several words.
# shellcheck disable=SC2206
cargo_cmd=(${JCODE_AUTH_GATE_CARGO:-"$repo_root/scripts/dev_cargo.sh"})
# shellcheck disable=SC2206
cargo_args=(${JCODE_AUTH_GATE_CARGO_ARGS:---profile selfdev})

# package|filter[|cargo target flags]. Targets default to --lib; an empty
# filter runs every test in those targets.
checks=(
  # New never-again regressions (weekly-limit failover, saved ACP route IDs).
  "jcode-provider-claude-code-runtime|auth_never_again_|--tests"
  "jcode|auth_never_again_"
  # Claude Code runtime: account pin, rate limits, account refresh.
  "jcode-provider-claude-code-runtime|"
  # Account routing, pins, same-provider failover, claude-code provider.
  "jcode-base|provider::tests::"
  # Claude OAuth/credential selection and refresh.
  "jcode-base|auth::claude"
  # Usage-limit account switching on server turns, session account pins.
  "jcode-app-core|server::turn_failover"
  "jcode-app-core|session_account"
  # ACP session open, model routes, route catalog.
  "jcode|cli::acp::"
)

log_dir=$(mktemp -d "${TMPDIR:-/tmp}/jcode-auth-gate.XXXXXX")
failed=()

# Tests restore JCODE_HOME to the value they started with. Unset, that restore
# point is the user's live ~/.jcode, so give the whole run a throwaway home.
if [[ -z "${JCODE_HOME:-}" ]]; then
  export JCODE_HOME="$log_dir/jcode-home"
  mkdir -m 700 "$JCODE_HOME"
fi

# Fingerprint the real auth stores so a test that writes them fails the gate.
real_auth_files=()
[[ -n "${HOME:-}" ]] && real_auth_files=("$HOME/.jcode/auth.json" "$HOME/.jcode/openai-auth.json")
auth_fingerprint() {
  local file sum mtime
  for file in ${real_auth_files[@]+"${real_auth_files[@]}"}; do
    if [[ ! -e "$file" ]]; then
      printf '%s absent\n' "$file"
      continue
    fi
    if command -v sha256sum >/dev/null 2>&1; then
      sum=$(sha256sum <"$file")
    else
      sum=$(shasum -a 256 <"$file")
    fi
    mtime=$(stat -c %Y "$file" 2>/dev/null || stat -f %m "$file")
    printf '%s %s %s\n' "$file" "${sum%% *}" "$mtime"
  done
}
auth_before=$(auth_fingerprint)
for check in "${checks[@]}"; do
  IFS='|' read -r pkg filter targets <<<"$check"
  targets=${targets:---lib}
  label="$pkg ${filter:-<all tests>} ($targets)"
  log="$log_dir/$(printf '%s' "$check" | tr -c 'A-Za-z0-9_-' '_').log"
  # shellcheck disable=SC2206
  args=(test "${cargo_args[@]}" -p "$pkg" $targets)
  [[ -n "$filter" ]] && args+=("$filter")

  "${cargo_cmd[@]}" "${args[@]}" >"$log" 2>&1
  status=$?
  passed=$(awk '/^test result: ok\./ {s += $4} END {print s + 0}' "$log")

  if [[ "$status" -eq 0 && "$passed" -gt 0 ]]; then
    printf 'auth-gate: ok    %s (%s passed)\n' "$label" "$passed"
    continue
  fi
  failed+=("$label")
  if [[ "$status" -eq 0 || "$status" -eq 97 ]] && ! grep -qE '^running [1-9][0-9]* tests?$' "$log"; then
    printf 'auth-gate: FAIL  %s -- filter matched zero tests (renamed or deleted?)\n' "$label"
    continue
  fi
  printf 'auth-gate: FAIL  %s (exit %s)\n' "$label" "$status"
  # Name the failing tests; fall back to the log tail for compile errors.
  failing=$(grep -E '^test .* \.\.\. FAILED$' "$log" | sed -E 's/^test (.*) \.\.\. FAILED$/    failed: \1/')
  if [[ -n "$failing" ]]; then
    printf '%s\n' "$failing"
  else
    tail -25 "$log" | sed 's/^/    /'
  fi
done

auth_after=$(auth_fingerprint)
if [[ "$auth_before" != "$auth_after" ]]; then
  failed+=("real ~/.jcode auth untouched")
  printf '\nauth-gate: FAIL  a test wrote to your real ~/.jcode auth\n'
  diff <(printf '%s\n' "$auth_before") <(printf '%s\n' "$auth_after") | sed 's/^/    /'
  printf '    (a running jcode daemon refreshing tokens also changes these; rerun to confirm)\n'
fi

if (( ${#failed[@]} )); then
  printf '\nauth-gate: %d check(s) failed; the current build was NOT replaced.\n' "${#failed[@]}"
  printf 'auth-gate: full logs in %s\n' "$log_dir"
  printf 'auth-gate: emergency override (deploys a possibly broken build): JCODE_SKIP_AUTH_GATE=1\n'
  exit 1
fi
rm -rf "$log_dir"
printf 'auth-gate: all %d checks passed\n' "${#checks[@]}"
