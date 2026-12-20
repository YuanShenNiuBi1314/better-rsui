<#
.SYNOPSIS
    better-rsui 0.2.0-nt release packaging helper (showcase zip + source zip).

.DESCRIPTION
    Produces two release archives under <repo>/release/:
      - showcase-<version>-windows-x64.zip : built showcase.exe + assets/pages/UI
      - better-rsui-<version>-source.zip  : source tree (target/.git/release excluded)

    This script ONLY builds and archives. It deliberately does NOT:
      * run `cargo publish` or upload to crates.io
      * run `git push`, create/push tags, or touch the remote
    Publishing and tagging are maintainer steps per scripts/RELEASE_CHECKLIST.md.

.PARAMETER OutDir
    Output directory for the archives (default: <repo>/release).

.PARAMETER SkipShowcaseBuild
    Skip the showcase release build; stage only whatever binary is already found.

.PARAMETER Cargo
    Cargo executable path.

.PARAMETER TargetDir
    CARGO_TARGET_DIR shared target directory (keeps the shared build cache).

.EXAMPLE
    pwsh -File scripts/release.ps1
#>

[CmdletBinding()]
param(
    [string]$OutDir = "",
    [switch]$SkipShowcaseBuild,
    [string]$Cargo = "C:\Users\zhang\.cargo\bin\cargo.exe",
    [string]$TargetDir = "C:\Users\zhang\Doubao\chats\2026-12-11\new-chat\better-rsui-0.2-workplan\_shared-target"
)

$ErrorActionPreference = "Stop"

# Resolve repository root (this script lives in <repo>/scripts).
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if (-not $OutDir) {
    $OutDir = Join-Path $RepoRoot "release"
}
New-Item -ItemType Directory -Force $OutDir | Out-Null

# Read version from Cargo.toml (single source of truth for the archive names).
$CargoToml = Join-Path $RepoRoot "Cargo.toml"
$version = "0.2.0-nt"
if (Test-Path $CargoToml) {
    foreach ($line in Get-Content $CargoToml) {
        if ($line -match '^\s*version\s*=\s*"([^"]+)"') {
            $version = $Matches[1]
            break
        }
    }
}

$stagingRoot = Join-Path $OutDir "staging"
if (Test-Path $stagingRoot) {
    Remove-Item $stagingRoot -Recurse -Force
}
New-Item -ItemType Directory -Force $stagingRoot | Out-Null

# ---------------------------------------------------------------------------
# 1. Source zip
# ---------------------------------------------------------------------------
Write-Host "==> Staging source tree"
$sourceStage = Join-Path $stagingRoot "better-rsui-$version-source"
New-Item -ItemType Directory -Force $sourceStage | Out-Null

$excludeDirs = @("target", ".git", "release", "staging", "node_modules")
$excludeFiles = @("*.log", "*.pdb", "*.exe", "*.dll", "*.lib", "*.exp")

Get-ChildItem -LiteralPath $RepoRoot -Force | ForEach-Object {
    $name = $_.Name
    if ($_.PSIsContainer) {
        if ($excludeDirs -contains $name) { return }
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $sourceStage $name) -Recurse -Force
    } else {
        $skip = $false
        foreach ($pat in $excludeFiles) {
            if ($name -like $pat) { $skip = $true; break }
        }
        if ($skip) { return }
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $sourceStage $name) -Force
    }
}

$sourceZip = Join-Path $OutDir "better-rsui-$version-source.zip"
if (Test-Path $sourceZip) { Remove-Item $sourceZip -Force }
Compress-Archive -Path $sourceStage -DestinationPath $sourceZip -CompressionLevel Optimal
Write-Host "==> Source archive: $sourceZip"

# ---------------------------------------------------------------------------
# 2. Showcase zip (build release binary, then stage binary + assets/pages/UI)
# ---------------------------------------------------------------------------
$showcaseStage = Join-Path $stagingRoot "showcase-$version-windows-x64"
New-Item -ItemType Directory -Force $showcaseStage | Out-Null

$showcaseDir = Join-Path $RepoRoot "showcase"
$showcaseExeName = "showcase.exe"
$showcaseExe = $null

if (-not $SkipShowcaseBuild) {
    Write-Host "==> Building showcase release (CARGO_TARGET_DIR=$TargetDir)"
    $env:CARGO_TARGET_DIR = $TargetDir
    Push-Location $showcaseDir
    try {
        & $Cargo build --release
        if ($LASTEXITCODE -ne 0) {
            throw "showcase release build failed (exit $LASTEXITCODE)"
        }
    } finally {
        Pop-Location
    }
}

# Locate the built binary: shared target first, then the showcase-local target.
$candidates = @(
    (Join-Path $TargetDir "release\$showcaseExeName"),
    (Join-Path $showcaseDir "target\release\$showcaseExeName")
)
foreach ($candidate in $candidates) {
    if (Test-Path $candidate) { $showcaseExe = $candidate; break }
}

if ($showcaseExe) {
    Copy-Item -LiteralPath $showcaseExe -Destination (Join-Path $showcaseStage $showcaseExeName) -Force
    Write-Host "==> Staged binary: $showcaseExe"
} else {
    Write-Warning "showcase.exe not found; run without -SkipShowcaseBuild first. Packaging assets only."
}

# Copy showcase runtime assets/pages/UI/README next to the binary.
foreach ($item in @("assets", "pages", "ui.xml", "README.md", "Cargo.toml")) {
    $src = Join-Path $showcaseDir $item
    if (Test-Path $src) {
        Copy-Item -LiteralPath $src -Destination (Join-Path $showcaseStage $item) -Recurse -Force
    }
}

$showcaseZip = Join-Path $OutDir "showcase-$version-windows-x64.zip"
if (Test-Path $showcaseZip) { Remove-Item $showcaseZip -Force }
Compress-Archive -Path $showcaseStage -DestinationPath $showcaseZip -CompressionLevel Optimal
Write-Host "==> Showcase archive: $showcaseZip"

# ---------------------------------------------------------------------------
# Summary
# ---------------------------------------------------------------------------
$sourceSize = (Get-Item $sourceZip).Length
$showcaseSize = (Get-Item $showcaseZip).Length
Write-Host ""
Write-Host "Release archives ready in $OutDir"
Write-Host ("  source  : {0} ({1:N0} bytes)" -f $sourceZip, $sourceSize)
Write-Host ("  showcase: {0} ({1:N0} bytes)" -f $showcaseZip, $showcaseSize)
Write-Host ""
Write-Host "Reminder: this script does NOT publish to crates.io and does NOT push tags."
Write-Host "Follow scripts/RELEASE_CHECKLIST.md for the maintainer release steps."
