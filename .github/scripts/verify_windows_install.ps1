# Purpose: Check Windows installation and reinstallation from a local release executable.
# Invariants: Verify channel payloads and opt-in hotkeys in isolation and restore the caller environment.
# Outbound module/file tree:
# .github/scripts/verify_windows_install.ps1
# ├── external: WScript.Shell [test]
# ├── external: Windows release executable [test]
# └── scripts/install.ps1
# Inbound consuming file tree:
# .github/scripts/verify_windows_install.ps1
# └── .github/scripts/ci_windows.ps1
param(
    [Parameter(Mandatory = $true)][string]$ArtifactExePath,
    [string]$Version
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$resolvedArtifact = (Resolve-Path -LiteralPath $ArtifactExePath).Path
$originalUserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$originalEnvironment = @{
    Path = $env:Path
    LOCALAPPDATA = $env:LOCALAPPDATA
    APPDATA = $env:APPDATA
    USERPROFILE = $env:USERPROFILE
    JCODE_HOME = $env:JCODE_HOME
    JCODE_SKIP_SERVER_RELOAD = $env:JCODE_SKIP_SERVER_RELOAD
    JCODE_WINDOWS_SETUP_SKIP_PROCESS_LIFECYCLE = $env:JCODE_WINDOWS_SETUP_SKIP_PROCESS_LIFECYCLE
}

$tempBase = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
$tempRoot = Join-Path $tempBase ("jcode-windows-install-verify-" + [guid]::NewGuid().ToString('N'))
$localAppData = Join-Path $tempRoot 'localappdata'
$appData = Join-Path $tempRoot 'appdata'
$userProfile = Join-Path $tempRoot 'userprofile'
$jcodeHome = Join-Path $tempRoot '.jcode'
$installDir = Join-Path $localAppData 'jcode\bin'

try {
New-Item -ItemType Directory -Force -Path $localAppData, $appData, $userProfile, $jcodeHome | Out-Null

$env:LOCALAPPDATA = $localAppData
$env:APPDATA = $appData
$env:USERPROFILE = $userProfile
$env:JCODE_HOME = $jcodeHome
$env:JCODE_SKIP_SERVER_RELOAD = '1'
$env:JCODE_WINDOWS_SETUP_SKIP_PROCESS_LIFECYCLE = '1'

if (-not $Version) {
    $artifactVersionOutput = & $resolvedArtifact --version
    if ($LASTEXITCODE -ne 0) {
        throw "Local Windows artifact failed to run --version"
    }

    $artifactVersionText = ($artifactVersionOutput -join "`n")
    if ($artifactVersionText -notmatch '(?i)\bjcode\s+v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\b') {
        throw "Could not parse jcode version from local artifact output: $artifactVersionText"
    }
    $Version = 'v' + $Matches[1]
} else {
    $Version = 'v' + (($Version.Trim()) -replace '^[vV]', '')
}

$installScript = Join-Path $repoRoot 'scripts\install.ps1'

# Simulate a previous CLI update that populated current before reinstall.
$buildsDir = Join-Path $jcodeHome 'builds'
$inactiveBuilds = Join-Path $localAppData 'jcode\builds'
$currentDir = Join-Path $buildsDir 'current'
$currentPath = Join-Path $currentDir 'jcode.exe'
New-Item -ItemType Directory -Force -Path $currentDir | Out-Null
Set-Content -Path $currentPath -Value 'stale client'
Set-Content -Path (Join-Path $buildsDir 'current-version') -Value '0.0.1'

& $installScript `
    -InstallDir $installDir `
    -Version $Version `
    -ArtifactExePath $resolvedArtifact

$launcherPath = Join-Path $installDir 'jcode.exe'
$versionPath = Join-Path $buildsDir ('versions\' + $Version.TrimStart('v') + '\jcode.exe')
$artifactHash = (Get-FileHash -LiteralPath $resolvedArtifact).Hash
$paths = @($launcherPath, $versionPath)
foreach ($channel in @('stable', 'current', 'shared-server')) {
    $paths += Join-Path $buildsDir "$channel\jcode.exe"
    if ((Get-Content -LiteralPath (Join-Path $buildsDir "$channel-version") -Raw).Trim() -ne $Version.TrimStart('v')) {
        throw "Incorrect $channel marker after installation"
    }
}
foreach ($path in $paths) {
    if ((Get-FileHash -LiteralPath $path).Hash -ne $artifactHash) {
        throw "Incorrect installed payload at $path"
    }
}

$hotkeyDir = Join-Path $jcodeHome 'hotkey'
$startupShortcut = Join-Path $appData 'Microsoft\Windows\Start Menu\Programs\Startup\jcode-hotkey.lnk'
if (Test-Path -LiteralPath $hotkeyDir) {
    throw "Default install unexpectedly created optional hotkey files: $hotkeyDir"
}
if (Test-Path -LiteralPath $startupShortcut) {
    throw "Default install unexpectedly created an optional startup shortcut: $startupShortcut"
}

$versionOutput = & $launcherPath --version
if ($LASTEXITCODE -ne 0) {
    throw "Installed launcher failed to run --version"
}

if (($versionOutput -join "`n") -notmatch 'jcode') {
    throw "Installed launcher returned unexpected version output: $versionOutput"
}

& $installScript `
    -InstallDir $installDir `
    -Version $Version `
    -ArtifactExePath $resolvedArtifact

if (-not (Test-Path -LiteralPath $launcherPath)) {
    throw "Launcher missing after reinstall: $launcherPath"
}

# Exercise the explicitly requested hotkey path as well. A fake Alacritty
# executable is sufficient because setup only records its path; the hotkey is
# not pressed during this verification.
$fakeAlacritty = Join-Path $localAppData 'Microsoft\WinGet\Links\alacritty.exe'
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $fakeAlacritty) | Out-Null
New-Item -ItemType File -Force -Path $fakeAlacritty | Out-Null

& $installScript `
    -InstallDir $installDir `
    -Version $Version `
    -ArtifactExePath $resolvedArtifact `
    -ConfigureHotkey

if (-not (Test-Path -LiteralPath $startupShortcut)) {
    throw "Explicit hotkey setup did not create the Startup shortcut: $startupShortcut"
}

$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($startupShortcut)
if ($shortcut.TargetPath -notmatch '(?i)powershell\.exe$') {
    throw "Hotkey shortcut has an unexpected target: $($shortcut.TargetPath)"
}
if ($shortcut.Arguments -notmatch '(?i)-ExecutionPolicy\s+RemoteSigned') {
    throw "Hotkey shortcut does not use RemoteSigned: $($shortcut.Arguments)"
}
if ($shortcut.Arguments -match '(?i)\bBypass\b') {
    throw "Hotkey shortcut unexpectedly bypasses PowerShell execution policy"
}

$legacyVbs = Join-Path $hotkeyDir 'jcode-hotkey-launcher.vbs'
if (Test-Path -LiteralPath $legacyVbs) {
    throw "Legacy VBScript hotkey launcher still exists: $legacyVbs"
}

if (Test-Path -LiteralPath $inactiveBuilds) {
    throw "Custom JCODE_HOME installation touched the default build store: $inactiveBuilds"
}
Write-Host "Windows install verification passed for $Version" -ForegroundColor Green
} finally {
    # The installer intentionally persists PATH in HKCU. This verifier uses an
    # isolated filesystem profile, so always restore the caller's actual user
    # PATH and environment even if one of the lifecycle assertions fails.
    [Environment]::SetEnvironmentVariable('Path', $originalUserPath, 'User')
    foreach ($name in $originalEnvironment.Keys) {
        $value = $originalEnvironment[$name]
        if ($null -eq $value) {
            Remove-Item -Path "Env:$name" -ErrorAction SilentlyContinue
        } else {
            Set-Item -Path "Env:$name" -Value $value
        }
    }
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}
