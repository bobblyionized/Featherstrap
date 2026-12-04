# Manual test helper: average GPU (3D engines) and CPU load over a few seconds.
#   powershell -File measure.ps1 -Seconds 6 -Names fs-overlay-demo,moving-bar,dwm
# Prints the whole-system GPU 3D load, the share of each named process, and system CPU.
param([int]$Seconds = 6, [string[]]$Names = @('fs-overlay-demo', 'moving-bar', 'dwm'))

$ids = @{}
$Names = @($Names | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
foreach ($name in $Names) {
    $ids[$name] = @(Get-Process -Name $name -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
}
$samples = Get-Counter -Counter '\GPU Engine(*engtype_3D)\Utilization Percentage', '\Processor Information(_Total)\% Processor Utility' `
    -SampleInterval 1 -MaxSamples $Seconds -ErrorAction SilentlyContinue
$total = 0.0; $cpu = 0.0; $per = @{}
foreach ($name in $Names) { $per[$name] = 0.0 }
foreach ($sample in $samples) {
    foreach ($c in $sample.CounterSamples) {
        if ($c.Path -like '*processor information*') { $cpu += $c.CookedValue; continue }
        $total += $c.CookedValue
        foreach ($name in $Names) {
            foreach ($id in $ids[$name]) {
                if ($c.InstanceName -like "pid_$($id)_*") { $per[$name] += $c.CookedValue }
            }
        }
    }
}
$n = [math]::Max(1, @($samples).Count)
$line = "gpu_total={0:N1}%" -f ($total / $n)
foreach ($name in $Names) { $line += " {0}={1:N1}%" -f $name, ($per[$name] / $n) }
$line += " cpu_system={0:N0}% samples={1}" -f ($cpu / $n), $n
Write-Output $line
