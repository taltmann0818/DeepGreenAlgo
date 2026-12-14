# Run in PowerShell on Windows x64 with the stable Rust toolchain installed.
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if (-not [Environment]::Is64BitOperatingSystem) { throw 'Use 64-bit Windows.' }
    cargo test --locked
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }
    cargo build --release --locked --target-dir target
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    $exe = Join-Path $PSScriptRoot 'target\release\DeepGreen.exe'
    & $exe --self-test
    if ($LASTEXITCODE -ne 0) { throw 'Release self-test failed' }
    Get-FileHash -Path $exe -Algorithm SHA256
} finally {
    Pop-Location
}
