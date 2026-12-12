# Package CopyWiz for Windows: copywiz-<platform>.zip with both commands, the DLL, the import
# library, the static library, the header, README and licenses.
param(
    [Parameter(Mandatory)] [string] $Target,
    [Parameter(Mandatory)] [string] $Platform,
    [Parameter(Mandatory)] [string] $OutDir
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$cli = Join-Path $targetDir "$Target/dist-small"
$lib = Join-Path $targetDir "$Target/release"
$stage = Join-Path ([IO.Path]::GetTempPath()) "copywiz-pkg-$([Guid]::NewGuid())"
New-Item -ItemType Directory -Force (Join-Path $stage 'lib'), (Join-Path $stage 'include'), $OutDir | Out-Null
try {
    Copy-Item (Join-Path $cli 'copywiz.exe'), (Join-Path $cli 'cwz.exe') $stage
    Copy-Item (Join-Path $lib 'copywiz.dll'), (Join-Path $lib 'copywiz.dll.lib'), (Join-Path $lib 'copywiz.lib') (Join-Path $stage 'lib')
    Copy-Item (Join-Path $root 'crates/copywiz-ffi/include/copywiz.h') (Join-Path $stage 'include')
    Copy-Item (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE-MIT'), (Join-Path $root 'LICENSE-APACHE') $stage
    $zip = Join-Path (Resolve-Path $OutDir) "copywiz-$Platform.zip"
    if (Test-Path $zip) { Remove-Item $zip }
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
    Get-Item $zip | Select-Object Name, Length
} finally {
    Remove-Item -Recurse -Force $stage
}
