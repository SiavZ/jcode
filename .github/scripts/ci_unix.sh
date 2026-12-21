#!/usr/bin/env bash
# Purpose: Run a named Linux or macOS build or test step for the selected Rust target.
# Invariants: Propagate command and pipeline failures and retain per-cohort timeouts.
# Outbound module/file tree:
# .github/scripts/ci_unix.sh
# ├── .github/scripts/run_with_timeout.py
# ├── external: cargo [build]
# ├── external: curl [build]
# ├── external: python3 [build]
# ├── external: rustup [build]
# └── scripts/justrust_ci_run.sh
set -eo pipefail

target=${2:?missing matrix target}
case "$1" in
  build)
    mkdir -p .cargo
    if [ "$RUNNER_OS" = "Linux" ] && [ -z "${JCODE_API_KEY:-}" ]; then
      cat > .cargo/config.toml << 'EOF'
[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "link-arg=-fuse-ld=mold"]
EOF
    fi
    # Using sccache only for this build made the later test compile reject its metadata (E0514).
    RUSTC="$(rustup which rustc)"
    export RUSTC
    CARGO_BIN="$(rustup which cargo)"
    if [ -n "${JCODE_API_KEY:-}" ] && command -v justrust >/dev/null 2>&1; then
      bash scripts/justrust_ci_run.sh build --locked --release --target "$target"
    else
      "$CARGO_BIN" build --locked --release --target "$target"
    fi
    ;;
  compile)
    python3 .github/scripts/run_with_timeout.py 900 \
      bash scripts/justrust_ci_run.sh test --locked --target "$target" --lib --bins --no-run
    python3 .github/scripts/run_with_timeout.py 300 \
      bash scripts/justrust_ci_run.sh test --locked --target "$target" -p jcode-env -p jcode-sys --lib
    ;;
  retention)
    # Allow a cold app-core test harness build on hosted runners.
    python3 .github/scripts/run_with_timeout.py 600 \
      bash scripts/justrust_ci_run.sh test --locked --target "$target" \
      -p jcode-app-core --lib retention_readiness -- --nocapture
    ;;
  serverless)
    # Shared hosted agent and reverse-worker isolation (Linux only in ci.yml).
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-app-core --lib serverless
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-base --lib -- serverless_external_store serverless_wait_ignores_foreign_progress
    ;;
  secret-input)
    # Run masking tests on real PTYs, including cold macOS builds.
    python3 .github/scripts/run_with_timeout.py 600 \
      bash scripts/justrust_ci_run.sh test --locked --target "$target" \
      -p jcode-terminal-prompt --lib secret::pty_tests -- --nocapture
    ;;
  claude-refresh)
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-base --lib auth::claude::replacement_tests -- --test-threads=1
    ;;
  browser)
    cargo test --locked --target "$target" -p jcode-base --lib browser_session -- --nocapture
    cargo test --locked --target "$target" -p jcode-app-core --lib -- browser_session browser_tests::macos_bridge_ --nocapture
    ;;
  history)
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-base --lib file_history -- --test-threads=1
    ;;
  acl)
    # Only macOS exercises ACL preservation through edit and rewind.
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-base --lib macos_edit_and_rewind_preserve_the_file_acl -- --nocapture
    ;;
  discovery)
    # Discover future models and verify refresh in long-lived sessions.
    set -euo pipefail
    cargo_bin="$(rustup which cargo)"
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-provider-grok-build-runtime --lib
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-provider-openrouter-runtime --lib
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-provider-gemini-runtime --lib developer_catalog
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-provider-copilot-runtime -p jcode-provider-cursor-runtime -p jcode-provider-antigravity-runtime --lib
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-provider-claude-code-runtime --test fake_cli model_catalog_ -- --test-threads=1
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-provider-bedrock --features aws-sdk --lib
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-base --lib catalog_refresh_reaches_every_runtime_slot_and_compatible_profile
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-base --lib forced_catalog_refresh_bypasses_freshness_and_throttle_but_not_in_flight
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-app-core --lib model_prefetch
    python3 .github/scripts/run_with_timeout.py 600 "$cargo_bin" test --locked --target "$target" -p jcode-app-core --lib periodic_model_refresh
    ;;
  embedding)
    # Fetch the actual model so a missing fixture cannot silently skip the stability check.
    set -euo pipefail
    model_dir="$HOME/.jcode/models/all-MiniLM-L6-v2"
    mkdir -p "$model_dir"
    base="https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/resolve/main"
    curl -sSfL --retry 3 -o "$model_dir/model.onnx" "$base/onnx/model.onnx"
    curl -sSfL --retry 3 -o "$model_dir/tokenizer.json" "$base/tokenizer.json"
    test -s "$model_dir/model.onnx"
    test -s "$model_dir/tokenizer.json"
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-embedding --lib -- --nocapture \
      | tee /tmp/embedding-cohort.log
    grep -q "minilm_embedding_is_numerically_stable_across_inference_engines ... ok" \
      /tmp/embedding-cohort.log
    # The harness also reports "ok" when this test skips a missing model.
    if grep -q "skip: MiniLM model not present" /tmp/embedding-cohort.log; then
      echo "::error::embedding cohort skipped despite fetching the model"
      exit 1
    fi
    ;;
  stdin)
    # Non-interactive commands must see EOF without waiting for input.
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-app-core --lib stdin -- --nocapture
    ;;
  tui)
    # Tests share process-global state. Run serially with truecolor for RGB palette checks (#592).
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" \
      -p jcode-tui --lib -- --test-threads=1 \
      --skip test_prompt_entry_shimmer_color_moves_across_positions \
      --skip right_fact_stack_uses_neutral_gray_except_for_context_usage
    ;;
  integration)
    # Keep integration compilation outside the execution timeout.
    python3 .github/scripts/run_with_timeout.py 900 \
      "$(rustup which cargo)" test --locked --target "$target" \
      --test provider_matrix --test e2e --no-run
    ;;
  provider-matrix)
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" --test provider_matrix
    ;;
  e2e)
    python3 .github/scripts/run_with_timeout.py 600 \
      "$(rustup which cargo)" test --locked --target "$target" --test e2e
    ;;
  *) echo "Unknown Unix CI step: $1" >&2; exit 2 ;;
esac
