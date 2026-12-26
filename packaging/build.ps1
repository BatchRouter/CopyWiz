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
    # A fresh Windows does not have the Visual C++ runtime, so the programs and copywiz.dll bring it along.
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    cargo clippy --locked --workspace --all-targets -- -D warnings
    cargo test --locked --release --target $Target
    cargo test --locked -p copywiz-desktop --profile desktop-dist --target $Target
    cargo build --locked -p copywiz-desktop --profile desktop-dist --target $Target
    cargo build --locked --profile dist-small -p copywiz-cli --target $Target
    cargo build --locked --release -p copywiz-ffi --target $Target
    # Whoever links copywiz.lib into a program picks the runtime there. With rlib it is compiled the same way as above.
    $env:RUSTFLAGS = $null
    cargo rustc --locked --release -p copywiz-ffi --target $Target --crate-type staticlib,rlib
}

$compiler = & "$env:BUILDWIZ/windows/install-compiler.ps1" -Destination "$env:RUNNER_TEMP/copywiz-inno"
./packaging/package.ps1 -Version $Version -Target $Target -Platform $System -OutDir dist -Compiler $compiler
./packaging/windows/test.ps1 -Version $Version -Platform $System -OutputDir dist
& "$env:BUILDWIZ/windows/window.ps1" "target/$Target/desktop-dist/copywiz-desktop.exe"
