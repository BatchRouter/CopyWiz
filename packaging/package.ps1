# Package the desktop, both commands and the SDK as a Windows portable ZIP and per-user Setup.
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Target,
    [Parameter(Mandatory)] [ValidateSet('windows-x64', 'windows-arm64')] [string] $Platform,
    [Parameter(Mandatory)] [string] $OutDir,
    [Parameter(Mandatory)] [string] $Compiler
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
$cli = Join-Path $targetDir "$Target/dist-small"
$desktop = Join-Path $targetDir "$Target/desktop-dist/copywiz-desktop.exe"
$lib = Join-Path $targetDir "$Target/release"
$stage = [IO.Directory]::CreateDirectory((Join-Path ([IO.Path]::GetTempPath()) "copywiz-pkg-$([Guid]::NewGuid())"))
try {
    $package = $stage.FullName
    $output = (New-Item -ItemType Directory -Force -Path $OutDir).FullName
    New-Item -ItemType Directory -Path (Join-Path $package 'lib'), (Join-Path $package 'include') | Out-Null
    Copy-Item -LiteralPath (Join-Path $cli 'copywiz.exe'), (Join-Path $cli 'cwz.exe'), $desktop $package
    Copy-Item -LiteralPath (Join-Path $lib 'copywiz.dll'), (Join-Path $lib 'copywiz.dll.lib'), (Join-Path $lib 'copywiz.lib') (Join-Path $package 'lib')
    Copy-Item -LiteralPath (Join-Path $root 'crates/copywiz-ffi/include/copywiz.h') (Join-Path $package 'include')
    Copy-Item -LiteralPath (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE-MIT'), (Join-Path $root 'LICENSE-APACHE') $package
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'notices') -Recurse -Destination $package
    Compress-Archive -Path (Join-Path $package '*') -DestinationPath (Join-Path $output "copywiz-$Platform.zip") -Force

    $architecture = if ($Platform -eq 'windows-arm64') { 'arm64' } else { 'x64os' }
    & $Compiler "/DVersion=$Version" "/DPlatform=$Platform" "/DArchitecture=$architecture" "/DPackageDir=$package" "/DOutputDir=$output" (Join-Path $PSScriptRoot 'windows/setup.iss')
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup exited with status $LASTEXITCODE." }
} finally {
    $stage.Delete($true)
}
