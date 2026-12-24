# Purpose: Prepare a warm release binary and package it for the release draft.
# Invariants: A binary is packaged only for the version and parent commit it was prepared for.
# Outbound module/file tree:
# scripts/lib/quick_release_fast.sh
# ├── external: cargo [runtime]
# ├── external: git [runtime]
# ├── external: sha256sum [runtime]
# ├── external: strip [runtime]
# ├── external: tar [runtime]
# └── scripts/dev_cargo.sh
# shellcheck shell=bash
# The fast local release modes of scripts/quick-release.sh: prepare a warm binary
# before the version bump, then validate and package it. Sourced by that script and
# reads its MODE, VERSION, VERSION_NUM, DIST, elapsed and sign_macos_binary.

prepare_fast_linux() {
    echo "▸ Refreshing the warm selfdev Linux build before the version bump..."
    JCODE_REMOTE_CARGO=0 scripts/dev_cargo.sh build --profile selfdev -p jcode --bin jcode
    source_bin="target/selfdev/jcode"
    [[ -x "$source_bin" ]] || { echo "Error: selfdev binary not found: $source_bin" >&2; exit 1; }
    prepared_marker="target/selfdev/fast-release-prepared"
    {
        printf 'version=%s\n' "$VERSION_NUM"
        printf 'commit=%s\n' "$(git rev-parse HEAD)"
        printf 'binary_sha256=%s\n' "$(sha256sum "$source_bin" | cut -d' ' -f1)"
    } > "$prepared_marker"
    echo ""
    echo "=== Fast release prepared in $(elapsed)s ==="
    echo "  ✅ Warm selfdev binary recorded for $VERSION at $(git rev-parse --short HEAD)"
    echo "  Next: commit only Cargo.toml, Cargo.lock, and changelog release metadata, then run --fast-local."
    exit 0
}

prepare_fast_macos() {
    echo "▸ Refreshing the macOS arm64 build before the version bump..."
    JCODE_RELEASE_BUILD=1 JCODE_BUILD_SEMVER="$VERSION_NUM" \
        CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}" \
        cargo build --release --target aarch64-apple-darwin --bin jcode
    source_bin="target/aarch64-apple-darwin/release/jcode"
    [[ -x "$source_bin" ]] || { echo "Error: macOS binary not found: $source_bin" >&2; exit 1; }
    file "$source_bin" | grep -q 'Mach-O 64-bit' || { echo "Error: bad macOS binary" >&2; exit 1; }
    prepared_marker="target/aarch64-apple-darwin/release/fast-macos-release-prepared"
    {
        printf 'version=%s\n' "$VERSION_NUM"
        printf 'commit=%s\n' "$(git rev-parse HEAD)"
        printf 'binary_sha256=%s\n' "$(sha256sum "$source_bin" | cut -d' ' -f1)"
    } > "$prepared_marker"
    echo ""
    echo "=== Fast macOS release prepared in $(elapsed)s ==="
    echo "  ✅ macOS arm64 binary recorded for $VERSION at $(git rev-parse --short HEAD)"
    echo "  Next: commit only Cargo.toml, Cargo.lock, and changelog release metadata, then run --fast-macos-local."
    exit 0
}

package_fast_linux() {
    echo "▸ Validating the prepared selfdev Linux build..."
    build_start=$(date +%s)
    source_bin="target/selfdev/jcode"
    [[ -x "$source_bin" ]] || { echo "Error: selfdev binary not found: $source_bin" >&2; exit 1; }
    prepared_marker="target/selfdev/fast-release-prepared"
    [[ -f "$prepared_marker" ]] || {
        echo "Error: fast release was not prepared. Run scripts/quick-release.sh --prepare-fast $VERSION before the release metadata commit." >&2
        exit 1
    }
    prepared_version="$(sed -n 's/^version=//p' "$prepared_marker")"
    prepared_commit="$(sed -n 's/^commit=//p' "$prepared_marker")"
    prepared_sha256="$(sed -n 's/^binary_sha256=//p' "$prepared_marker")"
    [[ "$prepared_version" == "$VERSION_NUM" ]] || {
        echo "Error: prepared version $prepared_version does not match $VERSION_NUM." >&2
        exit 1
    }
    release_parent="$(git rev-parse HEAD^)"
    [[ "$prepared_commit" == "$release_parent" ]] || {
        echo "Error: prepared binary commit $prepared_commit is not the parent of release commit $(git rev-parse HEAD)." >&2
        exit 1
    }
    actual_sha256="$(sha256sum "$source_bin" | cut -d' ' -f1)"
    [[ "$prepared_sha256" == "$actual_sha256" ]] || {
        echo "Error: target/selfdev/jcode changed after fast-release preparation." >&2
        exit 1
    }
    unexpected_release_files="$(git diff-tree --no-commit-id --name-only -r HEAD | grep -Ev '^(Cargo\.toml|Cargo\.lock|changelog/)' || true)"
    [[ -z "$unexpected_release_files" ]] || {
        echo "Error: the release metadata commit contains code or unsupported files:" >&2
        printf '%s\n' "$unexpected_release_files" >&2
        exit 1
    }

    cp "$source_bin" "$DIST/jcode-linux-x86_64.bin"
    strip --strip-unneeded "$DIST/jcode-linux-x86_64.bin"
    chmod +x "$DIST/jcode-linux-x86_64.bin"
    cat > "$DIST/jcode-linux-x86_64" <<WRAPPER
#!/usr/bin/env sh
set -eu
export JCODE_RUNTIME_RELEASE_SEMVER="$VERSION_NUM"
export JCODE_RUNTIME_RELEASE_GIT_HASH="$(git rev-parse --short HEAD)"
export JCODE_RUNTIME_RELEASE_GIT_DATE="$(git log -1 --format=%ci)"
export JCODE_RUNTIME_RELEASE_GIT_TAG="$VERSION"
self=\$0
# The launcher and channel entries are symlinks to this wrapper; resolve them
# so the payload is found next to the real file, not next to the symlink.
while [ -L "\$self" ]; do
    link=\$(readlink -- "\$self")
    case \$link in
        /*) self=\$link ;;
        *) self=\$(dirname -- "\$self")/\$link ;;
    esac
done
self_dir=\$(CDPATH= cd -- "\$(dirname -- "\$self")" && pwd)
exec "\$self_dir/jcode-linux-x86_64.bin" "\$@"
WRAPPER
    chmod +x "$DIST/jcode-linux-x86_64"
    file "$DIST/jcode-linux-x86_64.bin" | grep -q 'ELF 64-bit' || { echo "Error: bad Linux binary" >&2; exit 1; }
    version_output="$("$DIST/jcode-linux-x86_64" --version)"
    printf '%s\n' "$version_output" | grep -Fq "v$VERSION_NUM" || {
        echo "Error: fast binary reports the wrong version: $version_output" >&2
        exit 1
    }
    (cd "$DIST" && tar -cf - jcode-linux-x86_64 jcode-linux-x86_64.bin | gzip -1 > jcode-linux-x86_64.tar.gz)
    (cd "$DIST" && sha256sum jcode-linux-x86_64.tar.gz > SHA256SUMS)
    echo "  ✅ Linux artifact ready ($(( $(date +%s) - build_start ))s validation/package, $(du -h "$DIST/jcode-linux-x86_64.tar.gz" | cut -f1))"
}

package_fast_macos() {
    echo "▸ Validating the prepared macOS arm64 build..."
    source_bin="target/aarch64-apple-darwin/release/jcode"
    prepared_marker="target/aarch64-apple-darwin/release/fast-macos-release-prepared"
    [[ -x "$source_bin" ]] || { echo "Error: macOS binary not found: $source_bin" >&2; exit 1; }
    [[ -f "$prepared_marker" ]] || {
        echo "Error: fast macOS release was not prepared. Run scripts/quick-release.sh --prepare-fast-macos $VERSION before the release metadata commit." >&2
        exit 1
    }
    prepared_version="$(sed -n 's/^version=//p' "$prepared_marker")"
    prepared_commit="$(sed -n 's/^commit=//p' "$prepared_marker")"
    prepared_sha256="$(sed -n 's/^binary_sha256=//p' "$prepared_marker")"
    [[ "$prepared_version" == "$VERSION_NUM" ]] || { echo "Error: prepared version $prepared_version does not match $VERSION_NUM." >&2; exit 1; }
    [[ "$prepared_commit" == "$(git rev-parse HEAD^)" ]] || { echo "Error: prepared macOS binary commit is not the parent of the release commit." >&2; exit 1; }
    [[ "$prepared_sha256" == "$(sha256sum "$source_bin" | cut -d' ' -f1)" ]] || { echo "Error: prepared macOS binary changed after preparation." >&2; exit 1; }
    unexpected_release_files="$(git diff-tree --no-commit-id --name-only -r HEAD | grep -Ev '^(Cargo\.toml|Cargo\.lock|changelog/)' || true)"
    [[ -z "$unexpected_release_files" ]] || {
        echo "Error: the release metadata commit contains code or unsupported files:" >&2
        printf '%s\n' "$unexpected_release_files" >&2
        exit 1
    }
    cp "$source_bin" "$DIST/jcode-macos-aarch64"
    chmod +x "$DIST/jcode-macos-aarch64"
    file "$DIST/jcode-macos-aarch64" | grep -q 'Mach-O 64-bit' || { echo "Error: bad macOS binary" >&2; exit 1; }
    sign_macos_binary "$DIST/jcode-macos-aarch64"
    (cd "$DIST" && tar czf jcode-macos-aarch64.tar.gz jcode-macos-aarch64)
    (cd "$DIST" && sha256sum jcode-macos-aarch64.tar.gz > SHA256SUMS)
}
