[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$Bundle,

    [Parameter(Mandatory)]
    [string]$OfficialExe
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$Bundle = (Resolve-Path -LiteralPath $Bundle).Path
$root = Split-Path $PSScriptRoot
$manifest = Get-Content -LiteralPath (Join-Path $Bundle 'manifest.json') -Raw | ConvertFrom-Json
$test = (New-Item -ItemType Directory -Path (Join-Path $root ".work/test-$([guid]::NewGuid())") -Force).FullName
$installation = (New-Item -ItemType Directory -Path (Join-Path $test 'Isolated copy')).FullName
$exe = Join-Path $installation 'zapfast.exe'
$cli = Join-Path $Bundle 'zapfast-patcher.exe'
Copy-Item -LiteralPath $OfficialExe -Destination $exe

function Assert-Hash([string]$Path, [string]$Expected) {
    if ((Get-FileHash -LiteralPath $Path).Hash -ne $Expected) {
        throw "Unexpected SHA-256 for $Path"
    }
}

function Invoke-Patcher(
    [string]$Command,
    [string]$ExpectedText,
    [switch]$Reject,
    [string]$Patcher = $cli
) {
    $lines = & $Patcher $Command --exe $exe 2>&1
    $status = $LASTEXITCODE
    $output = $lines -join [Environment]::NewLine
    if (($status -ne 0) -ne $Reject.IsPresent -or !$output.Contains($ExpectedText)) {
        throw "$Command returned $status. Expected '$ExpectedText'. Output: $output"
    }
}

$fixtures = [ordered]@{
    'settings.json' = '{"enter_sends":false,"check_for_updates":true}'
    'accounts.json' = '{"active":"1"}'
    'accounts/1/session.db' = 'synthetic session'
    'accounts/1/archive.db' = 'synthetic history'
    'accounts/1/media/example.jpg' = 'synthetic media'
}
$fixtureHashes = @{}
foreach ($item in $fixtures.GetEnumerator()) {
    $fixture = Join-Path $installation $item.Key
    New-Item -Path (Split-Path $fixture) -ItemType Directory -Force | Out-Null
    Set-Content -LiteralPath $fixture -Value $item.Value
    $fixtureHashes[$fixture] = (Get-FileHash $fixture).Hash
}

Assert-Hash $exe $manifest.original_sha256
Invoke-Patcher status 'Original executable.'
Invoke-Patcher restore 'Original executable.'
Invoke-Patcher apply 'Enhancements applied.'
Assert-Hash $exe $manifest.enhanced_sha256
Invoke-Patcher status 'Enhancements already applied.'
Invoke-Patcher apply 'Enhancements already applied.'
$backup = (Get-ChildItem -LiteralPath $installation -Filter '*.bak').FullName
Assert-Hash $backup $manifest.original_sha256

# Restore must require a verified backup and work with no delta file present.
$restoreBundle = (New-Item -ItemType Directory -Path (Join-Path $test 'restoration')).FullName
$restoreCli = Join-Path $restoreBundle 'zapfast-patcher.exe'
Copy-Item -LiteralPath $cli -Destination $restoreCli
Move-Item -LiteralPath $backup -Destination "$backup.saved"
Invoke-Patcher restore 'verified original backup' -Reject -Patcher $restoreCli
Assert-Hash $exe $manifest.enhanced_sha256
Set-Content -LiteralPath $backup -Value 'corrupted backup'
Invoke-Patcher restore 'Backup SHA-256 mismatch' -Reject -Patcher $restoreCli
Assert-Hash $exe $manifest.enhanced_sha256
Move-Item -LiteralPath "$backup.saved" -Destination $backup -Force
Invoke-Patcher restore 'Original executable restored.' -Patcher $restoreCli
Assert-Hash $exe $manifest.original_sha256

# A second apply may reuse the original backup. A corrupted delta is refused.
$badBundle = (New-Item -ItemType Directory -Path (Join-Path $test 'tampered bundle')).FullName
$badCli = Join-Path $badBundle 'zapfast-patcher.exe'
Copy-Item -LiteralPath $cli -Destination $badCli
Set-Content -LiteralPath (Join-Path $badBundle 'zapfast.delta') -Value 'invalid delta'
Invoke-Patcher apply 'Binary delta SHA-256 mismatch' -Reject -Patcher $badCli
Assert-Hash $exe $manifest.original_sha256

# Exercise default-path detection without invoking a real installed app.
$envPrevious = $env:LOCALAPPDATA
$defaultDir = (New-Item -ItemType Directory -Path (Join-Path $test 'local/Programs/ZapFast') -Force).FullName
Copy-Item -LiteralPath $exe -Destination $defaultDir
Push-Location $defaultDir
try {
    $env:LOCALAPPDATA = Join-Path $test 'local'
    $detected = & $cli status 2>&1
    # A workstation with a real installed copy will correctly require --exe.
    if (($LASTEXITCODE -ne 0 -and !("$detected".Contains('Several ZapFast installations'))) -or
        ($LASTEXITCODE -eq 0 -and !("$detected".Contains('Original executable.')))) {
        throw "Unexpected automatic detection response: $detected"
    }
} finally {
    $env:LOCALAPPDATA = $envPrevious
    Pop-Location
}

$busyFile = [IO.File]::Open($exe, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
try {
    Invoke-Patcher apply 'Replace ZapFast executable' -Reject
    Assert-Hash $exe $manifest.original_sha256
} finally {
    $busyFile.Dispose()
}
Invoke-Patcher apply 'Enhancements applied.'
Invoke-Patcher restore 'Original executable restored.'
Assert-Hash $exe $manifest.original_sha256
Add-Content -LiteralPath $exe -Value 'modified'
$modified = (Get-FileHash $exe).Hash
Invoke-Patcher apply 'Unsupported or modified executable' -Reject
Invoke-Patcher restore 'Unsupported or modified executable' -Reject
Assert-Hash $exe $modified
foreach ($fixture in $fixtureHashes.GetEnumerator()) {
    Assert-Hash $fixture.Key $fixture.Value
}
if (Get-ChildItem -LiteralPath $installation -Force | Where-Object {
    $_.Name -like '.zapfast-stage-*' -or $_.Name -eq '.zapfast-patcher.lock'
}) {
    throw 'Patcher left a staging file or lock.'
}
Write-Host 'Verified detection, apply, reapply, restore, and rejection on an isolated official copy.'
# The expected rejections above leave a nonzero $LASTEXITCODE, which GitHub's
# pwsh step wrapper would otherwise report as the step's exit code.
$global:LASTEXITCODE = 0
