#!/usr/bin/env bash
# Purpose: Forward the legacy TUI test entry point to cloud acceptance.
# Invariants: JCODE_BIN is mandatory and extra arguments follow the TUI layer selection.
# Outbound module/file tree:
# scripts/test_cloud_move_tui_e2e.sh
# ├── external: python3 [test]
# └── scripts/test_cloud_acceptance.py
# Compatibility entry point. The maintained real-SSH TUI acceptance matrix is
# shared with the full CLI/agent/credential gate, including isolated artifacts.
set -euo pipefail
: "${JCODE_BIN:?Set JCODE_BIN to the jcode binary under test}"
exec python3 "$(dirname "$0")/test_cloud_acceptance.py" \
  --binary "$JCODE_BIN" --layers tui "$@"
