<#
.SYNOPSIS
    Builds the engine-only `rsui-core` showcase and records a per-frame perf
    JSON report (`RSUI_CORE_PERF=<frames>`).

.DESCRIPTION
    Runs the self-written engine (no egui/winit) through the pages compiled
    into `examples/core_demo.rs`, writes `rsui-engine-perf.json` under the
    output directory, and prints a short summary. Designed to feed the
    regression gate (`perf/regression-gate.ps1`).

.PARAMETER Frames
    Number of frames to sample (default 600).

.PARAMETER Page
    Initial showcase page (`home`, `theme`, `motion`, `heavy`, `plugins`,
    `studio`). Empty = the demo's default page.

.PARAMETER OutDir
    Directory for the perf JSON (default `perf-out`, relative to the workspace
    root).

.EXAMPLE
    pwsh perf/run-showcase-perf.ps1 -Frames 600 -Page heavy
#>
[CmdletBinding()]
param(
    [int]$Frames = 600,
    [string]$Page = "",
    [string]$OutDir = "perf-out"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path $root "_shared-target"
}
$cargo = "C:\Users\zhang\.cargo\bin\cargo.exe"

Write-Host "[perf] target dir: $env:CARGO_TARGET_DIR"
& $cargo build --release --no-default-features --features engine --bin rsui-core
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$outPath = Join-Path $root $OutDir
New-Item -ItemType Directory -Force $outPath | Out-Null

$env:RSUI_CORE_PERF = "$Frames"
$env:RSUI_CORE_LOG_DIR = $outPath
if ($Page) { $env:RSUI_CORE_PAGE = $Page }

& $cargo run --release --no-default-features --features engine --bin rsui-core
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$json = Join-Path $outPath "rsui-engine-perf.json"
if (-not (Test-Path $json)) {
    Write-Error "[perf] report not found: $json"
    exit 1
}

# Numeric fields are extracted with a regex so the script does not depend on
# JSON object serialization in the host PowerShell session.
$reportText = Get-Content $json -Raw
function Get-Field([string]$name) {
    $pattern = '"' + [regex]::Escape($name) + '"\s*:\s*(-?[0-9]+(?:\.[0-9]+)?)'
    $match = [regex]::Match($reportText, $pattern)
    if ($match.Success) { return $match.Groups[1].Value }
    return "0"
}

Write-Host ""
Write-Host "[perf] frames=$(Get-Field 'frames') nodes=$(Get-Field 'nodes')"
Write-Host ("[perf] ui_ms_mean={0}  cpu_ms_mean={1}  gpu_ms_mean={2}" -f `
    (Get-Field 'ui_ms_mean'), (Get-Field 'cpu_ms_mean'), (Get-Field 'gpu_ms_mean'))
Write-Host ("[perf] ui_ms_p95={0}  cpu_ms_p95={1}" -f `
    (Get-Field 'ui_ms_p95'), (Get-Field 'cpu_ms_p95'))
Write-Host ("[perf] rects_avg={0}  texts_avg={1}" -f `
    (Get-Field 'rects_avg'), (Get-Field 'texts_avg'))
Write-Host "[perf] report: $json"
