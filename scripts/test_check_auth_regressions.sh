#!/usr/bin/env bash
# Purpose: prove the auth gate and dev_cargo test runs never use the real ~/.jcode, and the gate fails on a real-auth write.
set -euo pipefail

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/home/.jcode"
printf '{"anthropic_accounts":[]}\n' >"$tmp/home/.jcode/auth.json"

# Stands in for Cargo: reports one passing test, records the JCODE_HOME it got,
# and optionally behaves like a leaking test by writing the real auth store.
cat >"$tmp/fake-cargo" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "${JCODE_HOME:-<unset>}" >>"$FAKE_SEEN_HOMES"
if [[ "${FAKE_WRITE_REAL_AUTH:-0}" == "1" ]]; then
  printf '{"leaked":true}\n' >"$HOME/.jcode/auth.json"
fi
printf 'running 1 test\ntest result: ok. 1 passed; 0 failed\n'
FAKE
chmod +x "$tmp/fake-cargo"

run_gate() {
  env -u JCODE_HOME -u JCODE_SKIP_AUTH_GATE HOME="$tmp/home" TMPDIR="$tmp" \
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

if run_gate FAKE_WRITE_REAL_AUTH=1 >"$tmp/leak.out" 2>&1; then
  cat "$tmp/leak.out"
  echo "FAIL: gate passed although a test wrote the real ~/.jcode/auth.json" >&2
  exit 1
fi
grep -q 'a test wrote to your real ~/.jcode auth' "$tmp/leak.out" || {
  cat "$tmp/leak.out"
  echo "FAIL: gate did not name the real-auth write" >&2
  exit 1
}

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

echo "ok: auth gate and dev_cargo tests isolate JCODE_HOME; real ~/.jcode auth writes fail the gate"
