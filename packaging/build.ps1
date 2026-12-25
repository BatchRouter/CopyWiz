# Test and build CopyWiz for one Windows system, then make its packages and check them. BuildWiz runs this.
param(
    [Parameter(Mandatory)] [string] $System,
    [Parameter(Mandatory)] [string] $Target,
    [Parameter(Mandatory)] [string] $Version
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

& {
    $PSNativeCommandUseErrorActionPreference = $true
    rustup component add clippy
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --release --target $Target
    cargo test --locked -p copywiz-desktop --profile desktop-dist --target $Target
    cargo build --locked -p copywiz-desktop --profile desktop-dist --target $Target
    cargo build --locked --profile dist-small -p copywiz-cli --target $Target
    cargo build --locked --release -p copywiz-ffi --target $Target
}

$compiler = & "$env:BUILDWIZ/windows/install-compiler.ps1" -Destination "$env:RUNNER_TEMP/copywiz-inno"
./packaging/package.ps1 -Version $Version -Target $Target -Platform $System -OutDir dist -Compiler $compiler
./packaging/windows/test.ps1 -Version $Version -Platform $System -OutputDir dist
