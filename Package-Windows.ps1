# Build and package DeepGreen for Windows x64 (ONNX Runtime 1.22.1 + bundled models).
[CmdletBinding()]
param(
    [string]$OrtDllPath = $env:DG_ORT_LIBRARY
)
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if (-not [Environment]::Is64BitOperatingSystem) {
        throw 'Run Package-Windows.ps1 on 64-bit Windows.'
    }

    $ortWhlSha = '6a64291d57ea966a245f749eb970f4fa05a64d26672e05a83fdb5db6b7d62f87'
    $cacheDir = Join-Path $PSScriptRoot 'target\ort-cache'
    New-Item -ItemType Directory -Path $cacheDir -Force | Out-Null
    $ortWhl = Join-Path $cacheDir 'ort-win-amd64.whl'
    $ortDll = Join-Path $cacheDir 'onnxruntime.dll'
    $ortShared = Join-Path $cacheDir 'onnxruntime_providers_shared.dll'
    $ortNotices = Join-Path $cacheDir 'notices-ort'
    New-Item -ItemType Directory -Path $ortNotices -Force | Out-Null

    if ($OrtDllPath -and (Test-Path -LiteralPath $OrtDllPath -PathType Leaf)) {
        Copy-Item -LiteralPath $OrtDllPath -Destination $ortDll -Force
    }

    $needWhl = $true
    if (Test-Path -LiteralPath $ortWhl -PathType Leaf) {
        $existingHash = (Get-FileHash -Path $ortWhl -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($existingHash -eq $ortWhlSha) { $needWhl = $false }
    }
    if ($needWhl) {
        Write-Host 'Resolving official ONNX Runtime 1.22.1 win_amd64 wheel metadata from PyPI...'
        $meta = Invoke-RestMethod -Uri 'https://pypi.org/pypi/onnxruntime/1.22.1/json'
        $entry = $meta.urls | Where-Object { $_.filename -eq 'onnxruntime-1.22.1-cp312-cp312-win_amd64.whl' } | Select-Object -First 1
        if (-not $entry) { throw 'Could not locate onnxruntime-1.22.1-cp312-cp312-win_amd64.whl on PyPI.' }
        if ($entry.digests.sha256.ToLowerInvariant() -ne $ortWhlSha) {
            throw "Unexpected PyPI SHA256 digest: $($entry.digests.sha256)"
        }
        Write-Host 'Downloading official ONNX Runtime 1.22.1 Windows x64 wheel...'
        Invoke-WebRequest -Uri $entry.url -OutFile $ortWhl
        $actualHash = (Get-FileHash -Path $ortWhl -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actualHash -ne $ortWhlSha) {
            throw "ONNX wheel checksum mismatch: $actualHash"
        }
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($ortWhl)
    try {
        $extractEntry = {
            param([string]$EntryName, [string]$DestPath)
            $item = $zip.Entries | Where-Object { $_.FullName -eq $EntryName } | Select-Object -First 1
            if ($item) {
                [System.IO.Compression.ZipFileExtensions]::ExtractToFile($item, $DestPath, $true)
                return $true
            }
            return $false
        }
        if (-not (Test-Path -LiteralPath $ortDll -PathType Leaf)) {
            if (-not (& $extractEntry 'onnxruntime/capi/onnxruntime.dll' $ortDll)) {
                throw 'onnxruntime.dll missing inside wheel.'
            }
        }
        [void](& $extractEntry 'onnxruntime/capi/onnxruntime_providers_shared.dll' $ortShared)
        [void](& $extractEntry 'onnxruntime/LICENSE' (Join-Path $ortNotices 'LICENSE'))
        [void](& $extractEntry 'onnxruntime/ThirdPartyNotices.txt' (Join-Path $ortNotices 'ThirdPartyNotices.txt'))
    } finally {
        $zip.Dispose()
    }

    $env:DG_ORT_LIBRARY = $ortDll
    & (Join-Path $PSScriptRoot 'Build.ps1')

    $cargoToml = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml') -Raw
    $versionMatch = [regex]::Match($cargoToml, '(?m)^version = "([^"]+)"')
    $version = if ($versionMatch.Success) { $versionMatch.Groups[1].Value } else { '0.3.0' }
    $commit = try { (git rev-parse --short HEAD 2>$null).Trim() } catch { 'local' }
    if (-not $commit) { $commit = 'local' }
    $rustcVer = (& rustc --version).Trim()

    $pkgName = 'DeepGreen_Windows_x64'
    $outdir = Join-Path $PSScriptRoot "dist\$version"
    $stage = Join-Path $outdir $pkgName
    $zipOut = Join-Path $outdir "${pkgName}.zip"
    if (Test-Path -LiteralPath $stage) {
        if (Get-ChildItem -LiteralPath $stage -Force -Recurse | Where-Object { $_.Name -eq '.env' -or $_.Name -like 'deepgreen.sqlite3*' } | Select-Object -First 1) {
            throw 'Private configuration or paper data found in the previous package. Move it to a private location first.'
        }
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
    if (Test-Path -LiteralPath $zipOut) { Remove-Item -LiteralPath $zipOut -Force }
    New-Item -ItemType Directory -Path $outdir -Force | Out-Null

    $dirs = @(
        $stage,
        (Join-Path $stage 'examples'),
        (Join-Path $stage 'Models\Tempus_tft\onnx_bundle'),
        (Join-Path $stage 'Models\Tempus_tft\v3.1'),
        (Join-Path $stage 'Models\Tempus_tft\v3.2'),
        (Join-Path $stage 'Models\Kronos-Tokenizer-base'),
        (Join-Path $stage 'notices\onnxruntime'),
        (Join-Path $stage 'notices\models')
    )
    foreach ($d in $dirs) { New-Item -ItemType Directory -Path $d -Force | Out-Null }

    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target\release\DeepGreen.exe') -Destination (Join-Path $stage 'DeepGreen.exe') -Force
    Copy-Item -LiteralPath $ortDll -Destination (Join-Path $stage 'onnxruntime.dll') -Force
    if (Test-Path -LiteralPath $ortShared -PathType Leaf) {
        Copy-Item -LiteralPath $ortShared -Destination (Join-Path $stage 'onnxruntime_providers_shared.dll') -Force
    }
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '.env.example') -Destination (Join-Path $stage '.env.example') -Force
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'Start-Paper.ps1') -Destination (Join-Path $stage 'Start-Paper.ps1') -Force
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'COLLECTION.md') -Destination (Join-Path $stage 'COLLECTION.md') -Force
    Copy-Item -Path (Join-Path $PSScriptRoot 'examples\*.json') -Destination (Join-Path $stage 'examples') -Force

    $reqAssets = @(
        'Models\Tempus_tft\tft_20250628_122613_6d872b_fp8.onnx',
        'Models\Tempus_tft\v3.1\tempus_v3_1_t2_17.onnx',
        'Models\Tempus_tft\v3.1\manifest.json',
        'Models\Tempus_tft\v3.1\README.md',
        'Models\Tempus_tft\v3.2\tempus_v3_2_nextgen.onnx',
        'Models\Tempus_tft\v3.2\manifest.json',
        'Models\Tempus_tft\v3.2\README.md',
        'Models\Tempus_tft\onnx_bundle\config.yaml',
        'Models\Kronos-small.safetensors',
        'Models\Kronos-small.config.json',
        'Models\Kronos-Tokenizer-base\model.safetensors',
        'Models\Kronos-Tokenizer-base\config.json',
        'Models\chronos-bolt-small.safetensors',
        'Models\chronos-bolt-small.config.json'
    )
    foreach ($req in $reqAssets) {
        $src = Join-Path $PSScriptRoot $req
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            throw "Missing required model asset: $req"
        }
        Copy-Item -LiteralPath $src -Destination (Join-Path $stage $req) -Force
    }
    $modelNotices = Join-Path $PSScriptRoot 'Models\notices'
    if (Test-Path -LiteralPath $modelNotices -PathType Container) {
        Copy-Item -Path (Join-Path $modelNotices '*') -Destination (Join-Path $stage 'notices\models') -Force
    }
    if (Test-Path -LiteralPath $ortNotices -PathType Container) {
        Copy-Item -Path (Join-Path $ortNotices '*') -Destination (Join-Path $stage 'notices\onnxruntime') -Force
    }
    Set-Content -LiteralPath (Join-Path $stage 'notices\sqlite.txt') -Value "SQLite is in the public domain.`nhttps://www.sqlite.org/copyright.html" -Encoding UTF8

    $stageExe = Join-Path $stage 'DeepGreen.exe'
    $savedOrt = $env:DG_ORT_LIBRARY
    $savedModels = $env:DG_MODELS_DIR
    try {
        Remove-Item Env:DG_ORT_LIBRARY -ErrorAction SilentlyContinue
        Remove-Item Env:DG_MODELS_DIR -ErrorAction SilentlyContinue
        & $stageExe --self-test
        if ($LASTEXITCODE -ne 0) { throw 'Staged --self-test failed' }
        & $stageExe --no-env --tft-v31-check (Join-Path $stage 'Models\Tempus_tft')
        if ($LASTEXITCODE -ne 0) { throw 'Staged Tempus v3.1 check failed' }
        & $stageExe --no-env --tft-v32-check (Join-Path $stage 'Models\Tempus_tft')
        if ($LASTEXITCODE -ne 0) { throw 'Staged Tempus v3.2 check failed' }
        & $stageExe --models-check | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'Staged --models-check failed' }
    } finally {
        $env:DG_ORT_LIBRARY = $savedOrt
        $env:DG_MODELS_DIR = $savedModels
    }

    $startHere = @"
DeepGreen $version (Windows x64)  |  Native Desktop App  |  Alpaca Paper only

First launch on Windows 10 / 11 (x64)
1. Extract this entire folder so DeepGreen.exe stays beside onnxruntime.dll and Models\.
2. Double-click DeepGreen.exe to open the native DeepGreen desktop window (no browser needed).

Where to keep .env credentials for DeepGreen.exe
Place your optional .env file either:
  - Right beside DeepGreen.exe (in this folder), OR
  - Inside %LOCALAPPDATA%\DeepGreen\.env

Or launch from PowerShell:
    .\DeepGreen.exe --self-test
    .\DeepGreen.exe --models-check
    .\DeepGreen.exe --data "%USERPROFILE%\DeepGreenStudy"

Historical backtesting & read-only MCP server
    .\DeepGreen.exe --backtest examples\backtest.json backtest-report.json
    .\DeepGreen.exe --backtest-verify examples\backtest.json
    .\DeepGreen.exe --mcp

Bundled models (Tempus TFT + Kronos-small + Chronos-Bolt-small)
All weights and ONNX Runtime 1.22.1 win_amd64 sit beside DeepGreen.exe:
  Models\
  onnxruntime.dll

Alpaca Paper trading & Full Automation
Stop any running instance, then run .\Start-Paper.ps1 -Mode Monitor (or Confirm / Automatic).
Choose your option feed in Settings and start with Sync paper account.
Run these read-only checks with paper credentials configured for the executable.
    .\DeepGreen.exe --paper-check
    .\DeepGreen.exe --check-options indicative AAPL,F
    .\DeepGreen.exe --screen-report
    .\DeepGreen.exe --paper-health
For independent desktop alerts if the scheduler stops, use a second terminal.
    .\DeepGreen.exe --watch-paper
For scheduled orders, Settings > Alpaca Paper offers local SEC passage review
and a separate pure alpha and MVO fallback when the local model is unavailable.
For manual orders, verify evidence and refresh prices. Inspect the order
quantity and limit before confirming any paper order. Only one long stock or option
position is allowed. Increases under Settings > Paper risk need confirmation.
Start full automation runs model signals, portfolio optimization and local briefs.
Scheduled orders also require Automatic mode and separate permission in Settings.
Verify working orders, partial fills and missed exits directly in Alpaca.

Build provenance
Built on Windows x64 ($rustcVer, commit $commit). See notices\.
"@
    Set-Content -LiteralPath (Join-Path $stage 'START_HERE.txt') -Value $startHere -Encoding UTF8

    $hashFiles = @(
        'DeepGreen.exe',
        'onnxruntime.dll',
        'Start-Paper.ps1',
        'Models\Tempus_tft\tft_20250628_122613_6d872b_fp8.onnx',
        'Models\Tempus_tft\v3.1\tempus_v3_1_t2_17.onnx',
        'Models\Tempus_tft\v3.1\manifest.json',
        'Models\Tempus_tft\v3.1\README.md',
        'Models\Tempus_tft\v3.2\tempus_v3_2_nextgen.onnx',
        'Models\Tempus_tft\v3.2\manifest.json',
        'Models\Tempus_tft\v3.2\README.md',
        'Models\Tempus_tft\onnx_bundle\config.yaml',
        'Models\Kronos-small.safetensors',
        'Models\Kronos-small.config.json',
        'Models\Kronos-Tokenizer-base\model.safetensors',
        'Models\Kronos-Tokenizer-base\config.json',
        'Models\chronos-bolt-small.safetensors',
        'Models\chronos-bolt-small.config.json'
    )
    if (Test-Path -LiteralPath (Join-Path $stage 'onnxruntime_providers_shared.dll') -PathType Leaf) {
        $hashFiles += 'onnxruntime_providers_shared.dll'
    }
    $sumLines = foreach ($rel in $hashFiles) {
        $h = (Get-FileHash -Path (Join-Path $stage $rel) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$h  $rel"
    }
    Set-Content -LiteralPath (Join-Path $stage 'SHA256SUMS.txt') -Value $sumLines -Encoding UTF8

    Compress-Archive -Path $stage -DestinationPath $zipOut -CompressionLevel Optimal
    Write-Host ''
    Write-Host "Packaged Windows release -> $zipOut"
    Get-FileHash -Path $zipOut -Algorithm SHA256
} finally {
    Pop-Location
}
