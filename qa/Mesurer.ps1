param(
    [Parameter(Mandatory=$true)] [int]$ProcessId,
    [ValidateRange(1,120)] [int]$Samples = 10,
    [ValidateRange(0,120)] [int]$Warmup = 10,
    [string]$Label='RustFlix'
)
$ErrorActionPreference='Stop'
$cpuCount=[Environment]::ProcessorCount
$root=Get-Process -Id $ProcessId
$start=$root.StartTime
function Read-LumaMetrics {
    $root.Refresh()
    if ($root.HasExited -or $root.StartTime -ne $start) {throw 'Processus termine.'}
    $list=Get-CimInstance -Query 'SELECT ProcessId,ParentProcessId,Name FROM Win32_Process'
    $ids=@($ProcessId)
    do {
        $more=@($list | Where-Object { $_.ParentProcessId -in $ids -and $_.ProcessId -notin $ids } | Select-Object -ExpandProperty ProcessId)
        $ids+=$more
    } while ($more.Count -gt 0)
    $processes=@(Get-Process -Id $ids -ErrorAction SilentlyContinue)
    $resident=Get-CimInstance -Query 'SELECT IDProcess,WorkingSetPrivate FROM Win32_PerfFormattedData_PerfProc_Process' | Where-Object { $_.IDProcess -in $ids }
    if (!$resident) {throw 'Compteurs de memoire indisponibles.'}
    $cpu=@{}
    foreach($p in $processes){$cpu[[string]$p.Id]=$p.TotalProcessorTime.TotalSeconds}
    [pscustomobject]@{
        Clock=[Diagnostics.Stopwatch]::GetTimestamp()/[Diagnostics.Stopwatch]::Frequency
        CPU=$cpu
        Processes=$processes.Count
        WebView=@($processes | Where-Object ProcessName -eq 'msedgewebview2').Count
        ResidentMiB=[math]::Round(($resident | Measure-Object -Sum WorkingSetPrivate).Sum/1MB,2)
        PrivateMiB=[math]::Round(($processes | Measure-Object -Sum PrivateMemorySize64).Sum/1MB,2)
    }
}
Start-Sleep -Seconds $Warmup
$previous=Read-LumaMetrics
$results=foreach($i in 1..$Samples){
    Start-Sleep -Milliseconds 1000
    $now=Read-LumaMetrics
    $elapsed=$now.Clock-$previous.Clock
    $sum=0
    foreach($k in $now.CPU.Keys){if($previous.CPU.ContainsKey($k)){$sum+=$now.CPU[$k]-$previous.CPU[$k]}}
    [pscustomobject]@{
        Name=$Label; Sample=$i; Seconds=[Math]::Round($elapsed,3); Processes=$now.Processes
        WebView=$now.WebView; ResidentMiB=$now.ResidentMiB; PrivateMiB=$now.PrivateMiB
        CpuPercent=[Math]::Round(100*$sum/($elapsed*$cpuCount),4)
    }
    $previous=$now
}
if ($PSVersionTable.PSVersion.Major -lt 6) {
    $results | ConvertTo-Csv -NoTypeInformation
} else {
    $results | ConvertTo-Csv
}
