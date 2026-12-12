# How much Defender (MsMpEng) CPU does each tool's copy cost? Sums the process's CPU over the
# copy and the following idle seconds (to catch scans queued after the copy ended).
param(
    [string]$Src = "F:\zipline-bench\data\node\src",
    [string]$Dst = "F:\zipline-bench\dst\probe",
    [int]$Tail = 40,
    [string[]]$Only = @()
)
$zl = Join-Path $PSScriptRoot "bin\zl-v02i.exe"
$cwz = Join-Path $PSScriptRoot "bin\cwz-0.2.0.exe"
$runs = @(
    @{ n = "robocopy-mt8"; c = { robocopy $Src $Dst /E /COPY:DAT /DCOPY:DAT /R:0 /W:0 /NFL /NDL /NJH /NJS /NP /MT:8 | Out-Null } },
    @{ n = "zl-os-j8";     c = { & $zl copy -j 8 $Src $Dst | Out-Null } },
    @{ n = "zl-buf-j8";    c = { & $zl copy -j 8 --strategy buffered $Src $Dst | Out-Null } },
    @{ n = "robocopy-mt8"; c = { robocopy $Src $Dst /E /COPY:DAT /DCOPY:DAT /R:0 /W:0 /NFL /NDL /NJH /NJS /NP /MT:8 | Out-Null } },
    @{ n = "zl-buf-j8";    c = { & $zl copy -j 8 --strategy buffered $Src $Dst | Out-Null } },
    @{ n = "python-signed"; c = { python (Join-Path $PSScriptRoot "signed_probe.py") $Src $Dst | Out-Null } },
    # CopyFile2 (robocopy's API; likely the AV-cooperative NtCopyFileChunk path) vs CopyFileExW, and flags.
    @{ n = "cwz-cfx";      c = { & $cwz copy -j 8 $Src $Dst | Out-Null } },
    @{ n = "cwz-cf2";      c = { & $cwz copy -j 8 --copyfile2 $Src $Dst | Out-Null } },
    @{ n = "cwz-cf2-noads"; c = { & $cwz copy -j 8 --copyfile2 --copy-flags 0x8000 $Src $Dst | Out-Null } },
    @{ n = "cwz-cf2-nodac"; c = { & $cwz copy -j 8 --copyfile2 --copy-flags 0x2000000 $Src $Dst | Out-Null } },
    @{ n = "cwz-cf2-nooffload"; c = { & $cwz copy -j 8 --copyfile2 --copy-flags 0x40000 $Src $Dst | Out-Null } },
    @{ n = "cwz-cf2-j16";  c = { & $cwz copy -j 16 --copyfile2 $Src $Dst | Out-Null } }
)
if ($Only) { $runs = $runs | Where-Object { $Only -contains $_.n } }
foreach ($r in $runs) {
    if (Test-Path $Dst) { cmd /c "rd /s /q `"$Dst`"" }
    Start-Sleep -Seconds 20   # let earlier scans drain
    $job = Start-Job { param($n) (Get-Counter '\Process(MsMpEng)\% Processor Time' -SampleInterval 1 -MaxSamples $n).CounterSamples | ForEach-Object { $_.CookedValue } } -ArgumentList (60 + $Tail)
    Start-Sleep -Milliseconds 1500
    $t = Measure-Command { & $r.c }
    $samples = Receive-Job $job -Wait -AutoRemoveJob
    $cpu = ($samples | Measure-Object -Sum).Sum / 100   # % of one core per second -> core-seconds
    "{0,-14} wall {1,6:N2}s   Defender CPU {2,6:N1} core-s   (peak {3:N0}%)" -f $r.n, $t.TotalSeconds, $cpu, ($samples | Measure-Object -Maximum).Maximum
}
if (Test-Path $Dst) { cmd /c "rd /s /q `"$Dst`"" }
