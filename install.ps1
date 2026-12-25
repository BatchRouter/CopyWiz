# Install the CopyWiz desktop and terminal commands for the current user on Windows x64 or arm64.
#
# Easiest (works whatever your PowerShell execution policy is):
#   irm https://batchrouter.github.io/CopyWiz/install.ps1 | iex
# A specific version:
#   & ([scriptblock]::Create((irm https://batchrouter.github.io/CopyWiz/install.ps1))) -Version v0.4.0
# From a downloaded copy of this file:
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1
#
# Options (or environment variables, for the irm | iex form):
#   -Version vX.Y.Z      COPYWIZ_VERSION        default: latest release
#   -InstallDir PATH     COPYWIZ_INSTALL_DIR    default: %LOCALAPPDATA%\Programs\CopyWiz
#   -NoPathUpdate        COPYWIZ_NO_PATH_UPDATE=1   don't add the folder to your user PATH
[CmdletBinding()]
param(
    [string] $Version = $env:COPYWIZ_VERSION,
    [string] $InstallDir = $env:COPYWIZ_INSTALL_DIR,
    [switch] $NoPathUpdate = ($env:COPYWIZ_NO_PATH_UPDATE -eq '1')
)

# Everything runs in its own scope, so `irm | iex` leaves your session's settings alone.
& {
    param([string] $Version, [string] $InstallDir, [bool] $NoPathUpdate)
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'

    if ($Version -and $Version -notmatch '\Av[0-9]+\.[0-9]+\.[0-9]+\z') { throw "Use a release tag in vX.Y.Z format (got '$Version')." }
    $architecture = $env:PROCESSOR_ARCHITEW6432
    if (-not $architecture) { $architecture = $env:PROCESSOR_ARCHITECTURE }
    $asset = switch ($architecture) {
        'AMD64' { 'copywiz-windows-x64.zip' }
        'ARM64' { 'copywiz-windows-arm64.zip' }
        default { throw 'This installer requires x64 or arm64 Windows.' }
    }
    if (-not $InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\CopyWiz' }
    $InstallDir = [IO.Path]::GetFullPath($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir))

    $base = 'https://github.com/BatchRouter/CopyWiz/releases'
    $source = if ($Version) { "$base/download/$Version" } else { "$base/latest/download" }
    # .FullName: on Windows PowerShell 5.1 a DirectoryInfo turns into just its *name* when used as a path.
    $scratchInfo = [IO.Directory]::CreateDirectory((Join-Path ([IO.Path]::GetTempPath()) "copywiz-$([Guid]::NewGuid())"))
    $scratch = $scratchInfo.FullName
    $originalSecurityProtocol = [Net.ServicePointManager]::SecurityProtocol
    try {
        # Windows PowerShell 5.1 on older systems may not offer TLS 1.2 by default.
        [Net.ServicePointManager]::SecurityProtocol = $originalSecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        $zip = Join-Path $scratch $asset
        $manifest = Join-Path $scratch 'SHA256SUMS'
        Invoke-WebRequest -UseBasicParsing -Uri "$source/SHA256SUMS" -OutFile $manifest
        Invoke-WebRequest -UseBasicParsing -Uri "$source/$asset" -OutFile $zip

        $linePattern = '^([a-fA-F0-9]{64}) [ *]' + [regex]::Escape($asset) + '$'
        $hashes = @(foreach ($line in [IO.File]::ReadAllLines($manifest)) { if ($line -cmatch $linePattern) { $Matches[1] } })
        if ($hashes.Count -ne 1 -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $hashes[0]) {
            throw 'The CopyWiz download failed SHA-256 verification.'
        }

        $unpacked = Join-Path $scratch 'pkg'
        Expand-Archive -LiteralPath $zip -DestinationPath $unpacked
        $executables = [ordered]@{
            'copywiz.exe' = '^copywiz '
            'cwz.exe' = '^copywiz '
        }
        $desktop = Test-Path -LiteralPath (Join-Path $unpacked 'copywiz-desktop.exe') -PathType Leaf
        if ($desktop) { $executables['copywiz-desktop.exe'] = '^copywiz-desktop ' }
        foreach ($exe in $executables.Keys) {
            $existing = Join-Path $InstallDir $exe
            if (Test-Path -LiteralPath $existing) {
                # The pipeline makes PowerShell wait for stdout from the Windows GUI executable.
                $reported = & $existing --version | Out-String
                if ($LASTEXITCODE -ne 0 -or $reported -notmatch $executables[$exe]) {
                    throw "An unrelated program already exists at $existing."
                }
            }
        }
        New-Item -ItemType Directory -Force $InstallDir | Out-Null
        Copy-Item -Recurse -Force (Join-Path $unpacked '*') $InstallDir
        # Downloaded files carry the "from the internet" mark; these were verified above.
        Get-ChildItem -LiteralPath $InstallDir -Recurse -File | Unblock-File

        if (-not $NoPathUpdate) {
            # Through the registry: [Environment] would replace %VARIABLES% in your PATH with their current values.
            $environment = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
            try {
                $userPath = [string] $environment.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
                $present = $userPath -split ';' | Where-Object {
                    [Environment]::ExpandEnvironmentVariables($_.Trim().Trim('"')).TrimEnd('\') -ieq $InstallDir.TrimEnd('\')
                }
                if (-not $present) {
                    $newPath = if ($userPath) { "$($userPath.TrimEnd(';'));$InstallDir" } else { $InstallDir }
                    $kind = if ($environment.GetValueNames() -icontains 'Path') {
                        $environment.GetValueKind('Path')
                    } else {
                        [Microsoft.Win32.RegistryValueKind]::ExpandString
                    }
                    $environment.SetValue('Path', $newPath, $kind)
                }
            } finally {
                $environment.Dispose()
            }
            if (-not $present) {
                # Tell running programs, so new terminals see the change.
                Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class CopyWizShell {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr SendMessageTimeout(IntPtr window, uint message, UIntPtr wparam,
        string lparam, uint flags, uint timeout, out UIntPtr result);
}
"@
                $result = [UIntPtr]::Zero
                [CopyWizShell]::SendMessageTimeout([IntPtr]0xffff, 0x001a, [UIntPtr]::Zero,
                    'Environment', 2, 1000, [ref]$result) | Out-Null
            }
            if (($env:Path -split ';') -notcontains $InstallDir) { $env:Path += ";$InstallDir" }
        }
        $installed = (& (Join-Path $InstallDir 'copywiz.exe') --version) -replace '^copywiz ', ''
        Write-Host "CopyWiz $installed is installed in $InstallDir."
        if ($NoPathUpdate) { Write-Host "Run it as: & '$InstallDir\cwz.exe' --help" } else { Write-Host 'Try: cwz --help  (new terminals find it automatically)' }
        if ($desktop) {
            if ($NoPathUpdate) { Write-Host "Open the desktop with: & '$InstallDir\cwz.exe' desktop" }
            else { Write-Host 'Open the desktop with: cwz desktop' }
        }
    } finally {
        [Net.ServicePointManager]::SecurityProtocol = $originalSecurityProtocol
        $scratchInfo.Delete($true)
    }
} $Version $InstallDir ([bool]$NoPathUpdate)
