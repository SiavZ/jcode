# Purpose: Dispatch a Linux snapshot of the opted-in master commit through GitHub CLI.
# Invariants: Recheck the local branch and commit after confirming the remote tip and pass notes as a single argument.
# Outbound module/file tree:
# crates/jcode-build-support/src/linux_prerelease.sh
# ├── .github/workflows/selfdev-snapshot.yml
# ├── external: gh [runtime]
# ├── external: git [runtime]
# ├── external: python3 [runtime]
# └── scripts/monitor_selfdev_release.py
# Inbound consuming file tree:
# crates/jcode-build-support/src/linux_prerelease.sh
# └── crates/jcode-build-support/src/linux_prerelease.rs
# Publish the pushed commit, never the developer's checkout or local binary.
set -eu
sha=$1
eligible() {
    [ "$(git config --bool jcode.linuxPrerelease)" = true ] &&
    [ "$(git symbolic-ref -q HEAD)" = refs/heads/master ] &&
    [ "$(git rev-parse HEAD)" = "$sha" ]
}
eligible || exit 0
remote=$(gh api --hostname github.com repos/1jehuang/jcode/git/ref/heads/master --jq .object.sha)
[ "$remote" = "$sha" ] || { echo 'Snapshot skipped: commit is not the pushed master tip.' >&2; exit 0; }
eligible || exit 0
notes=${2-}
set -- gh workflow run selfdev-snapshot.yml --repo 1jehuang/jcode --ref master -f "sha=$sha"
if [ -n "$notes" ]; then set -- "$@" -f "release_notes=$notes"; fi
# Use the monitor embedded in the running binary, not a local working-tree script.
if [ -n "${JCODE_EMBEDDED_RELEASE_MONITOR:-}" ]; then
    exec python3 -c "$JCODE_EMBEDDED_RELEASE_MONITOR" "$sha" "$@"
fi
exec "$@"
