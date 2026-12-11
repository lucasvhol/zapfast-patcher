[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$PSNativeCommandUseErrorActionPreference = $true
$root = Split-Path $PSScriptRoot
$pin = Get-Content (Join-Path $root 'upstream.json') -Raw | ConvertFrom-Json
if ($env:GITHUB_REF_TYPE -eq 'tag' -and
    $env:GITHUB_REF_NAME -notlike "zapfast-$($pin.tag)-patcher-*") {
    throw 'Release tag does not match the pinned upstream version.'
}
$target = 'x86_64-pc-windows-msvc'
$workspace = (New-Item -ItemType Directory -Path (Join-Path $root ".work/build-$([guid]::NewGuid())") -Force).FullName
$source = Join-Path $workspace 'upstream'
$archive = "zapfast-$($pin.tag)-$target.zip"
$download = Join-Path $workspace $archive
$upstreamUrl = 'https://github.com/crmne/zapfast'

Invoke-WebRequest "$upstreamUrl/releases/download/$($pin.tag)/$archive" -OutFile $download
if ((Get-FileHash $download).Hash -ne $pin.archiveSha256) {
    throw 'Official archive SHA-256 mismatch.'
}
Expand-Archive -LiteralPath $download -DestinationPath $workspace
$official = Join-Path $workspace "zapfast-$($pin.tag)-$target/zapfast.exe"
if ((Get-FileHash $official).Hash -ne $pin.executableSha256) {
    throw 'Official executable SHA-256 mismatch.'
}
git -c core.autocrlf=false clone --config core.autocrlf=false --depth 1 --branch $pin.tag "$upstreamUrl.git" $source
if ((git -C $source rev-parse HEAD) -ne $pin.commit) {
    throw 'Upstream source tag does not resolve to the pinned commit.'
}
$series = Join-Path $root "ports/$($pin.tag)"
$patches = @(Get-ChildItem -LiteralPath $series -Filter '*.patch' -File | Sort-Object Name)
if ($patches.Count -eq 0) {
    throw "No source patches found in $series."
}
for ($i = 0; $i -lt $patches.Count; $i++) {
    $patch = $patches[$i]
    $expectedPrefix = '{0:D2}-' -f ($i + 1)
    if (!$patch.Name.StartsWith($expectedPrefix, [StringComparison]::Ordinal)) {
        throw "Expected a $expectedPrefix patch, found $($patch.Name)."
    }
    git -C $source apply --check $patch.FullName
    git -C $source apply $patch.FullName
}

# Configure in a short target path. OpenSSL's vendored build can exceed
# Win32's legacy path limit inside deeply nested checkout directories.
$targetDir = Join-Path ([IO.Path]::GetTempPath()) "zf-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
Push-Location $source
try {
    cargo build --locked --release --target $target --target-dir $targetDir
    cargo test --locked --release --target $target --target-dir $targetDir --lib patcher_
    cargo test --locked --release --target $target --target-dir $targetDir --lib the_speed_chip_cycles_and_the_menu_offers_every_speed
    cargo test --locked --release --target $target --target-dir $targetDir --lib a_chat_keeps_its_own_voice_speed
    cargo test --locked --release --target $target --target-dir $targetDir --test update_flags
} finally {
    Pop-Location
}

$enhanced = Join-Path $targetDir "$target/release/zapfast.exe"
& (Join-Path $PSScriptRoot 'package-release.ps1') -OfficialExe $official -EnhancedExe $enhanced
