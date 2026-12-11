[CmdletBinding()]
param(
    [ValidateSet('Apply', 'Restore', 'Status')]
    [string]$Action = 'Apply',

    [string]$ZapFastExe
)

$ErrorActionPreference = 'Stop'
$patcher = Join-Path $PSScriptRoot 'zapfast-patcher.exe'
$patcherArgs = @($Action.ToLowerInvariant())
if ($ZapFastExe) {
    $patcherArgs += '--exe', $ZapFastExe
}
& $patcher @patcherArgs
exit $LASTEXITCODE
