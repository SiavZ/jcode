#!/usr/bin/env bash
# Purpose: Render one PNG per release "Visual & UI" bullet from real TUI frames.
# Invariants: Only RELEASE_SHOT records reach the compositor and the optional prefix applies to PNG names.
# Outbound module/file tree:
# scripts/render_release_screenshots.sh
# ├── crates/jcode-compose/Cargo.toml
# ├── crates/jcode-tui/src/tui/ui_tests/release_screenshots.rs
# └── external: cargo [build]
# Usage: scripts/render_release_screenshots.sh <out-dir> [version-prefix]
set -euo pipefail
out="${1:?out dir}"; prefix="${2:-}"
mkdir -p "$out"
root="$(cd "$(dirname "$0")/.." && pwd)"
cargo test -p jcode-tui --lib release_screenshots -- --ignored --nocapture 2>&1 \
  | grep '^RELEASE_SHOT ' | while read -r _ name json; do
      printf '%s' "$json" > "$out/$name.json"
      cargo run --quiet --locked --manifest-path "$root/crates/jcode-compose/Cargo.toml" -- --cells "$out/$name.json" \
        --output "$out/${prefix}${name}.png"
      rm "$out/$name.json"
      echo "$out/${prefix}${name}.png"
    done
