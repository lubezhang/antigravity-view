#!/usr/bin/env pwsh
<#
.SYNOPSIS
    Build and package standardized Windows release artifacts (.exe NSIS, .msi, CLI .zip, SHA256SUMS).
.PARAMETER Version
    Semantic version (defaults to package.json version).
.PARAMETER BuildNumber
    CI build number (default: "1").
.PARAMETER OutDir
    Output directory for release artifacts (default: "build/release").
.PARAMETER TargetTriple
    Rust target triple (defaults to TARGET_TRIPLE env or host triple from `rustc -vV`).
.PARAMETER Bundles
    Comma-separated Tauri Windows bundle targets (default: "nsis,msi").
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$BuildNumber = "1",
    [string]$OutDir = "",
    [string]$TargetTriple = $env:TARGET_TRIPLE,
    [string]$Bundles = "nsis,msi"
)

$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RootDir

if ([string]::IsNullOrWhiteSpace($Version)) {
    $PkgJson = Get-Content -LiteralPath (Join-Path $RootDir "package.json") -Raw -Encoding UTF8 | ConvertFrom-Json
    $Version = [string]$PkgJson.version
}
$Version = $Version.Trim().TrimStart("v")

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RootDir "build\release"
} elseif (-not [System.IO.Path]::IsPathRooted($OutDir)) {
    $OutDir = Join-Path $RootDir $OutDir
}

if ([string]::IsNullOrWhiteSpace($TargetTriple)) {
    $RustcInfo = & rustc -vV
    if ($LASTEXITCODE -ne 0) {
        throw "Failed to run 'rustc -vV'."
    }
    $HostLine = $RustcInfo | Where-Object { $_ -match "^host:\s*(.+)$" } | Select-Object -First 1
    if (-not $HostLine) {
        throw "Unable to determine Rust host target triple from 'rustc -vV'."
    }
    $TargetTriple = ($HostLine -replace "^host:\s*", "").Trim()
}

$Arch = switch -Wildcard ($TargetTriple) {
    "x86_64-*"  { "x64" }
    "aarch64-*" { "arm64" }
    "i686-*"    { "x86" }
    default     { $env:PROCESSOR_ARCHITECTURE.ToLowerInvariant() }
}

Write-Host "==> Packaging Antigravity View v$Version for Windows (build $BuildNumber, target $TargetTriple, arch $Arch)..."
& (Join-Path $PSScriptRoot "bundle-windows.ps1") `
    -Config "release" `
    -AppVersion $Version `
    -TargetTriple $TargetTriple `
    -Bundles $Bundles

$WinBuildDir = Join-Path $RootDir "build\windows"
if (-not (Test-Path -LiteralPath $WinBuildDir)) {
    throw "Windows build directory not found at $WinBuildDir"
}

if (Test-Path -LiteralPath $OutDir) {
    Remove-Item -LiteralPath $OutDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$Artifacts = @()

$NsisSource = Get-ChildItem -LiteralPath $WinBuildDir -Filter "*.exe" |
    Where-Object { $_.Name -ne "antigravity-view-cli.exe" } |
    Select-Object -First 1
if ($NsisSource) {
    $TauriConf = Get-Content -LiteralPath (Join-Path $RootDir "src-tauri\tauri.conf.json") -Raw -Encoding UTF8 | ConvertFrom-Json
    if ([string]$TauriConf.version -ne $Version) {
        throw "Bundled tauri.conf.json version ($($TauriConf.version)) != expected version ($Version)"
    }

    $NsisName = "AntigravityView-v$Version-windows-$Arch-setup.exe"
    $NsisDest = Join-Path $OutDir $NsisName
    Write-Host "==> Staging NSIS installer: $NsisName"
    Copy-Item -LiteralPath $NsisSource.FullName -Destination $NsisDest -Force
    $ExeVerInfo = (Get-Item -LiteralPath $NsisDest).VersionInfo
    $ExeProdVer = [string]$ExeVerInfo.ProductVersion
    if (-not [string]::IsNullOrWhiteSpace($ExeProdVer) -and -not $ExeProdVer.StartsWith($Version)) {
        throw "NSIS installer ProductVersion ($ExeProdVer) does not match expected version ($Version)"
    }
    $Artifacts += $NsisName

    $TrimmedSigningKey = if ($null -ne $env:TAURI_SIGNING_PRIVATE_KEY) { $env:TAURI_SIGNING_PRIVATE_KEY.Trim() } else { "" }
    $RequireSigning = @("true", "1") -contains ([string]$env:REQUIRE_UPDATER_SIGNING).Trim().ToLowerInvariant()
    if (-not [string]::IsNullOrWhiteSpace($TrimmedSigningKey)) {
        Write-Host "==> Signing Windows NSIS updater artifact: $NsisName.sig"
        $PreviousSigningKey = $env:TAURI_SIGNING_PRIVATE_KEY
        try {
            $env:TAURI_SIGNING_PRIVATE_KEY = $TrimmedSigningKey
            & pnpm tauri signer sign --app-version $Version $NsisDest
            if ($LASTEXITCODE -ne 0) {
                throw "pnpm tauri signer sign failed with exit code $LASTEXITCODE"
            }
        } finally {
            $env:TAURI_SIGNING_PRIVATE_KEY = $PreviousSigningKey
        }
        $SigPath = "$NsisDest.sig"
        if (-not (Test-Path -LiteralPath $SigPath) -or (Get-Item -LiteralPath $SigPath).Length -eq 0) {
            throw "Expected non-empty signature file at $SigPath"
        }
    } elseif ($RequireSigning) {
        throw "REQUIRE_UPDATER_SIGNING is enabled but TAURI_SIGNING_PRIVATE_KEY is empty"
    } else {
        Write-Host "==> Skipping Tauri updater signing (TAURI_SIGNING_PRIVATE_KEY not set)"
    }
}

$MsiSource = Get-ChildItem -LiteralPath $WinBuildDir -Filter "*.msi" | Select-Object -First 1
if ($MsiSource) {
    $MsiName = "AntigravityView-v$Version-windows-$Arch.msi"
    $MsiDest = Join-Path $OutDir $MsiName
    Write-Host "==> Staging MSI installer: $MsiName"
    Copy-Item -LiteralPath $MsiSource.FullName -Destination $MsiDest -Force
    $Artifacts += $MsiName
}

if ($Artifacts.Count -eq 0) {
    throw "No Windows installer artifacts (.exe / .msi) found in $WinBuildDir"
}

$CliExe = Join-Path $WinBuildDir "antigravity-view-cli.exe"
if (Test-Path -LiteralPath $CliExe) {
    $CliZipName = "antigravity-view-cli-v$Version-windows-$Arch.zip"
    $CliZipDest = Join-Path $OutDir $CliZipName
    Write-Host "==> Creating CLI archive: $CliZipName"
    Compress-Archive -LiteralPath $CliExe -DestinationPath $CliZipDest -Force
    $Artifacts += $CliZipName
}

Write-Host "==> Generating SHA256SUMS"
$ChecksumLines = @()
foreach ($Name in $Artifacts) {
    $FilePath = Join-Path $OutDir $Name
    $Hash = (Get-FileHash -LiteralPath $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    $ChecksumLines += "$Hash  $Name"
}

$Utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$ShaPath = Join-Path $OutDir "SHA256SUMS.txt"
$PlatformShaPath = Join-Path $OutDir "SHA256SUMS-windows-$Arch.txt"
[System.IO.File]::WriteAllLines($ShaPath, $ChecksumLines, $Utf8NoBom)
[System.IO.File]::WriteAllLines($PlatformShaPath, $ChecksumLines, $Utf8NoBom)

Write-Host "==> Windows release artifacts ready in: $OutDir"
Get-ChildItem -LiteralPath $OutDir | Format-Table Name, Length, LastWriteTime -AutoSize
