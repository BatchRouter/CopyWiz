[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string] $Platform,
    [Parameter(Mandatory)] [string] $OutputDir,
    [switch] $PortableOnly
)

$ErrorActionPreference = 'Stop'
$output = (Resolve-Path -LiteralPath $OutputDir).Path
$root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$scratch = [IO.Directory]::CreateDirectory((Join-Path ([IO.Path]::GetTempPath()) "copywiz-test-$([Guid]::NewGuid())"))
$fixture = Join-Path $scratch.FullName 'source'
$installDir = Join-Path $env:LOCALAPPDATA 'Programs\CopyWiz'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'CopyWiz.lnk'
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{BF582844-C963-4D09-95E0-FD68F878E115}_is1'
$uninstaller = Join-Path $installDir 'unins000.exe'
$arguments = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
$archive = "copywiz-$Platform.zip"
$payload = @('copywiz.exe', 'cwz.exe', 'copywiz-desktop.exe', 'README.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'include/copywiz.h', 'lib/copywiz.dll', 'lib/copywiz.dll.lib', 'lib/copywiz.lib')
$fontNotices = Get-ChildItem -LiteralPath (Join-Path $root 'packaging/notices') -File
$payload += @($fontNotices | ForEach-Object { "notices/$($_.Name)" })

function Assert-CopyWiz([string] $Directory) {
    foreach ($name in 'copywiz.exe', 'cwz.exe') {
        $reportedVersion = & (Join-Path $Directory $name) --version
        if ($LASTEXITCODE -ne 0 -or $reportedVersion -ne "copywiz $Version") {
            throw "Unexpected version from $Directory/$name."
        }
    }
    $reportedDesktop = & (Join-Path $Directory 'cwz.exe') desktop --version
    if ($LASTEXITCODE -ne 0 -or $reportedDesktop -ne "copywiz-desktop $Version") {
        throw "The desktop executable could not be found beside cwz or reported the wrong version."
    }
    $destination = Join-Path $scratch.FullName ([Guid]::NewGuid().ToString())
    & (Join-Path $Directory 'cwz.exe') copy --verify $fixture $destination
    if ($LASTEXITCODE -ne 0 -or (Get-Content -Raw (Join-Path $destination 'sample.txt')) -ne 'CopyWiz') {
        throw "The CopyWiz CLI in $Directory failed to verify a copy."
    }
}

function Get-RawUserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    if ($null -eq $key) { return }
    try {
        $path = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')
        if ($null -ne $path) {
            [pscustomobject]@{ Value = $path; Kind = $key.GetValueKind('Path') }
        }
    } finally {
        $key.Dispose()
    }
}

try {
    New-Item -ItemType Directory -Path $fixture | Out-Null
    [IO.File]::WriteAllText((Join-Path $fixture 'sample.txt'), 'CopyWiz')
    $portable = Join-Path $scratch.FullName 'portable'
    $zip = Join-Path $output $archive
    Expand-Archive -LiteralPath $zip -DestinationPath $portable
    $hashes = @{}
    foreach ($name in $payload) {
        $hashes[$name] = (Get-FileHash -LiteralPath (Join-Path $portable $name) -Algorithm SHA256).Hash
    }
    foreach ($notice in $fontNotices) {
        if ($hashes["notices/$($notice.Name)"] -ne (Get-FileHash -LiteralPath $notice.FullName).Hash) {
            throw "Packaged font notice $($notice.Name) differs from its source."
        }
    }
    $needsRuntime = Get-ChildItem -LiteralPath $portable -Recurse -File |
        Where-Object Extension -In '.exe', '.dll' | Select-String -SimpleMatch 'vcruntime140', 'msvcp140' -List
    if ($needsRuntime) { throw "A fresh Windows cannot start these, the Visual C++ runtime is missing: $($needsRuntime.Filename)" }
    Assert-CopyWiz $portable

    # Serve this job's archive from a temporary fixture to exercise the published script.
    $installer = $env:APP_INSTALL_PS1
    if (-not $installer) { throw 'Set APP_INSTALL_PS1 to install.ps1, made with: python BuildWiz/scripts/app.py scripts target/scripts' }
    $fixtureManifest = Join-Path $scratch.FullName 'SHA256SUMS'
    $fixtureZip = $zip
    $fixtureBase = "https://github.com/BatchRouter/CopyWiz/releases/download/v$Version"
    $zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
    "$zipHash  $archive" | Set-Content -LiteralPath $fixtureManifest -Encoding ascii
    function Invoke-WebRequest {
        param([switch] $UseBasicParsing, [string] $Uri, [string] $OutFile)
        switch ($Uri) {
            "$fixtureBase/SHA256SUMS" { Copy-Item -LiteralPath $fixtureManifest -Destination $OutFile }
            "$fixtureBase/$archive" { Copy-Item -LiteralPath $fixtureZip -Destination $OutFile }
            default { throw "Unexpected install URL: $Uri" }
        }
    }
    $scriptInstall = Join-Path $scratch.FullName 'script install'
    & $installer -Version "v$Version" -InstallDir $scriptInstall -NoPathUpdate
    Assert-CopyWiz $scriptInstall
    ('0' * 64) + "  $archive" | Set-Content -LiteralPath $fixtureManifest -Encoding ascii
    try {
        & $installer -Version "v$Version" -InstallDir $scriptInstall -NoPathUpdate
        throw 'The PowerShell installer accepted a bad checksum.'
    } catch {
        if ($_.Exception.Message -notlike "Checksum mismatch for $archive.*") { throw }
    }
    Assert-CopyWiz $scriptInstall
    if ($PortableOnly) { return }

    $originalPath = Get-RawUserPath
    if ((Test-Path -LiteralPath $installDir) -or (Test-Path -LiteralPath $uninstallKey) -or
        (Test-Path -LiteralPath $shortcut) -or
        ($originalPath.Value -split ';') -contains $installDir) {
        throw 'Run this smoke test in a disposable Windows profile with no CopyWiz installation.'
    }

    "$zipHash  $archive" | Set-Content -LiteralPath $fixtureManifest -Encoding ascii
    $environment = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try {
        $environment.SetValue('Path', '%USERPROFILE%\copywiz-test', [Microsoft.Win32.RegistryValueKind]::ExpandString)
        foreach ($attempt in 1, 2) {
            & $installer -Version "v$Version" -InstallDir $scriptInstall
            $path = Get-RawUserPath
            if ($path.Value -cnotmatch '^%USERPROFILE%\\copywiz-test;[^;]+\\script install$' -or $path.Kind -ne 'ExpandString') {
                throw 'The PowerShell installer must add one entry without expanding variables in the user PATH.'
            }
        }
    } finally {
        if ($originalPath) {
            $environment.SetValue('Path', $originalPath.Value, $originalPath.Kind)
        } else {
            $environment.DeleteValue('Path', $false)
        }
        $environment.Dispose()
    }

    try {
        $setup = Join-Path $output "copywiz-$Platform-setup.exe"
        $expectedPath = if ($originalPath.Value) { "$($originalPath.Value);$installDir" } else { $installDir }
        foreach ($attempt in 1, 2) {
            $process = Start-Process -FilePath $setup -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
            if ($process.ExitCode -ne 0) { throw "Setup exited with status $($process.ExitCode)." }
            foreach ($name in $payload) {
                if ((Get-FileHash -LiteralPath (Join-Path $installDir $name) -Algorithm SHA256).Hash -ne $hashes[$name]) {
                    throw "Installed $name differs from the portable build."
                }
            }
            Assert-CopyWiz $installDir
            if (-not (Test-Path -LiteralPath $shortcut -PathType Leaf)) { throw 'CopyWiz Start menu shortcut is missing.' }
            $shell = New-Object -ComObject WScript.Shell
            if ($shell.CreateShortcut($shortcut).TargetPath -ne (Join-Path $installDir 'copywiz-desktop.exe')) {
                throw 'The CopyWiz Start menu shortcut must launch the desktop executable.'
            }
            $path = Get-RawUserPath
            if ($path.Value -cne $expectedPath -or ($originalPath -and $path.Kind -ne $originalPath.Kind)) {
                throw 'Setup must add one CopyWiz entry while preserving the original user PATH and its registry type.'
            }
            $registration = Get-ItemProperty -LiteralPath $uninstallKey
            if ($registration.DisplayVersion -ne $Version -or $registration.Publisher -ne 'BatchRouter') {
                throw 'Unexpected CopyWiz uninstall registration.'
            }
        }
    } finally {
        if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
            $removed = Start-Process -FilePath $uninstaller -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
            if ($removed.ExitCode -ne 0) { throw "Uninstaller exited with status $($removed.ExitCode)." }
            foreach ($name in $payload) {
                if (Test-Path -LiteralPath (Join-Path $installDir $name)) { throw "Uninstall left the installed $name." }
            }
            if (Test-Path -LiteralPath $shortcut) { throw 'Uninstall left the CopyWiz Start menu shortcut.' }
            $path = Get-RawUserPath
            if ((Test-Path -LiteralPath $uninstallKey) -or $path.Value -cne $originalPath.Value -or
                $path.Kind -ne $originalPath.Kind) {
                throw 'Uninstall must remove its registration and restore the original user PATH.'
            }
        }
    }
} finally {
    $scratch.Delete($true)
}
