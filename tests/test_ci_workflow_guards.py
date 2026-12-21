# Purpose: Check CI command routing, failure propagation, and release workflow contracts.
# Invariants: Exercise failure paths with temporary tools and retain independent checks for release gates.
# Outbound module/file tree:
# tests/test_ci_workflow_guards.py
# ├── .github/scripts/ci_unix.sh
# ├── .github/scripts/ci_windows.ps1
# ├── .github/workflows/ci.yml
# ├── .github/workflows/preview.yml
# ├── .github/workflows/publish-typescript-sdk.yml
# ├── external: bash [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: re [test]
# ├── external: subprocess [test]
# ├── external: tempfile [test]
# ├── external: textwrap [test]
# └── external: unittest [test]
import os
from pathlib import Path
import re
import subprocess
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[1]
UNIX = ROOT / '.github/scripts/ci_unix.sh'
WINDOWS = ROOT / '.github/scripts/ci_windows.ps1'


class WorkflowGuardTests(unittest.TestCase):
    def test_platform_steps_dispatch_each_cohort_once(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        unix = re.findall(r'^        run: bash \.github/scripts/ci_unix\.sh (\S+) "\$\{\{ matrix.target \}\}"$',
                          workflow, re.MULTILINE)
        windows = re.findall(r'^        run: \./\.github/scripts/ci_windows\.ps1 (\S+)$',
                             workflow, re.MULTILINE)
        self.assertCountEqual(unix, re.findall(r'^  ([\w-]+)\)$', UNIX.read_text(), re.MULTILINE))
        self.assertCountEqual(windows, re.findall(r"^    '(\w+)' \{$", WINDOWS.read_text(), re.MULTILINE))

    def test_windows_filtered_cohort_targets_member_test_binaries(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        block = workflow.split('      - name: Run targeted Windows validation tests\n', 1)[1]
        block = block.split('      - name: Run Windows hotkey and power tests\n', 1)[0]
        self.assertIn('run: ./.github/scripts/ci_windows.ps1 targeted\n', block)
        block = WINDOWS.read_text().split("    'targeted' {\n", 1)[1].split('\n    }', 1)[0]
        invocation = re.search(r'-CargoArgs @\(([^\n]+)\)', block).group(1)
        for package in ('jcode', 'jcode-base', 'jcode-tui', 'jcode-app-core', 'jcode-transport'):
            self.assertIn(f"'-p', '{package}'", invocation)
        self.assertIn('only_a_final_sock_extension_is_special', block)
        self.assertIn('native_cases_1::auth_never_again_usage_limit_error_names_the_account', block)
        self.assertIn('hardlinks_preserve_edit_behavior_but_disable_restore', block)
        self.assertIn("'--lib', $testName, '--'", invocation)

    def test_npm_duplicate_upload_defers_only_exact_conflict_to_visibility_gate(self):
        workflow = (ROOT / '.github/workflows/publish-typescript-sdk.yml').read_text()
        block = workflow.split('      - name: Publish platform runtime packages\n', 1)[1]
        block = block.split('      - name: Wait for platform runtime registry visibility\n', 1)[0]
        script = textwrap.dedent(block.split('        run: |\n', 1)[1])
        script = script.replace('${{ steps.channel.outputs.tag }}', 'preview')
        for code, message, expected in (
                ('E409', 'Cannot publish over previously staged version "1.2.0-preview.49".', 0),
                ('E409', 'Unrelated conflict', 1),
                ('E404', 'Not authorized', 1)):
            with self.subTest(code=code, message=message), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                package = root / 'sdk/npm/runtime'
                package.mkdir(parents=True)
                (package / 'package.json').write_text(
                    '{"name":"@test/runtime","version":"1.2.0-preview.49"}')
                npm = root / 'npm'
                npm.write_text('#!/bin/sh\nif [ "$1" = view ]; then exit 1; fi\n'
                               'echo "npm error code $ERROR_CODE" >&2\n'
                               'echo "$ERROR_MESSAGE" >&2\nexit 1\n')
                npm.chmod(0o755)
                env = {**os.environ, 'PATH': f'{root}:{os.environ["PATH"]}',
                       'ERROR_CODE': code, 'ERROR_MESSAGE': message}
                result = subprocess.run(['/bin/bash', '-eu', '-c', script],
                                        cwd=root, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, expected, result.stdout + result.stderr)

    def test_sdk_waits_for_runtime_visibility_and_fails_closed(self):
        workflow = (ROOT / '.github/workflows/publish-typescript-sdk.yml').read_text()
        guard = workflow.split('      - name: Wait for platform runtime registry visibility\n', 1)[1]
        guard, publish = guard.split('      - name: Publish with npm provenance\n', 1)
        script = textwrap.dedent(guard.split('        run: |\n', 1)[1])
        self.assertIn('--prefer-online', script)
        for mode in ('retry', 'missing'):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                package = root / 'sdk/npm/runtime'
                package.mkdir(parents=True)
                (package / 'package.json').write_text(
                    '{"name":"@test/runtime","version":"1.2.0-preview.49"}')
                binaries = root / 'bin'
                binaries.mkdir()
                npm = binaries / 'npm'
                npm.write_text('#!/bin/sh\n'
                               'if [ "$VISIBILITY_MODE" = retry ] && [ -f "$MARKER" ]; then\n'
                               '  echo 1.2.0-preview.49\n  exit 0\nfi\n'
                               'touch "$MARKER"\nexit 1\n')
                npm.chmod(0o755)
                sleep = binaries / 'sleep'
                sleep.write_text('#!/bin/sh\nexit 0\n')
                sleep.chmod(0o755)
                env = {**os.environ, 'PATH': f'{binaries}:{os.environ["PATH"]}',
                       'VISIBILITY_MODE': mode, 'MARKER': str(root / 'attempted')}
                result = subprocess.run(['/bin/bash', '-eu', '-c', script],
                                        cwd=root, env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0 if mode == 'retry' else 1, result.stderr)
                self.assertIn('Waiting for registry visibility', result.stdout)
                if mode == 'missing':
                    self.assertIn('refusing to publish SDK', result.stderr)

    def test_preview_dispatches_standalone_trusted_npm_publisher(self):
        workflow = (ROOT / '.github/workflows/preview.yml').read_text()
        publish = workflow.split('\n  publish-sdk:\n', 1)[1].split('\n  announce:', 1)[0]
        self.assertIn('needs: publish', publish)
        self.assertIn('actions: write', publish)
        self.assertIn('gh workflow run publish-typescript-sdk.yml', publish)
        self.assertIn('--ref master', publish)
        self.assertIn('jcode_release_tag=$JCODE_BUILD_SEMVER', publish)
        self.assertNotIn('uses: ./.github/workflows/publish-typescript-sdk.yml', publish)

    def test_hosted_justrust_step_conditions_use_a_boolean_env_flag(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        self.assertNotRegex(workflow, r'(?m)^\s+if: .*secrets\.')
        self.assertIn("JCODE_CI_HAS_JUSTRUST: ${{ secrets.JUSTRUST_API_KEY != '' }}", workflow)
        # One hosted client install in quality and one in linux-release.
        self.assertEqual(workflow.count("if: ${{ env.JCODE_CI_HAS_JUSTRUST == 'true' }}"), 2)
        self.assertIn("if: ${{ runner.os == 'Linux' && env.JCODE_CI_HAS_JUSTRUST == 'true' }}", workflow)
        self.assertIn("if: ${{ runner.os == 'macOS' || env.JCODE_CI_HAS_JUSTRUST != 'true' }}", workflow)
        self.assertIn("if: runner.os == 'Linux' && env.JCODE_CI_HAS_JUSTRUST != 'true'", workflow)
        linux = workflow.split('\n  linux-release:\n', 1)[1].split('\n  build:\n', 1)[0]
        self.assertIn('runs-on: ubuntu-latest', linux)
        self.assertIn("if: ${{ env.JCODE_CI_HAS_JUSTRUST == 'true' }}", linux)
        self.assertIn("if: ${{ env.JCODE_CI_HAS_JUSTRUST != 'true' }}", linux)
        self.assertIn('bash scripts/justrust_ci_run.sh build --locked --release --target x86_64-unknown-linux-gnu', linux)
        self.assertNotIn('continue-on-error:', linux)
        self.assertNotIn('needs:', linux)
        self.assertNotIn('if:', linux.split('    steps:', 1)[0])
        self.assertNotIn('if:', linux.split('- name: Build Linux release', 1)[1])

    def test_macos_tests_run_on_native_runner_even_without_hosted_credentials(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        build = workflow.split('\n  build:\n', 1)[1].split('\n  windows-build-test:', 1)[0]
        self.assertIn('runs-on: ${{ matrix.os }}', build)
        self.assertNotIn('needs:', build)
        self.assertIn("JUSTRUST_CI_DISABLE: ${{ matrix.os == 'macos-latest' && '1' || '0' }}", build)
        for cohort in ('Compile library and binary tests', 'Check shared hosted agent and reverse-worker isolation',
                       'Run non-interactive stdin tests', 'Run provider matrix tests', 'Run e2e tests'):
            self.assertIn(f'- name: {cohort}', build)

    def test_exact_source_ci_can_be_manually_retried_after_bot_push(self):
        workflows = ROOT / '.github/workflows'
        workflow = (workflows / 'ci.yml').read_text()
        triggers = workflow.split('\non:\n', 1)[1].split('\npermissions:', 1)[0]
        self.assertIn('\n  workflow_dispatch:\n', triggers)
        self.assertIn('\n  push:\n    branches: [main, master]', triggers)
        self.assertIn('\n  pull_request:\n    branches: [main, master]', triggers)
        self.assertNotIn('inputs:', triggers)
        self.assertNotRegex(workflow, r'(?m)^ +ref:')
        self.assertFalse((workflows / 'ci-nightly.yml').exists())
        for path in workflows.glob('*.yml'):
            with self.subTest(path=path.name):
                self.assertNotIn('remote_release.py request-ci', path.read_text())

    def test_specialized_validation_is_manual_only(self):
        # model-routing-proof keeps the fork's pull_request and push triggers.
        for name in ('cloud-acceptance', 'session-formal-verification',
                     'freebsd-smoke', 'release-recovery', 'windows-companion', 'windows-onboarding',
                     'windows-secret-acl', 'windows-transport'):
            with self.subTest(name=name):
                workflow = (ROOT / f'.github/workflows/{name}.yml').read_text()
                triggers = workflow.split('\non:\n', 1)[1].split('\npermissions:', 1)[0]
                self.assertEqual(re.findall(r'^  (\w+):', triggers, re.M), ['workflow_dispatch'])
                if name == 'freebsd-smoke':
                    self.assertIn('      release:', triggers)

    def test_ci_builds_and_tests_cannot_silently_refresh_the_lockfile(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        command = re.compile(r'(?:cargo|"\$(?:CARGO_BIN|cargo_bin)"|"\$\(rustup which cargo\)"|scripts/justrust_ci_run\.sh|justrust) '
                             r'(?:build|check|test|clippy)\b')
        checked = 0
        actions = set()
        for line in (workflow + UNIX.read_text() + WINDOWS.read_text()).splitlines():
            if line.lstrip().startswith('#') or not command.search(line):
                continue
            with self.subTest(command=line.strip()):
                self.assertIn('--locked', line)
                checked += 1
                actions.add(command.search(line).group().split()[-1])
        self.assertGreaterEqual(checked, 15)
        self.assertEqual(actions, {'build', 'test', 'check', 'clippy'})
        self.assertIn('git diff --exit-code -- Cargo.lock', workflow)

    def test_arm64_release_graph_is_a_mandatory_native_windows_check(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        arm64 = workflow.split('  windows-arm64-check:\n', 1)[1].split(
            '\n  windows-cross-check:', 1)[0]
        self.assertIn('runs-on: windows-latest', arm64)
        self.assertIn('arch: amd64_arm64', arm64)
        self.assertIn('targets: aarch64-pc-windows-msvc', arm64)
        self.assertIn('JUSTRUST_TOOLCHAIN: system', arm64)
        self.assertIn('JUSTRUST_DISABLE: "1"', arm64)
        self.assertIn('& justrust check --local --locked -p jcode --bins '
                      '--target aarch64-pc-windows-msvc '
                      '--no-default-features --features pdf', arm64)
        self.assertIn('if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }', arm64)
        self.assertNotIn('continue-on-error:', arm64)
        self.assertNotIn('if:', arm64)

    def test_quality_gates_report_failures_without_weakening_them(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        quality = workflow.split('  quality:\n', 1)[1].split('\n  release-automation:', 1)[0]
        steps = re.split(r'^      - name: ', quality, flags=re.MULTILINE)[1:]
        self.assertGreaterEqual(len(steps), 15)
        for step in steps:
            name = step.splitlines()[0]
            with self.subTest(step=name):
                # The initial module-resolution check runs normally. Every
                # independent check after it must run after earlier failures,
                # stop on cancellation, and retain its failing exit status.
                if name not in ('Install hosted justrust client', 'Check module declarations resolve'):
                    self.assertIn('if: ${{ !cancelled() }}', step)
                self.assertNotRegex(step, r'\bcontinue-on-error:\s*true\b')
        self.assertNotIn('continue-on-error: true', quality)
        self.assertIn('justrust_ci_run.sh clippy --locked --all-targets --all-features -- -D warnings', quality)
        for script in ('check_code_size_budget.py', 'check_test_size_budget.py',
                       'check_panic_budget.py', 'check_swallowed_error_budget.py'):
            self.assertIn(f'run: python3 scripts/{script}\n', quality)

    def test_windows_build_test_keeps_release_and_installer_steps(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        windows = workflow.split('  windows-build-test:\n', 1)[1].split('\n  fmt:', 1)[0]
        for step in ('Build release binary', 'Run Windows e2e smoke tests', 'Run Windows lifecycle e2e tests',
                     'Verify built binary launches', 'Run Windows installer lifecycle tests',
                     'Verify installer using local artifact'):
            self.assertIn(f'- name: {step}', windows)

    def test_compiler_lookup_failure_is_not_masked_by_export(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        self.assertIn('      - name: Build\n', workflow)
        build = workflow.split('      - name: Build\n', 1)[1].split('      - name:', 1)[0]
        self.assertIn('run: bash .github/scripts/ci_unix.sh build "${{ matrix.target }}"', build)
        self.assertRegex(UNIX.read_text(), r'RUSTC=.*\n +export RUSTC\n +CARGO_BIN=')
        with tempfile.TemporaryDirectory() as temp:
            rustup = Path(temp) / 'rustup'
            rustup.write_text('#!/bin/sh\n[ "$2" = rustc ] && exit 17\nexit 18\n')
            rustup.chmod(0o755)
            env = {key: value for key, value in os.environ.items()
                   if not key.startswith('BASH_FUNC_') and key != 'BASH_ENV'}
            env['PATH'] = f'{temp}:{os.environ["PATH"]}'
            env['RUNNER_OS'] = 'macOS'
            result = subprocess.run(['/bin/bash', UNIX, 'build', 'aarch64-apple-darwin'],
                                    cwd=temp, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 17, result.stderr)


if __name__ == '__main__':
    unittest.main()
