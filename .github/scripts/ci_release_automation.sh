#!/usr/bin/env bash
# Purpose: Run the release automation tests of the CI workflow and check the release shell syntax.
# Invariants: The first failing test fails the step.
# Outbound module/file tree:
# .github/scripts/ci_release_automation.sh
# ├── external: bash [build]
# ├── external: python3 [build]
# ├── scripts/build_linux_compat.sh
# ├── scripts/generate_release_notes.sh
# ├── scripts/install_justrust_ci.sh
# ├── scripts/quick-release.sh
# ├── scripts/test_generate_release_notes.py
# ├── scripts/test_preview_release.py
# ├── scripts/test_quick_release.py
# ├── scripts/test_reconcile_preview_release.py
# ├── scripts/test_refresh_selfdev_discord.py
# ├── scripts/test_safety_budgets.py
# ├── scripts/test_selfdev_release_highlights.py
# ├── tests/test_bash_platform_guards.py
# ├── tests/test_ci_workflow_guards.py
# ├── tests/test_install_justrust_ci.py
# ├── tests/test_install_justrust_hosted_ci.py
# ├── tests/test_justrust_ci_run.py
# ├── tests/test_package_preview_linux_hosted.py
# ├── tests/test_preview_linux_hosted.py
# ├── tests/test_public_release_builds.py
# ├── tests/test_publish_linux_release_direct.py
# ├── tests/test_release_ci.py
# ├── tests/test_selfdev_linux_workflow.py
# ├── tests/test_verify_public_release.py
# └── tests/test_watch_release_run.py
set -e

python3 tests/test_ci_workflow_guards.py
python3 tests/test_install_justrust_ci.py
python3 tests/test_install_justrust_hosted_ci.py
python3 tests/test_justrust_ci_run.py
python3 tests/test_publish_linux_release_direct.py
python3 tests/test_public_release_builds.py
python3 tests/test_release_ci.py
python3 scripts/test_safety_budgets.py
python3 tests/test_bash_platform_guards.py
python3 scripts/test_quick_release.py
python3 scripts/test_preview_release.py
python3 tests/test_selfdev_linux_workflow.py
python3 scripts/test_generate_release_notes.py
python3 scripts/test_selfdev_release_highlights.py
python3 scripts/test_refresh_selfdev_discord.py
python3 scripts/test_reconcile_preview_release.py
python3 tests/test_preview_linux_hosted.py
python3 tests/test_package_preview_linux_hosted.py
python3 tests/test_verify_public_release.py
python3 tests/test_watch_release_run.py
bash -n scripts/install_justrust_ci.sh scripts/build_linux_compat.sh scripts/quick-release.sh scripts/generate_release_notes.sh
