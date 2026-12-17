param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$ExtraArgs
)

$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $PSScriptRoot
Set-Location $RootDir

$HostTriple = (rustc -vV | Select-String '^host:').Line.Split(':')[1].Trim()
$SidecarBin = Join-Path $RootDir "src-tauri\binaries\antigravity-view-cli-$HostTriple.exe"

if (-not (Test-Path $SidecarBin)) {
    Write-Host "==> Sidecar not found for $HostTriple, building debug sidecar..."
    pwsh -NoProfile -ExecutionPolicy Bypass -File (Join-Path $RootDir "scripts\build-sidecar.ps1") -Profile debug -TargetTriple $HostTriple
}

$DevPort = if ($env:TAURI_DEV_PORT) { [int]$env:TAURI_DEV_PORT } else { 1420 }
while (Get-NetTCPConnection -LocalPort $DevPort -State Listen -ErrorAction SilentlyContinue) {
    $DevPort++
}
$env:TAURI_DEV_PORT = "$DevPort"

Write-Host "==> Starting Antigravity View in hot-reload dev mode (http://localhost:$DevPort)..."
Write-Host "    • Frontend (src/): instant Vite HMR in both main window & tray popover"
Write-Host "    • Backend (src-tauri/src/): automatic incremental rebuild & restart"
$ConfigJson = "{`"build`":{`"devUrl`":`"http://localhost:$DevPort`"}}"
& pnpm tauri dev --config $ConfigJson @ExtraArgs
