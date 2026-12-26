# 0.3.0-nt verification (Windows build machine). Not run by GitHub CI.
$ErrorActionPreference = "Stop"
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
& $cargo check --release --lib
& $cargo check --release --bin rsui-core
& $cargo test --release --lib
& $cargo build --release --bin rsui-core
& $cargo build --release --example qa_snapshot
& $cargo build --release --example aot_export
& $cargo build --release --example showcase-engine
Write-Host "0.3.0-nt checks passed"
