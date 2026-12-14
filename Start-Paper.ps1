# Optional, interactive launch for one local user. Defaults to read-only.
[CmdletBinding()]
param(
    [ValidateSet('Monitor', 'Confirm', 'Automatic')]
    [string]$Mode = 'Monitor',
    [string]$DataPath = (Join-Path $env:LOCALAPPDATA 'DeepGreen'),
    [switch]$Headless
)
$ErrorActionPreference = 'Stop'
$program = Join-Path $PSScriptRoot 'target\release\DeepGreen.exe'
if (-not (Test-Path -LiteralPath $program -PathType Leaf)) {
    $program = Join-Path $PSScriptRoot 'DeepGreen.exe'
}
if (-not (Test-Path -LiteralPath $program -PathType Leaf)) {
    throw 'Build DeepGreen or place this script beside DeepGreen.exe.'
}
$keys = Get-Credential -Message 'Use the Alpaca PAPER key ID for user name and the PAPER secret for password.'
if (-not $keys) { throw 'No credentials supplied' }
$vars = @('DG_ALPACA_PAPER_KEY','DG_ALPACA_PAPER_SECRET','DG_PAPER_ORDERS','DG_PAPER_AUTOMATION')
$original = @{}
foreach ($name in $vars) {
    $original[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    $env:DG_ALPACA_PAPER_KEY = $keys.UserName
    $env:DG_ALPACA_PAPER_SECRET = $keys.GetNetworkCredential().Password
    $env:DG_PAPER_ORDERS = if ($Mode -eq 'Monitor') { '0' } else { '1' }
    $env:DG_PAPER_AUTOMATION = if ($Mode -eq 'Automatic') { '1' } else { '0' }
    $options = @('--data', $DataPath)
    if ($Headless) { $options += '--headless' }
    & $program @options
    if ($LASTEXITCODE -ne 0) { throw "DeepGreen exited with code $LASTEXITCODE" }
} finally {
    foreach ($name in $vars) {
        [Environment]::SetEnvironmentVariable($name, $original[$name], 'Process')
    }
    Remove-Variable keys, original -ErrorAction SilentlyContinue
}
