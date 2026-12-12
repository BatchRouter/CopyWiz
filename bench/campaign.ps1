# Full benchmark campaign: 4 routes x 2 datasets.
# Phase 1 "solo": every tool alone, one after another (1 run each).
# Phase 2 "round": 5 full rounds, all tools, order shuffled every round.
# Source cache is evicted before every run, so HDD/NAS reads hit the real device.
param(
    [string]$Campaign = "home-2026-12-11",
    [int]$Rounds = 5,
    [string]$Ssd = (Join-Path $env:TEMP "copywiz-bench"),
    [string]$Hdd = "H:\copywiz-bench",
    [string]$Nas = "N:\copywiz-bench",
    # Resume support: parts already done, as "phase:route", e.g. "solo:SSD->HDD","solo:HDD->SSD"
    [string[]]$Skip = @()
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$env:CWZ_BIN = Join-Path $PSScriptRoot "bin\zl.exe"   # frozen v0.1 baseline (old name zipline/zl): rebuilds can't change a running campaign

$routes = @(
    @{ name = "SSD->HDD"; data = "$Ssd\data"; dst = "$Hdd\dst" },
    @{ name = "HDD->SSD"; data = "$Hdd\data"; dst = "$Ssd\dst" },
    @{ name = "SSD->NAS"; data = "$Ssd\data"; dst = "$Nas\dst" },
    @{ name = "NAS->SSD"; data = "$Nas\data"; dst = "$Ssd\dst" }
)

foreach ($phase in @(@{ mode = "solo"; reps = 1 }, @{ mode = "round"; reps = $Rounds })) {
    foreach ($r in $routes) {
        if ($Skip -contains "$($phase.mode):$($r.name)") { Write-Host "skip $($phase.mode) $($r.name)"; continue }
        Write-Host "`n######## $($phase.mode) $($r.name) $(Get-Date -Format s)"
        python bench.py run --campaign $Campaign --route $r.name --mode $phase.mode --reps $phase.reps `
            --data $r.data --dst $r.dst --datasets node movie --cache cold
        if ($LASTEXITCODE -ne 0) { throw "bench run failed: $($phase.mode) $($r.name)" }
    }
}
python bench.py report --campaign $Campaign --phase solo --out "results-$Campaign-solo.md" | Out-Null
python bench.py report --campaign $Campaign --phase round --out "results-$Campaign-round.md" | Out-Null
Write-Host "`nDONE $(Get-Date -Format s)"
