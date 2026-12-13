# Small-file copy to a network share: CopyWiz thread counts against robocopy /MT, interleaved.
param(
    [Parameter(Mandatory)][string]$Src,
    [Parameter(Mandatory)][string]$Dst,      # a scratch folder on the share; deleted between runs
    [Parameter(Mandatory)][string]$Cwz,
    [int[]]$Threads = @(8, 16, 32, 64),
    [int[]]$Mt = @(8, 32, 64),
    [int]$Rounds = 2
)
$files = (Get-ChildItem $Src -Recurse -File | Measure-Object).Count
$runs = @()
foreach ($j in $Threads) { $runs += [pscustomobject]@{ Name = "cwz -j $j"; Kind = 'cwz'; N = $j } }
foreach ($m in $Mt) { $runs += [pscustomobject]@{ Name = "robocopy /MT:$m"; Kind = 'robo'; N = $m } }
for ($round = 1; $round -le $Rounds; $round++) {
    foreach ($r in ($runs | Get-Random -Count $runs.Count)) {
        cmd /c "rd /s /q `"$Dst`"" 2>$null
        Start-Sleep -Seconds 3
        $t = Measure-Command {
            if ($r.Kind -eq 'cwz') { & $Cwz copy -j $r.N $Src $Dst | Out-Null }
            else { robocopy $Src $Dst /E /COPY:DAT /DCOPY:DAT "/MT:$($r.N)" /R:0 /W:0 /NFL /NDL /NJH /NJS /NP | Out-Null }
        }
        $got = (Get-ChildItem $Dst -Recurse -File -ErrorAction SilentlyContinue | Measure-Object).Count
        "round {0}  {1,-16} {2,7:N2}s  {3,5:N1} ms/file  files {4}/{5}" -f $round, $r.Name, $t.TotalSeconds, (1000 * $t.TotalSeconds / $files), $got, $files
    }
}
cmd /c "rd /s /q `"$Dst`"" 2>$null
