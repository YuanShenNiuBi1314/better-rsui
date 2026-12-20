<#
.SYNOPSIS
    Regression gate: fails when the current UI mean regresses more than the
    threshold (default 15%) against the stored baseline perf report.

.DESCRIPTION
    Compares `ui_ms_mean` (primary) and `cpu_ms_mean` (secondary) between two
    `rsui-engine-perf.json` reports. A metric is treated as regressed when
    `current > baseline * (1 + Threshold)`. Exit code 1 on any regression,
    0 otherwise. A missing/empty baseline passes with a warning so first-run
    CI can store the baseline without failing.

    Numeric fields are extracted with a regex so the gate does not depend on
    JSON object serialization in the host PowerShell session.

.PARAMETER Current
    Path to the current perf JSON.

.PARAMETER Baseline
    Path to the baseline perf JSON. Empty/non-existent = skip comparison.

.PARAMETER Threshold
    Allowed relative slowdown (default 0.15 = 15%).

.EXAMPLE
    pwsh perf/regression-gate.ps1 -Current perf-out/rsui-engine-perf.json -Baseline perf/baseline.json
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$Current,
    [string]$Baseline = "",
    [double]$Threshold = 0.15
)

function Get-ReportField([string]$text, [string]$name) {
    if ([string]::IsNullOrEmpty($text)) { return 0.0 }
    $pattern = '"' + [regex]::Escape($name) + '"\s*:\s*(-?[0-9]+(?:\.[0-9]+)?)'
    $match = [regex]::Match($text, $pattern)
    if ($match.Success) {
        return [double]$match.Groups[1].Value
    }
    return 0.0
}

$currentText = ""
if ($Current -and (Test-Path $Current)) {
    $currentText = Get-Content $Current -Raw
}
if ([string]::IsNullOrEmpty($currentText)) {
    Write-Error "[gate] current report not found: $Current"
    exit 1
}

$baselineText = ""
if ($Baseline -and (Test-Path $Baseline)) {
    $baselineText = Get-Content $Baseline -Raw
}
if ([string]::IsNullOrEmpty($baselineText)) {
    Write-Warning "[gate] no baseline at '$Baseline'; skipping regression check (first run?)."
    exit 0
}

$maxRatio = 0.0
$regressed = @()
foreach ($metric in @("ui_ms_mean", "cpu_ms_mean")) {
    $base = Get-ReportField $baselineText $metric
    $now = Get-ReportField $currentText $metric
    if ($base -le 0.0) {
        Write-Warning "[gate] baseline $metric is non-positive; skipped."
        continue
    }
    $ratio = $now / $base
    $maxRatio = [Math]::Max($maxRatio, $ratio)
    $deltaPct = (($ratio - 1.0) * 100.0)
    $status = if ($ratio -gt (1.0 + $Threshold)) { "REGRESS" } else { "ok" }
    Write-Host ("[gate] {0,-12} baseline={1,8:F3} current={2,8:F3} ratio={3,6:F3} ({4,7:F2}%) [{5}]" -f `
        $metric, $base, $now, $ratio, $deltaPct, $status)
    if ($ratio -gt (1.0 + $Threshold)) {
        $regressed += $metric
    }
}

if ($regressed.Count -gt 0) {
    Write-Error ("[gate] regression detected in: {0} (threshold {1:P0})" -f `
        ($regressed -join ", "), $Threshold)
    exit 1
}

Write-Host ("[gate] no regression; worst ratio {0:F3} (limit {1:F3})." -f `
    $maxRatio, (1.0 + $Threshold))
exit 0
