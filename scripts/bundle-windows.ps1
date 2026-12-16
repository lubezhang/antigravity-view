#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Build the Windows Tauri 2 installers (NSIS .exe and MSI .msi) with embedded CLI sidecar.
.PARAMETER Config
    Build configuration: "release" (default) or "debug".
.PARAMETER AppVersion
    Semantic version to synchronize before building (defaults to APP_VERSION env or package.json).
.PARAMETER TargetTriple
    Rust target triple (defaults to TARGET_TRIPLE env or host triple from `rustc -vV`).
.PARAMETER Bundles
    Comma-separated Tauri Windows bundle targets (default: "nsis,msi").
#>
[CmdletBinding()]
param(
    [ValidateSet("release", "debug")]
    [string]$Config = "release",
    [string]$AppVersion = $env:APP_VERSION,
    [string]$TargetTriple = $env:TARGET_TRIPLE,
    [string]$Bundles = "nsis,msi"
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RootDir

if ([string]::IsNullOrWhiteSpace($AppVersion)) {
    $PkgJson = Get-Content -LiteralPath (Join-Path $RootDir "package.json") -Raw -Encoding UTF8 | ConvertFrom-Json
    $AppVersion = [string]$PkgJson.version
}
$AppVersion = $AppVersion.Trim().TrimStart("v")

$RustcInfo = & rustc -vV
if ($LASTEXITCODE -ne 0) {
    throw "Failed to run 'rustc -vV'."
}
$HostLine = $RustcInfo | Where-Object { $_ -match "^host:\s*(.+)$" } | Select-Object -First 1
if (-not $HostLine) {
    throw "Unable to determine Rust host target triple from 'rustc -vV'."
}
$HostTriple = ($HostLine -replace "^host:\s*", "").Trim()

if ([string]::IsNullOrWhiteSpace($TargetTriple)) {
    $TargetTriple = $HostTriple
}
$IsHostTarget = ($TargetTriple -eq $HostTriple)

function Invoke-SyncVersion([string]$Version) {
    $SyncScript = Join-Path $RootDir "scripts\sync-version.py"
    if (Get-Command python -ErrorAction SilentlyContinue) {
        & python $SyncScript $Version
    } elseif (Get-Command python3 -ErrorAction SilentlyContinue) {
        & python3 $SyncScript $Version
    } elseif (Get-Command py -ErrorAction SilentlyContinue) {
        & py -3 $SyncScript $Version
    } else {
        throw "Python 3 is required to run scripts/sync-version.py (python/python3/py not found on PATH)."
    }
    if ($LASTEXITCODE -ne 0) {
        throw "scripts/sync-version.py failed with exit code $LASTEXITCODE"
    }
}

Write-Host "==> Synchronizing version to $AppVersion..."
Invoke-SyncVersion -Version $AppVersion

Write-Host "==> Building sidecar antigravity-view-cli ($Config, $TargetTriple)..."
& (Join-Path $PSScriptRoot "build-sidecar.ps1") -Profile $Config -TargetTriple $TargetTriple

Write-Host "==> Building Tauri 2 Windows bundles ($Config, $TargetTriple, bundles=$Bundles)..."
$TauriArgs = @("tauri", "build", "--bundles", $Bundles)
if (-not $IsHostTarget) {
    $TauriArgs += @("--target", $TargetTriple)
}
if ($Config -eq "debug") {
    $TauriArgs += "--debug"
}
& pnpm @TauriArgs
if ($LASTEXITCODE -ne 0) {
    throw "pnpm tauri build failed with exit code $LASTEXITCODE"
}

if ($IsHostTarget) {
    $BundleRoot = Join-Path $RootDir "src-tauri\target\$Config\bundle"
} else {
    $BundleRoot = Join-Path $RootDir "src-tauri\target\$TargetTriple\$Config\bundle"
}
$OutDir = Join-Path $RootDir "build\windows"
if (Test-Path -LiteralPath $OutDir) {
    Remove-Item -LiteralPath $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$Copied = @()
$NsisDir = Join-Path $BundleRoot "nsis"
if (Test-Path -LiteralPath $NsisDir) {
    Get-ChildItem -LiteralPath $NsisDir -Filter "*.exe" | ForEach-Object {
        $Dest = Join-Path $OutDir $_.Name
        Copy-Item -LiteralPath $_.FullName -Destination $Dest -Force
        $Copied += $Dest
    }
}

$MsiDir = Join-Path $BundleRoot "msi"
if (Test-Path -LiteralPath $MsiDir) {
    Get-ChildItem -LiteralPath $MsiDir -Filter "*.msi" | ForEach-Object {
        $Dest = Join-Path $OutDir $_.Name
        Copy-Item -LiteralPath $_.FullName -Destination $Dest -Force
        $Copied += $Dest
    }
}

if ($Copied.Count -eq 0) {
    throw "No Windows installer bundles (.exe / .msi) were found under $BundleRoot"
}

$SidecarBin = Join-Path $RootDir "src-tauri\binaries\antigravity-view-cli-$TargetTriple.exe"
if (Test-Path -LiteralPath $SidecarBin) {
    Copy-Item -LiteralPath $SidecarBin -Destination (Join-Path $OutDir "antigravity-view-cli.exe") -Force
}

Write-Host "==> Windows bundle ready: $OutDir"
Get-ChildItem -LiteralPath $OutDir | Format-Table Name, Length, LastWriteTime -AutoSize
