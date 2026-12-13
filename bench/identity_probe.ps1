# Does Defender's per-file cost follow the copying program's signature?
# Compares Microsoft-signed robocopy with a byte-identical copy whose signature is broken by one
# appended byte (same code, same calls, unsigned), and with CopyWiz. Defender CPU is summed over
# the copy plus a tail, as in defender_probe.ps1.
param(
    [Parameter(Mandatory)][string]$Unsigned,   # path to the unsigned robocopy copy
    [Parameter(Mandatory)][string]$Cwz,
    [string]$Src = "F:\zipline-bench\data\node\src",
    [string]$Dst = "F:\zipline-bench\dst\probe",
    [int]$Tail = 40,
    [int]$Rounds = 2
)
$robo = @('/E', '/COPY:DAT', '/DCOPY:DAT', '/R:0', '/W:0', '/NFL', '/NDL', '/NJH', '/NJS', '/NP', '/MT:8')
$runs = @(
    @{ n = "robocopy (signed)";     c = { & robocopy $Src $Dst @robo | Out-Null } },
    @{ n = "robocopy copy (unsigned)"; c = { & $Unsigned $Src $Dst @robo | Out-Null } },
    @{ n = "cwz -j 8 (unsigned)";   c = { & $Cwz copy -j 8 $Src $Dst | Out-Null } }
)
for ($round = 1; $round -le $Rounds; $round++) {
    foreach ($r in ($runs | Get-Random -Count $runs.Count)) {
        if (Test-Path $Dst) { cmd /c "rd /s /q `"$Dst`"" }
        Start-Sleep -Seconds 20
        $job = Start-Job { param($n) (Get-Counter '\Process(MsMpEng)\% Processor Time' -SampleInterval 1 -MaxSamples $n).CounterSamples | ForEach-Object { $_.CookedValue } } -ArgumentList (60 + $Tail)
        Start-Sleep -Milliseconds 1500
        $t = Measure-Command { & $r.c }
        $samples = Receive-Job $job -Wait -AutoRemoveJob
        $files = (Get-ChildItem $Dst -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object).Count
        "round {0}  {1,-26} wall {2,6:N2}s   Defender CPU {3,6:N1} core-s   files {4}" -f $round, $r.n, $t.TotalSeconds, (($samples | Measure-Object -Sum).Sum / 100), $files
    }
}
if (Test-Path $Dst) { cmd /c "rd /s /q `"$Dst`"" }
