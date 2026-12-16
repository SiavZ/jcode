#!/usr/bin/env bash
# Purpose: prove the auth gate and dev_cargo test runs never use the real ~/.jcode, and the gate fails on a real-auth clobber but not on a token refresh.
# Invariants: Fake Cargo commands and synthetic accounts exercise both the gate and development wrapper.
# Outbound module/file tree:
# scripts/test_check_auth_regressions.sh
# ├── external: grep [test]
# ├── scripts/check_auth_regressions.sh
# └── scripts/dev_cargo.sh
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tmp=$(cd "$tmp" && pwd -P)
mkdir -p "$tmp/home/.jcode"
long_token() { printf "$1%.0s" {1..60}; }
write_auth() { # label access refresh
  printf '{"anthropic_accounts":[{"label":"%s","record_id":"rec-1","access":"%s","refresh":"%s","expires":%s}],"active_anthropic_account":"%s"}\n' \
    "$1" "$2" "$3" "$RANDOM" "$1" >"$tmp/home/.jcode/auth.json"
}
original_access=$(long_token A)
write_auth work "$original_access" "$(long_token B)"

# Stands in for Cargo: reports one passing test, records the JCODE_HOME it got,
# and optionally changes the real auth store the way a token refresh or a
# leaking test would.
cat >"$tmp/fake-cargo" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "${JCODE_HOME:-<unset>}" >>"$FAKE_SEEN_HOMES"
[[ -z "${JCODE_SOCKET+x}" ]] || { echo 'inherited daemon socket reached a gate test' >&2; exit 1; }
case "${FAKE_AUTH_ACTION:-}" in
  refresh) write_auth work "$(long_token C)" "$(long_token D)"; touch "$HOME/.jcode/auth.json" ;;
  clobber) write_auth claude-fox "$(long_token E)" "$(long_token F)" ;;
  fixture-tokens) write_auth work oauth-access-token oauth-refresh-token ;;
esac
printf 'running 1 test\ntest result: ok. 1 passed; 0 failed\n'
FAKE
chmod +x "$tmp/fake-cargo"
export -f long_token write_auth
export tmp

run_gate() {
  env -u JCODE_HOME -u JCODE_SKIP_AUTH_GATE HOME="$tmp/home" TMPDIR="$tmp" JCODE_SOCKET="$tmp/inherited-daemon.sock" \
    JCODE_AUTH_GATE_CARGO="$tmp/fake-cargo" FAKE_SEEN_HOMES="$tmp/seen" "$@" \
    bash "$repo_root/scripts/check_auth_regressions.sh"
}

: >"$tmp/seen"
if ! run_gate >"$tmp/clean.out" 2>&1; then
  cat "$tmp/clean.out"
  echo "FAIL: clean gate run should pass" >&2
  exit 1
fi
while IFS= read -r seen; do
  case "$seen" in
    "<unset>" | "$tmp/home/.jcode" | "$tmp/home/.jcode/")
      echo "FAIL: a gate check ran with JCODE_HOME=$seen" >&2
      exit 1
      ;;
  esac
done <"$tmp/seen"
[[ -s "$tmp/seen" ]] || { echo "FAIL: fake cargo never ran" >&2; exit 1; }

# A running daemon refreshing tokens rewrites the file but keeps its accounts.
if ! run_gate FAKE_AUTH_ACTION=refresh >"$tmp/refresh.out" 2>&1; then
  cat "$tmp/refresh.out"
  echo "FAIL: a token refresh during the gate run must not fail it" >&2
  exit 1
fi

for action in clobber fixture-tokens; do
  write_auth work "$original_access" "$(long_token B)"
  if run_gate FAKE_AUTH_ACTION="$action" >"$tmp/$action.out" 2>&1; then
    cat "$tmp/$action.out"
    echo "FAIL: gate passed although a test wrote the real ~/.jcode/auth.json ($action)" >&2
    exit 1
  fi
  grep -q 'a test wrote to your real ~/.jcode auth' "$tmp/$action.out" || {
    cat "$tmp/$action.out"
    echo "FAIL: gate did not name the real-auth write ($action)" >&2
    exit 1
  }
done

# Credentials a test already left behind are reported, not fatal.
write_auth work oauth-access-token oauth-refresh-token
run_gate >"$tmp/preexisting.out" 2>&1 || { cat "$tmp/preexisting.out"; echo "FAIL: pre-existing fixtures failed the gate" >&2; exit 1; }
grep -q 'already holds test-fixture credentials' "$tmp/preexisting.out" || {
  cat "$tmp/preexisting.out"
  echo "FAIL: gate did not warn about pre-existing fixture credentials" >&2
  exit 1
}

for token in "$original_access" "$(long_token C)" "$(long_token E)" oauth-access-token; do
  if grep -qF -- "$token" "$tmp"/*.out; then
    echo "FAIL: gate output printed a credential value" >&2
    exit 1
  fi
done

# dev_cargo.sh gives `test` (only) a throwaway JCODE_HOME and removes it after.
mkdir -p "$tmp/bin"
cat >"$tmp/bin/cargo" <<'FAKE'
#!/usr/bin/env bash
printf '%s %s\n' "$1" "${JCODE_HOME:-<unset>}"
FAKE
chmod +x "$tmp/bin/cargo"
run_dev_cargo() {
  env -u JCODE_HOME PATH="$tmp/bin:$PATH" HOME="$tmp/home" TMPDIR="$tmp" \
    JCODE_CARGO_GATE=off JCODE_RUST_ACTION_LOG=0 SCCACHE_DISABLE=1 \
    JCODE_PARALLEL_FRONTEND=0 JCODE_BUILD_GIT_HASH=test JUSTRUST_REMOTE=off \
    "$repo_root/scripts/dev_cargo.sh" "$@" 2>/dev/null | grep -E '^(test|check) '
}
read -r _ test_home < <(run_dev_cargo test -p fake)
case "$test_home" in
  "$tmp"/jcode-test-home.*) ;;
  *) echo "FAIL: dev_cargo test ran with JCODE_HOME=$test_home" >&2; exit 1 ;;
esac
[[ ! -e "$test_home" ]] || { echo "FAIL: dev_cargo left $test_home behind" >&2; exit 1; }
read -r _ check_home < <(run_dev_cargo check -p fake)
[[ "$check_home" == "<unset>" ]] || { echo "FAIL: dev_cargo check changed JCODE_HOME" >&2; exit 1; }

echo "ok: auth gate and dev_cargo tests isolate JCODE_HOME; real-auth clobbers fail the gate, token refreshes do not"
