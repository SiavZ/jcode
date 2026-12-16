# Purpose: Run Cargo with a deadline and reject test filters with no passing tests.
# Invariants: Timeouts and nonzero exits fail the step. One passing summary suffices across multiple test binaries.
# Outbound module/file tree:
# scripts/invoke_cargo_with_timeout.ps1
# ├── external: cargo [build]
# └── external: taskkill.exe [build]
# Inbound consuming file tree:
# scripts/invoke_cargo_with_timeout.ps1
# └── .github/scripts/ci_windows.ps1
param(
    [Parameter(Mandatory=$true)]
    [ValidateNotNullOrEmpty()]
    [string]$Name,

    [Parameter(Mandatory=$true)]
    [ValidateNotNullOrEmpty()]
    [string[]]$CargoArgs,

    [ValidateRange(1, 86400)]
    [int]$TimeoutSeconds = 300
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Stop-ProcessTree {
    param(
        [Parameter(Mandatory=$true)]
        [System.Diagnostics.Process]$Process
    )

    if ($Process.HasExited) {
        return
    }

    $taskkill = Get-Command taskkill.exe -ErrorAction SilentlyContinue
    if ($taskkill) {
        & $taskkill.Source /PID $Process.Id /T /F | ForEach-Object { Write-Host $_ }
        return
    }

    Stop-Process -Id $Process.Id -Force -ErrorAction SilentlyContinue
}

$timeoutMilliseconds = $TimeoutSeconds * 1000
$stdout = [IO.Path]::GetTempFileName()

Write-Host "::group::$Name"
try {
    Write-Host "cargo $($CargoArgs -join ' ')"
    $process = Start-Process -FilePath 'cargo' -ArgumentList $CargoArgs -NoNewWindow -PassThru -RedirectStandardOutput $stdout

    if (-not $process.WaitForExit($timeoutMilliseconds)) {
        Stop-ProcessTree -Process $process
        throw "$Name timed out after $TimeoutSeconds seconds"
    }

    $process.WaitForExit()
    $exitCode = $process.ExitCode
    if ($exitCode -ne 0) {
        throw "$Name failed with exit code $exitCode"
    }
    # A multi-package filter may legitimately match only one test binary.
    if ($CargoArgs[0] -eq 'test' -and
        -not (Select-String -LiteralPath $stdout -Quiet -Pattern '^test result: ok\. [1-9][0-9]* passed;')) {
        throw "$Name matched zero passing tests"
    }
} finally {
    Get-Content -LiteralPath $stdout | ForEach-Object { Write-Host $_ }
    Remove-Item -LiteralPath $stdout -Force
    Write-Host '::endgroup::'
}
