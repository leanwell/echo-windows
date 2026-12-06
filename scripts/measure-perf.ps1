param(
    [string]$Scenario = "ad-hoc",
    [int]$DurationSeconds = 60,
    [int]$IntervalSeconds = 2,
    [string]$ProcessName = "echo",
    [switch]$AppendToDoc
)

$ErrorActionPreference = "Stop"

$proc = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $proc) {
    Write-Error "Process '$ProcessName' is not running. Launch Echo first and re-run this script."
    exit 1
}

$targetPid = $proc.Id
$logicalCores = [Environment]::ProcessorCount
$sampleCount = [Math]::Max(1, [Math]::Floor($DurationSeconds / [Math]::Max(1, $IntervalSeconds)))

Write-Host ("Sampling '{0}' (PID {1}) for {2}s every {3}s ({4} samples)..." -f $ProcessName, $targetPid, $DurationSeconds, $IntervalSeconds, $sampleCount)

function Get-GpuMetricsForPid {
    param([int]$TargetPid)
    $dedicatedMb = $null
    $sharedMb = $null
    $gpuUtilPct = $null

    try {
        $memCounters = Get-Counter -Counter @(
            "\GPU Process Memory(*)\Dedicated Usage",
            "\GPU Process Memory(*)\Shared Usage"
        ) -ErrorAction Stop
        $pidPattern = "pid_$TargetPid`_"
        $dedSum = 0.0
        $shSum = 0.0
        $matched = $false
        foreach ($s in $memCounters.CounterSamples) {
            if ($s.InstanceName -like "*$pidPattern*") {
                $matched = $true
                if ($s.Path -like "*Dedicated Usage*") { $dedSum += $s.CookedValue }
                elseif ($s.Path -like "*Shared Usage*") { $shSum += $s.CookedValue }
            }
        }
        if ($matched) {
            $dedicatedMb = [Math]::Round($dedSum / 1MB, 2)
            $sharedMb = [Math]::Round($shSum / 1MB, 2)
        }
    } catch {
        # Counter may be unavailable in some VMs / driver configurations
    }

    try {
        $engCounters = Get-Counter -Counter "\GPU Engine(*)\Utilization Percentage" -ErrorAction Stop
        $pidPattern = "pid_$TargetPid`_"
        $utilSum = 0.0
        $matched = $false
        foreach ($s in $engCounters.CounterSamples) {
            if ($s.InstanceName -like "*$pidPattern*") {
                $matched = $true
                $utilSum += $s.CookedValue
            }
        }
        if ($matched) {
            $gpuUtilPct = [Math]::Round($utilSum, 2)
        }
    } catch {
        # Counter may be unavailable
    }

    return [PSCustomObject]@{
        DedicatedMb = $dedicatedMb
        SharedMb    = $sharedMb
        GpuUtilPct  = $gpuUtilPct
    }
}

function Get-PrivateWorkingSetMb {
    param([int]$TargetPid, [string]$ProcessName)
    try {
        $idSamples = Get-Counter -Counter "\Process($ProcessName*)\ID Process" -ErrorAction Stop
        $matchInst = $null
        foreach ($s in $idSamples.CounterSamples) {
            if ([int]$s.CookedValue -eq $TargetPid) {
                $matchInst = $s.InstanceName
                break
            }
        }
        if ($matchInst) {
            $pws = (Get-Counter -Counter "\Process($matchInst)\Working Set - Private" -ErrorAction Stop).CounterSamples[0].CookedValue
            return [Math]::Round($pws / 1MB, 2)
        }
    } catch {
        # Fallback cleanly if counter isn't available
    }
    return $null
}

$pwsSamples = New-Object System.Collections.Generic.List[double]
$privSamples = New-Object System.Collections.Generic.List[double]
$wsSamples = New-Object System.Collections.Generic.List[double]
$cpuSamples = New-Object System.Collections.Generic.List[double]
$gpuDedSamples = New-Object System.Collections.Generic.List[double]
$gpuSharedSamples = New-Object System.Collections.Generic.List[double]
$gpuUtilSamples = New-Object System.Collections.Generic.List[double]

$prevCpu = $proc.TotalProcessorTime
$prevTime = Get-Date

for ($i = 0; $i -lt $sampleCount; $i++) {
    Start-Sleep -Seconds $IntervalSeconds
    $proc.Refresh()
    if ($proc.HasExited) {
        Write-Warning "Process exited during sampling."
        break
    }

    $now = Get-Date
    $curCpu = $proc.TotalProcessorTime
    $wallSec = ($now - $prevTime).TotalSeconds
    $cpuPct = 0.0
    if ($wallSec -gt 0.0) {
        $cpuPct = [Math]::Round((($curCpu - $prevCpu).TotalSeconds / ($wallSec * $logicalCores)) * 100.0, 2)
    }
    $prevCpu = $curCpu
    $prevTime = $now

    $privMb = [Math]::Round($proc.PrivateMemorySize64 / 1MB, 2)
    $wsMb = [Math]::Round($proc.WorkingSet64 / 1MB, 2)
    $pwsMb = Get-PrivateWorkingSetMb -TargetPid $targetPid -ProcessName $ProcessName
    $gpu = Get-GpuMetricsForPid -TargetPid $targetPid

    $privSamples.Add($privMb)
    $wsSamples.Add($wsMb)
    if ($null -ne $pwsMb) { $pwsSamples.Add($pwsMb) }
    $cpuSamples.Add($cpuPct)
    if ($null -ne $gpu.DedicatedMb) { $gpuDedSamples.Add($gpu.DedicatedMb) }
    if ($null -ne $gpu.SharedMb) { $gpuSharedSamples.Add($gpu.SharedMb) }
    if ($null -ne $gpu.GpuUtilPct) { $gpuUtilSamples.Add($gpu.GpuUtilPct) }

    $pwsText = if ($null -ne $pwsMb) { "$pwsMb MB" } else { "N/A" }
    $dedText = if ($null -ne $gpu.DedicatedMb) { "$($gpu.DedicatedMb) MB" } else { "N/A" }
    $shText = if ($null -ne $gpu.SharedMb) { "$($gpu.SharedMb) MB" } else { "N/A" }
    $guText = if ($null -ne $gpu.GpuUtilPct) { "$($gpu.GpuUtilPct)%" } else { "N/A" }

    Write-Host ("[{0}/{1}] PWS={2} | Priv={3} MB | WS={4} MB | CPU={5}% | GPU Ded={6} | GPU Shared={7} | GPU={8}" -f ($i + 1), $sampleCount, $pwsText, $privMb, $wsMb, $cpuPct, $dedText, $shText, $guText)
}

if ($privSamples.Count -eq 0) {
    Write-Error "No samples collected."
    exit 1
}

function Get-Stats {
    param([System.Collections.Generic.List[double]]$Values)
    if ($Values.Count -eq 0) {
        return $null
    }
    $m = $Values | Measure-Object -Minimum -Maximum -Average
    $delta = [Math]::Round($Values[$Values.Count - 1] - $Values[0], 2)
    return [PSCustomObject]@{
        Min   = [Math]::Round($m.Minimum, 2)
        Avg   = [Math]::Round($m.Average, 2)
        Peak  = [Math]::Round($m.Maximum, 2)
        Delta = $delta
    }
}

$pwsStats = Get-Stats $pwsSamples
$privStats = Get-Stats $privSamples
$wsStats = Get-Stats $wsSamples
$cpuStats = Get-Stats $cpuSamples
$dedStats = Get-Stats $gpuDedSamples
$shStats = Get-Stats $gpuSharedSamples
$guStats = Get-Stats $gpuUtilSamples

Write-Host ""
Write-Host "=== Summary: $Scenario ==="
if ($pwsStats) { Write-Host ("Private WS    (MB): min={0} avg={1} peak={2} delta={3}  (Task Manager Memory)" -f $pwsStats.Min, $pwsStats.Avg, $pwsStats.Peak, $pwsStats.Delta) } else { Write-Host "Private WS    (MB): N/A" }
Write-Host ("Private Bytes (MB): min={0} avg={1} peak={2} delta={3}" -f $privStats.Min, $privStats.Avg, $privStats.Peak, $privStats.Delta)
Write-Host ("Working Set   (MB): min={0} avg={1} peak={2} delta={3}" -f $wsStats.Min, $wsStats.Avg, $wsStats.Peak, $wsStats.Delta)
Write-Host ("CPU            (%): min={0} avg={1} peak={2}" -f $cpuStats.Min, $cpuStats.Avg, $cpuStats.Peak)
if ($dedStats) { Write-Host ("GPU Dedicated (MB): min={0} avg={1} peak={2} delta={3}" -f $dedStats.Min, $dedStats.Avg, $dedStats.Peak, $dedStats.Delta) } else { Write-Host "GPU Dedicated (MB): N/A" }
if ($shStats)  { Write-Host ("GPU Shared    (MB): min={0} avg={1} peak={2} delta={3}" -f $shStats.Min, $shStats.Avg, $shStats.Peak, $shStats.Delta) } else { Write-Host "GPU Shared    (MB): N/A" }
if ($guStats)  { Write-Host ("GPU Engine     (%): min={0} avg={1} peak={2}" -f $guStats.Min, $guStats.Avg, $guStats.Peak) } else { Write-Host "GPU Engine     (%): N/A" }

if ($AppendToDoc) {
    $docPath = Join-Path (Split-Path -Parent $PSScriptRoot) "docs\perf-baseline.md"
    $pwsCell = if ($pwsStats) { "$($pwsStats.Avg) / $($pwsStats.Peak) (Δ $($pwsStats.Delta))" } else { "N/A" }
    $dedCell = if ($dedStats) { "$($dedStats.Avg) / $($dedStats.Peak) (Δ $($dedStats.Delta))" } else { "N/A" }
    $shCell  = if ($shStats)  { "$($shStats.Avg) / $($shStats.Peak) (Δ $($shStats.Delta))" } else { "N/A" }
    $guCell  = if ($guStats)  { "$($guStats.Avg)% / $($guStats.Peak)%" } else { "N/A" }
    $ts = (Get-Date).ToString("yyyy-MM-dd HH:mm")
    $row = "| $ts | $Scenario | $pwsCell | $($privStats.Avg) / $($privStats.Peak) (Δ $($privStats.Delta)) | $($wsStats.Avg) / $($wsStats.Peak) | $($cpuStats.Avg)% / $($cpuStats.Peak)% | $dedCell | $shCell | $guCell |"
    Add-Content -Path $docPath -Value $row
    Write-Host "Appended row to $docPath"
}
