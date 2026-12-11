[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string]$OfficialExe,

    [Parameter(Mandatory)]
    [string]$EnhancedExe
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path $PSScriptRoot
$pin = Get-Content (Join-Path $root 'upstream.json') -Raw | ConvertFrom-Json
$target = 'x86_64-pc-windows-msvc'
$official = (Resolve-Path -LiteralPath $OfficialExe).Path
$enhanced = (Resolve-Path -LiteralPath $EnhancedExe).Path
$bundle = (New-Item -ItemType Directory -Path (Join-Path $root ".work/bundle-$([guid]::NewGuid())") -Force).FullName
$dist = (New-Item -ItemType Directory -Path (Join-Path $root 'dist') -Force).FullName
$filename = "zapfast-patcher-$($pin.tag)-windows-x64.zip"
$previousManifest = $env:ZAPFAST_PATCH_MANIFEST

Push-Location $root
try {
    $env:ZAPFAST_PATCH_MANIFEST = $null
    cargo build --locked --release --target $target --features generator
    $patcher = Join-Path $root "target/$target/release/zapfast-patcher.exe"
    & $patcher create $official $enhanced $bundle ($pin.tag.Substring(1)) $pin.executableSha256
    if ($LASTEXITCODE -ne 0) {
        throw 'Delta generation failed.'
    }

    $env:ZAPFAST_PATCH_MANIFEST = Get-Content (Join-Path $bundle 'manifest.json') -Raw
    cargo build --locked --release --target $target
    Copy-Item -LiteralPath $patcher -Destination $bundle
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'ZapFast-Patch.ps1') -Destination $bundle
    Copy-Item -LiteralPath (Join-Path $root 'README.md') -Destination $bundle
    Copy-Item -LiteralPath (Join-Path $root 'licenses') -Destination $bundle -Recurse

    & (Join-Path $PSScriptRoot 'test-release.ps1') -Bundle $bundle -OfficialExe $official
    $zip = Join-Path $dist $filename
    Compress-Archive -Path (Join-Path $bundle '*') -DestinationPath $zip -Force
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    "$hash  $filename" | Set-Content -LiteralPath (Join-Path $dist 'SHA256SUMS.txt') -Encoding ascii
    Write-Host "Verified bundle: $zip"
} finally {
    $env:ZAPFAST_PATCH_MANIFEST = $previousManifest
    Pop-Location
}
