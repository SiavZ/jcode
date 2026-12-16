#!/usr/bin/env bash
# Purpose: Update the dashboard in place. Running reload-capable windows detect the rename.
# Invariants: The binary is staged in the destination directory before rename and the onboarding link uses a relative target.
# Outbound module/file tree:
# scripts/update_serverless_dashboard.sh
# ├── crates/jcode-serverless-tui/Cargo.toml
# ├── external: install [build]
# └── external: justrust [build]
set -euo pipefail
cd "$(dirname "$0")/.."
justrust build --profile selfdev -p jcode-serverless-tui
bin_dir="${JCODE_DASHBOARD_BIN_DIR:-$HOME/.local/bin}"
mkdir -p -- "$bin_dir"
stage=$(mktemp "$bin_dir/.jcode-serverless-tui.XXXXXXXX")
trap 'rm -f -- "$stage"' EXIT
install -m 755 -- "${CARGO_TARGET_DIR:-target}/selfdev/jcode-serverless-tui" "$stage"
mv -fT -- "$stage" "$bin_dir/jcode-serverless-tui"
printf 'Updated %s/jcode-serverless-tui\n' "$bin_dir"
# The onboarding dashboard is the same binary selected by its launch name.
ln -sfnT -- jcode-serverless-tui "$bin_dir/jcode-onboarding-tui"
