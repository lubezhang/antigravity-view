#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Build and stage the antigravity-view-cli sidecar binary for Windows Tauri bundling.
.PARAMETER Profile
    Cargo build profile: "release" (default) or "debug".
.PARAMETER TargetTriple
    Rust target triple (defaults to host triple reported by `rustc -vV`).
#>
[CmdletBinding()]
param(
    [ValidateSet("release", "debug")]
    [string]$Profile = "release",
    [string]$TargetTriple = ""
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RootDir

$RustcInfo = & rustc -vV
if ($LASTEXITCODE -ne 0) {
    throw "Failed to run 'rustc -vV'. Ensure Rust toolchain is installed and on PATH."
}
$HostLine = $RustcInfo | Where-Object { $_ -match "^host:\s*(.+)$" } | Select-Object -First 1
if (-not $HostLine) {
    throw "Unable to determine Rust host target triple from 'rustc -vV'."
}
$HostTriple = ($HostLine -replace "^host:\s*", "").Trim()

if ([string]::IsNullOrWhiteSpace($TargetTriple)) {
    $TargetTriple = $HostTriple
}

$ManifestPath = Join-Path $RootDir "src-tauri\Cargo.toml"
$BinDir = Join-Path $RootDir "src-tauri\binaries"
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null

$CargoArgs = @("build", "--manifest-path", $ManifestPath, "-p", "antigravity-cli")
if ($Profile -eq "release") {
    $CargoArgs += "--release"
}

$IsHostTarget = ($TargetTriple -eq $HostTriple)
if (-not $IsHostTarget) {
    $CargoArgs += @("--target", $TargetTriple)
}

Write-Host "==> Building antigravity-view-cli ($Profile, target=$TargetTriple)..."
& cargo @CargoArgs
if ($LASTEXITCODE -ne 0) {
    throw "cargo build for antigravity-cli failed with exit code $LASTEXITCODE"
}

$Ext = if ($TargetTriple -like "*windows*") { ".exe" } else { "" }
if ($IsHostTarget) {
    $SrcBin = Join-Path $RootDir "src-tauri\target\$Profile\antigravity-view-cli$Ext"
} else {
    $SrcBin = Join-Path $RootDir "src-tauri\target\$TargetTriple\$Profile\antigravity-view-cli$Ext"
}
if (-not (Test-Path -LiteralPath $SrcBin)) {
    throw "Built sidecar binary not found at $SrcBin"
}

$DestBin = Join-Path $BinDir "antigravity-view-cli-$TargetTriple$Ext"
Copy-Item -LiteralPath $SrcBin -Destination $DestBin -Force
Write-Host "==> Sidecar CLI staged: $DestBin"
