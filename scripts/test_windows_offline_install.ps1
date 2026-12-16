# Purpose: Exercise the installer with executable fixtures, disposable profiles and no network or user PATH writes.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N'))
$original = @{}
foreach ($key in @('LOCALAPPDATA', 'USERPROFILE', 'TEMP', 'JCODE_HOME', 'JCODE_INSTALL_PS1_IMPORT_ONLY',
                   'JCODE_SKIP_SERVER_RELOAD', 'JCODE_INSTALL_SKIP_BINARY_VALIDATION', 'CARGO_BUILD_RUSTC_WRAPPER',
                   'JCODE_RELEASE_BUILD', 'JCODE_BUILD_SEMVER')) {
    $original[$key] = [Environment]::GetEnvironmentVariable($key)
}

function Assert-Installed($Expected, $Artifact) {
    $hash = (Get-FileHash -LiteralPath $Artifact).Hash
    $paths = @((Join-Path $InstallDir 'jcode.exe'), (Join-Path $builds "versions/$Expected/jcode.exe"))
    foreach ($channel in @('stable', 'current', 'shared-server')) {
        $paths += Join-Path $builds "$channel/jcode.exe"
        if ((Get-Content -LiteralPath (Join-Path $builds "$channel-version") -Raw).Trim() -ne $Expected) {
            throw "Incorrect $channel marker"
        }
    }
    foreach ($path in $paths) {
        if ((Get-FileHash -LiteralPath $path).Hash -ne $hash) { throw "Wrong payload at $path" }
    }
    if (Test-Path -LiteralPath $inactive) { throw "Installer touched inactive build store $inactive" }
}

try {
    New-Item -ItemType Directory -Path $root | Out-Null
    $source = Join-Path $PSScriptRoot '../tests/fixtures/installer_binary.rs'
    $first = Join-Path $root 'local [fixture].exe'
    $second = Join-Path $root 'upgrade.exe'
    & rustc --edition=2021 $source -o $first
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile installer fixture' }
    & rustc --edition=2021 --cfg fixture_v2 $source -o $second
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile upgrade fixture' }

    $env:TEMP = $root
    $env:JCODE_INSTALL_PS1_IMPORT_ONLY = '1'
    $env:JCODE_SKIP_SERVER_RELOAD = '1'
    $env:JCODE_INSTALL_SKIP_BINARY_VALIDATION = '0'
    foreach ($mode in @('default', 'custom')) {
        $env:LOCALAPPDATA = Join-Path $root "$mode/local"
        $env:USERPROFILE = Join-Path $root "$mode/user"
        $builds = Join-Path $env:LOCALAPPDATA 'jcode/builds'
        $inactive = Join-Path $env:USERPROFILE '.jcode/builds'
        Remove-Item Env:JCODE_HOME -ErrorAction SilentlyContinue
        if ($mode -eq 'custom') {
            $env:JCODE_HOME = Join-Path $root 'custom home'
            $inactive = $builds
            $builds = Join-Path $env:JCODE_HOME 'builds'
        }
        . (Join-Path $PSScriptRoot 'install.ps1') -Version 'v0.0.1-eval' -ArtifactExePath $first
        function Get-JcodeReleaseDownloadBases { throw 'Local artifact attempted network lookup' }
        function Test-AlacrittyInstalled { return $false }
        function Set-JcodeUserPath($InstallDir) { Resolve-JcodePathUpdate $InstallDir '' }
        function Set-JcodeProcessPath($InstallDir) {}

        foreach ($entry in @("${InstallDir}-extras", (Split-Path -Parent $InstallDir))) {
            if ((Resolve-JcodePathUpdate $InstallDir $entry).Path -ne "$InstallDir;$entry") {
                throw "Installer removed unrelated PATH entry $entry"
            }
        }

        Invoke-JcodeInstall
        Assert-Installed '0.0.1-eval' $first
        $member = "$(Get-JcodeWindowsArtifact).exe"
        Copy-Item -LiteralPath $first -Destination (Join-Path $root $member) -Force
        $ArtifactExePath = $null
        $ArtifactTgzPath = Join-Path $root 'reinstall.tar.gz'
        & tar czf $ArtifactTgzPath -C $root $member
        if ($LASTEXITCODE -ne 0) { throw 'Could not package installer fixture' }
        Invoke-JcodeInstall
        Assert-Installed '0.0.1-eval' $first
        $ArtifactTgzPath = $null
        $ArtifactExePath = $second
        try { Invoke-JcodeInstall; throw 'Wrong-version reinstall unexpectedly succeeded' }
        catch { if ($_.Exception.Message -notlike '*installer requested v0.0.1-eval*') { throw } }
        Assert-Installed '0.0.1-eval' $first
        $Version = 'v0.0.2-eval'
        Invoke-JcodeInstall
        Assert-Installed '0.0.2-eval' $second
        if ((Get-FileHash -LiteralPath (Join-Path $builds 'versions/0.0.1-eval/jcode.exe')).Hash -ne
            (Get-FileHash -LiteralPath $first).Hash) { throw 'Upgrade replaced the previous version' }
    }

    # Force source fallback. Run the real Git shell against a local fixture checkout.
    $ArtifactExePath = $null
    $BuildFromSource = $true
    $Version = 'v0.0.1-eval'
    $env:TEMP = Join-Path $root 'temp with spaces'
    $env:CARGO_BUILD_RUSTC_WRAPPER = 'caller-wrapper'
    $env:JCODE_RELEASE_BUILD = 'caller-release'
    $env:JCODE_BUILD_SEMVER = 'caller-version'
    function Assert-CallerEnvironment {
        if ($env:CARGO_BUILD_RUSTC_WRAPPER -ne 'caller-wrapper' -or
            $env:JCODE_RELEASE_BUILD -ne 'caller-release' -or $env:JCODE_BUILD_SEMVER -ne 'caller-version') {
            throw 'Source build changed caller environment'
        }
    }
    function Get-JcodeReleaseDownloadBases { @() }
    function Assert-JcodeSourceBuildPrerequisites {}
    function Invoke-ProcessWithTimeout($FilePath, $ArgumentList) {
        $path = $ArgumentList[-1].Trim('"')
        if ($FilePath -eq 'git') {
            & git init -q $path
            if ($LASTEXITCODE -ne 0) { throw 'Fixture git init failed' }
            if ($gate -ne 'missing') {
                New-Item -ItemType Directory -Path (Join-Path $path 'scripts') | Out-Null
                $script = 'test "$JCODE_RELEASE_BUILD" != 1 || exit 99' + "`n: > gate-ran`nexit $gate`n"
                [IO.File]::WriteAllText((Join-Path $path 'scripts/check_auth_regressions.sh'), $script)
            }
        } elseif ($FilePath -eq 'cargo') {
            $checkout = Split-Path -Parent $path
            if ($gate -ne '0' -or -not (Test-Path (Join-Path $checkout 'gate-ran'))) { throw 'Build before gate' }
            if ($env:JCODE_RELEASE_BUILD -ne '1' -or $env:JCODE_BUILD_SEMVER -ne 'v0.0.1-eval' -or
                $env:CARGO_BUILD_RUSTC_WRAPPER) { throw 'Missing source release identity or invalid rustc wrapper' }
            if ($failBuild) { throw 'Simulated Cargo failure' }
            $release = Join-Path $checkout 'target/release'
            New-Item -ItemType Directory -Path $release -Force | Out-Null
            Copy-Item -LiteralPath $first -Destination (Join-Path $release 'jcode.exe')
        } else { throw "Unexpected process $FilePath" }
        return @{ TimedOut = $false; ExitCode = 0 }
    }
    foreach ($gate in @('missing', '17')) {
        try { Invoke-JcodeInstall; throw "Installer ignored gate $gate" }
        catch {
            $expected = if ($gate -eq 'missing') { 'Missing scripts/check_auth_regressions.sh' } else { 'Auth/session regression gate failed' }
            if ($_.Exception.Message -notlike "*$expected*") { throw }
        }
        Assert-CallerEnvironment
        Assert-Installed '0.0.2-eval' $second
    }
    $gate = '0'
    $failBuild = $true
    try { Invoke-JcodeInstall; throw 'Installer ignored build failure' }
    catch { if ($_.Exception.Message -ne 'Simulated Cargo failure') { throw } }
    Assert-CallerEnvironment
    Assert-Installed '0.0.2-eval' $second
    $failBuild = $false
    $env:JCODE_RELEASE_BUILD = $null
    $env:JCODE_BUILD_SEMVER = $null
    Invoke-JcodeInstall
    if ((Test-Path Env:JCODE_RELEASE_BUILD) -or (Test-Path Env:JCODE_BUILD_SEMVER) -or
        $env:CARGO_BUILD_RUSTC_WRAPPER -ne 'caller-wrapper') { throw 'Source build leaked temporary environment' }
    Assert-Installed '0.0.1-eval' $first

    # Exercise the CI filter guard without invoking Cargo or building the workspace.
    function Start-Process($FilePath, $ArgumentList, [switch]$NoNewWindow, [switch]$PassThru, $RedirectStandardOutput) {
        if ($FilePath -ne 'cargo') { throw "Unexpected process $FilePath" }
        Set-Content -LiteralPath $RedirectStandardOutput -Value $summary
        $process = [pscustomobject]@{ ExitCode = $code }
        Add-Member -InputObject $process -MemberType ScriptMethod -Name WaitForExit -Value { $true }
        return $process
    }
    $runner = Join-Path $PSScriptRoot 'invoke_cargo_with_timeout.ps1'
    $code = 0
    $summary = @('test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 9 filtered out')
    try { & $runner -Name 'empty' -CargoArgs @('test', 'gone'); throw 'Accepted zero passing tests' }
    catch { if ($_.Exception.Message -notlike '*matched zero passing tests*') { throw } }
    $summary += 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out'
    & $runner -Name 'mixed' -CargoArgs @('test', 'present')
    $code = 101
    try { & $runner -Name 'failed' -CargoArgs @('test', 'present'); throw 'Accepted failed test binary' }
    catch { if ($_.Exception.Message -notlike '*failed with exit code 101*') { throw } }
} finally {
    foreach ($key in $original.Keys) { [Environment]::SetEnvironmentVariable($key, $original[$key]) }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
