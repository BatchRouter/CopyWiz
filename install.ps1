# Install CopyWiz (copywiz.exe + cwz.exe) for the current user on Windows x64.
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 [-Version v0.2.0]
[CmdletBinding()]
param(
    [ValidatePattern('^v[0-9]+\.[0-9]+\.[0-9]+$')]
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$architecture = $env:PROCESSOR_ARCHITEW6432
if (-not $architecture) { $architecture = $env:PROCESSOR_ARCHITECTURE }
if ($architecture -ne 'AMD64') { throw 'This installer requires x64 Windows.' }

$base = 'https://github.com/Linkek/CopyWiz/releases'
$source = if ($Version) { "$base/download/$Version" } else { "$base/latest/download" }
$asset = 'copywiz-windows-x64.zip'
$scratch = [IO.Directory]::CreateDirectory((Join-Path ([IO.Path]::GetTempPath()) "copywiz-$([Guid]::NewGuid())"))

try {
    $ProgressPreference = 'SilentlyContinue'
    $zip = Join-Path $scratch $asset
    $manifest = Join-Path $scratch 'SHA256SUMS'
    Invoke-WebRequest -UseBasicParsing -Uri "$source/SHA256SUMS" -OutFile $manifest
    Invoke-WebRequest -UseBasicParsing -Uri "$source/$asset" -OutFile $zip

    $linePattern = '^([a-fA-F0-9]{64}) [ *]' + [regex]::Escape($asset) + '$'
    $hashes = @(foreach ($line in [IO.File]::ReadAllLines($manifest)) { if ($line -match $linePattern) { $Matches[1] } })
    if ($hashes.Count -ne 1 -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $hashes[0]) {
        throw 'The CopyWiz download failed SHA-256 verification.'
    }

    $installDir = Join-Path $env:LOCALAPPDATA 'Programs\CopyWiz'
    foreach ($exe in 'copywiz.exe', 'cwz.exe') {
        $existing = Join-Path $installDir $exe
        if ((Test-Path -LiteralPath $existing) -and -not ((& $existing --version) -match '^copywiz ')) {
            throw "An unrelated program already exists at $existing."
        }
    }
    $unpacked = Join-Path $scratch 'pkg'
    Expand-Archive -LiteralPath $zip -DestinationPath $unpacked
    New-Item -ItemType Directory -Force $installDir | Out-Null
    Copy-Item -Recurse -Force (Join-Path $unpacked '*') $installDir

    # Put the install folder on this user's PATH (persistently and for this session).
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $installDir) {
        [Environment]::SetEnvironmentVariable('Path', ((@($userPath, $installDir) | Where-Object { $_ }) -join ';'), 'User')
    }
    if (($env:Path -split ';') -notcontains $installDir) { $env:Path += ";$installDir" }
    Write-Output "CopyWiz $((& (Join-Path $installDir 'copywiz.exe') --version) -replace '^copywiz ','') is installed in $installDir."
    Write-Output 'Open a new terminal and try: cwz --help'
} finally {
    $scratch.Delete($true)
}
