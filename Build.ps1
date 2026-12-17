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
    $cacheOrt = Join-Path $PSScriptRoot 'target\ort-cache\onnxruntime.dll'
    $releaseOrt = Join-Path $PSScriptRoot 'target\release\onnxruntime.dll'
    if ((Test-Path -LiteralPath $cacheOrt -PathType Leaf) -and -not (Test-Path -LiteralPath $releaseOrt -PathType Leaf)) {
        Copy-Item -LiteralPath $cacheOrt -Destination $releaseOrt -Force
    }
    & $exe --self-test
    if ($LASTEXITCODE -ne 0) { throw 'Release self-test failed' }
    if ($env:DG_ORT_LIBRARY -or (Test-Path -LiteralPath $releaseOrt -PathType Leaf)) {
        & $exe --tft-check (Join-Path $PSScriptRoot 'Models\Tempus_tft')
        if ($LASTEXITCODE -ne 0) { throw 'TFT check failed' }
        & $exe --no-env --tft-v31-check (Join-Path $PSScriptRoot 'Models\Tempus_tft')
        if ($LASTEXITCODE -ne 0) { throw 'Tempus v3.1 check failed' }
        & $exe --no-env --tft-v32-check (Join-Path $PSScriptRoot 'Models\Tempus_tft')
        if ($LASTEXITCODE -ne 0) { throw 'Tempus v3.2 check failed' }
        if ((Test-Path -LiteralPath (Join-Path $PSScriptRoot 'Models\Kronos-small.safetensors') -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $PSScriptRoot 'Models\chronos-bolt-small.safetensors') -PathType Leaf)) {
            & $exe --models-check (Join-Path $PSScriptRoot 'Models') | Out-Null
            if ($LASTEXITCODE -ne 0) { throw 'Models check failed' }
        }
    }
    Get-FileHash -Path $exe -Algorithm SHA256
    Write-Host 'Run .\target\release\DeepGreen.exe to open the DeepGreen desktop app.'
} finally {
    Pop-Location
}
