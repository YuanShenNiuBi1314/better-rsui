<#
.SYNOPSIS
    One-shot CI entry for the engine-only build: fmt check, clippy, lib tests,
    and the `rsui-core` release build.

.DESCRIPTION
    All steps run with `--no-default-features --features engine` so no egui /
    native backend is compiled. The shared cargo target is used unless
    `CARGO_TARGET_DIR` is already set (private target recommended when several
    workspaces build concurrently).

.PARAMETER SkipFmt
    Skip `cargo fmt --check`.

.PARAMETER SkipClippy
    Skip `cargo clippy`.

.EXAMPLE
    pwsh scripts/ci.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipFmt,
    [switch]$SkipClippy
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = Join-Path $root "_shared-target"
}
$cargo = "C:\Users\zhang\.cargo\bin\cargo.exe"
$features = "--no-default-features", "--features", "engine"

Write-Host "[ci] workspace: $root"
Write-Host "[ci] target dir: $env:CARGO_TARGET_DIR"

if (-not $SkipFmt) {
    Write-Host "[ci] rustfmt --check (WS15 new files)"
    $rustfmt = "C:\Users\zhang\.cargo\bin\rustfmt.exe"
    & $rustfmt --edition 2024 --check `
        src/engine/qa.rs src/engine/snapshot.rs tests/engine_qa.rs
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

if (-not $SkipClippy) {
    Write-Host "[ci] cargo clippy (lib, engine)"
    & $cargo clippy --release --lib @features
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

Write-Host "[ci] cargo test (lib, engine)"
& $cargo test --release --lib @features
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[ci] cargo build (bin rsui-core, engine)"
& $cargo build --release --bin rsui-core @features
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[ci] all steps passed."
exit 0
