# Purpose: Run one native Windows build, test, or installer verification step.
# Invariants: Keep locked builds, per-test timeouts, and installer checks against the local artifact.
# Outbound module/file tree:
# .github/scripts/ci_windows.ps1
# ├── .github/scripts/verify_windows_install.ps1
# ├── Cargo.toml
# ├── external: cargo [build]
# ├── external: sccache [build]
# ├── scripts/invoke_cargo_with_timeout.ps1
# ├── scripts/test_windows_launcher_install.ps1
# └── scripts/test_windows_setup_evaluation.ps1
param([Parameter(Mandatory)][string]$Step)

$ErrorActionPreference = 'Stop'
switch ($Step) {
    'build' {
        if (Get-Command sccache -ErrorAction SilentlyContinue) {
          sccache --start-server *> $null
          if ($LASTEXITCODE -eq 0) {
            $env:RUSTC_WRAPPER = 'sccache'
          }
        }

        & cargo build --locked --release --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE -ne 0) {
          throw 'Windows release build failed'
        }
    }
    'compile' {
        & cargo test --locked --target x86_64-pc-windows-msvc -p jcode -p jcode-base -p jcode-tui -p jcode-app-core -p jcode-transport --lib --bins --no-run
        if ($LASTEXITCODE -ne 0) {
          throw 'Windows library/binary test compilation failed'
        }
        & cargo test --locked --target x86_64-pc-windows-msvc -p jcode-env -p jcode-sys --lib
        if ($LASTEXITCODE -ne 0) { throw 'Windows environment/platform boundary tests failed' }
    }
    'targeted' {
        $tests = @(
          'command_candidates_adds_extension_on_windows',
          'command_exists_for_known_binary',
          'command_exists_absolute_path',
          'only_a_final_sock_extension_is_special',
          'cleanup_socket_pair_removes_main_and_debug_files',
          'is_process_running_reports_exited_children_as_stopped',
          'spawn_replacement_process_returns_without_waiting_for_child_exit',
          'build_shell_command_uses_cmd_and_executes_command',
          'pipe_name_is_stable_and_normalizes_case_and_separators',
          'pipe_name_falls_back_when_stem_is_empty',
          'busy_pipe_is_reported_as_a_live_socket_path',
          'stream_pair_round_trips_bytes',
          'split_stream_supports_concurrent_read_and_write',
          'auto_provider_noninteractive_skips_untrusted_external_auth_instead_of_blocking',
          'test_cancel_command_idle_reports_nothing_to_cancel',
          'test_menu_number_rejected_as_api_key',
          'test_command_palette_suppressed_while_api_key_prompt_pending',
          'test_ctrl_c_with_active_copy_selection_copies_instead_of_quitting',
          'test_ctrl_c_in_copy_mode_without_selection_still_falls_through',
          'windows_edit_and_rewind_preserve_a_protected_file_dacl',
          'hardlinks_preserve_edit_behavior_but_disable_restore'
        )

        foreach ($testName in $tests) {
          & ./scripts/invoke_cargo_with_timeout.ps1 `
            -Name "Windows targeted test: $testName" `
            -TimeoutSeconds 300 `
            -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode', '-p', 'jcode-base', '-p', 'jcode-tui', '-p', 'jcode-app-core', '-p', 'jcode-transport', '--lib', $testName, '--', '--nocapture')
        }
        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows Claude Code account limit regression' `
          -TimeoutSeconds 300 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-provider-claude-code-runtime', '--test', 'fake_cli', 'native_cases_1::auth_never_again_usage_limit_error_names_the_account', '--', '--exact', '--nocapture')
    }
    'hotkeys' {
        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows setup-hints tests' `
          -TimeoutSeconds 300 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-setup-hints', '--lib', '--', '--nocapture')

        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows power-inhibit tests' `
          -TimeoutSeconds 900 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-base', '--no-default-features', '--lib', 'power_inhibit::tests::windows_', '--', '--nocapture')
    }
    'search' {
        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows process memory telemetry tests' `
          -TimeoutSeconds 300 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-base', '--no-default-features', '--lib', 'process_memory::tests::', '--', '--nocapture')

        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows search cancellation tests' `
          -TimeoutSeconds 300 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-app-core', '--no-default-features', '--lib', 'tool::agentgrep::tests::search_cancellation_', '--', '--nocapture')

        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows adopted background cancellation tests' `
          -TimeoutSeconds 300 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-base', '--no-default-features', '--lib', 'background::tests::adopted_task_', '--', '--nocapture')
    }
    'backup' {
        # `platform_support.rs` is `#[cfg(windows)]`, so its sweep regression can
        # only execute on a Windows runner. Without this step the test is
        # compiled on Windows but never run, which is the same
        # looks-green-but-never-ran shape the secret-input cohort above calls out.
        & ./scripts/invoke_cargo_with_timeout.ps1 `
          -Name 'Windows launcher backup sweep test' `
          -TimeoutSeconds 300 `
          -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '-p', 'jcode-build-support', '--lib', 'sweep_removes_only_old_launcher_backups', '--', '--nocapture')
    }
    'smoke' {
        $tests = @(
          'provider_behavior::test_socket_model_cycle_supported_models',
          'provider_behavior::test_model_switch_resets_provider_session'
        )

        foreach ($testName in $tests) {
          & ./scripts/invoke_cargo_with_timeout.ps1 `
            -Name "Windows e2e smoke test: $testName" `
            -TimeoutSeconds 420 `
            -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '--test', 'e2e', $testName, '--', '--exact', '--nocapture')
        }
    }
    'lifecycle' {
        New-Item -ItemType Directory -Force -Path $env:JCODE_E2E_ARTIFACT_DIR | Out-Null
        $tests = @(
          'windows_lifecycle::windows_binary_server_accepts_clients_and_debug_cli',
          'windows_lifecycle::windows_binary_server_rebinds_named_pipe_after_exit'
        )
        foreach ($testName in $tests) {
          & ./scripts/invoke_cargo_with_timeout.ps1 `
            -Name "Windows lifecycle e2e test: $testName" `
            -TimeoutSeconds 420 `
            -CargoArgs @('test', '--locked', '--target', 'x86_64-pc-windows-msvc', '--test', 'e2e', $testName, '--', '--exact', '--nocapture')
        }
    }
    'launch' {
        & "target/x86_64-pc-windows-msvc/release/jcode.exe" --version
        if ($LASTEXITCODE -ne 0) {
          throw 'Built Windows binary failed to run --version'
        }
    }
    'installer' {
        & ./scripts/test_windows_launcher_install.ps1
        & ./scripts/test_windows_setup_evaluation.ps1
    }
    'verify' {
        $cargoVersion = Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
        if (-not $cargoVersion) {
          throw 'Could not determine Cargo.toml version'
        }

        # CI builds are development builds. Build metadata independently derives
        # this identity from the root package version and appends `-dev`.
        $version = 'v' + $cargoVersion.Matches[0].Groups[1].Value + '-dev'
        & ./.github/scripts/verify_windows_install.ps1 `
          -ArtifactExePath 'target/x86_64-pc-windows-msvc/release/jcode.exe' `
          -Version $version
    }
    default { throw "Unknown Windows CI step: $Step" }
}
