# Measures CPU and memory of running processes (default: every OpenRGB.exe and
# betterrgb-daemon.exe) over a window, plus the busiest threads of each OpenRGB.
#
#   powershell -ExecutionPolicy Bypass -File scripts\openrgb_cpu.ps1            # 20 s
#   powershell -ExecutionPolicy Bypass -File scripts\openrgb_cpu.ps1 -Secs 60
#   powershell -ExecutionPolicy Bypass -File scripts\openrgb_cpu.ps1 -Pids 1234,5678
#
# "cpu_one_core" is the share of one logical CPU (what Task Manager's Details tab shows
# multiplied by the CPU count); "cpu_machine" is the share of the whole machine. Windows
# accounts CPU time in 15.6 ms ticks, so use >= 20 s windows for sub-1% numbers.
# For a per-device / per-detector breakdown use `betterrgb-daemon --profile-openrgb`.
param([string]$Pids = "", [int]$Secs = 20)

$procs = if ($Pids) { $Pids -split ',' | ForEach-Object { Get-Process -Id ([int]$_) } }
         else { Get-Process -Name OpenRGB, betterrgb-daemon -ErrorAction SilentlyContinue }
if (-not $procs) { Write-Error "no OpenRGB / betterrgb-daemon process found"; exit 1 }

$cpu0 = @{}; $thr0 = @{}
foreach ($p in $procs) {
    $cpu0[$p.Id] = $p.TotalProcessorTime.TotalMilliseconds
    foreach ($t in $p.Threads) { try { $thr0["$($p.Id):$($t.Id)"] = $t.TotalProcessorTime.TotalMilliseconds } catch {} }
}
$t0 = Get-Date
Start-Sleep -Seconds $Secs
$el = ((Get-Date) - $t0).TotalMilliseconds
$n = [Environment]::ProcessorCount

foreach ($p in $procs) {
    $p.Refresh()
    $pct = ($p.TotalProcessorTime.TotalMilliseconds - $cpu0[$p.Id]) / $el * 100
    "{0,-18} pid={1,-6} cpu_one_core={2,6:N2}%  cpu_machine={3,5:N2}%  ws={4,5:N1} MB  private={5,5:N1} MB  threads={6}" -f `
        $p.Name, $p.Id, $pct, ($pct / $n), ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB), $p.Threads.Count
    if ($p.Name -eq 'OpenRGB') {
        $rows = foreach ($t in $p.Threads) {
            try {
                $d = $t.TotalProcessorTime.TotalMilliseconds - $thr0["$($p.Id):$($t.Id)"]
                [pscustomobject]@{ tid = $t.Id; pct = $d / $el * 100; state = "$($t.ThreadState)/$($t.WaitReason)" }
            } catch {}
        }
        $rows | Sort-Object pct -Descending | Select-Object -First 4 | ForEach-Object {
            "    thread {0,-6} {1,6:N2}%  {2}" -f $_.tid, $_.pct, $_.state
        }
    }
}
