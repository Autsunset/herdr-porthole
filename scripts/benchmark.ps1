[CmdletBinding()]
param(
    [ValidatePattern('^(Snapshot|B0[0-9]|B1[0-3])$')][string]$Scenario = 'Snapshot',
    [ValidateRange(2,86400)][int]$Seconds = 30,
    [ValidateRange(1,300)][int]$Interval = 2,
    [string]$Baseline,
    [string]$Conditions = '',
    [Nullable[double]]$ColdStartMs,
    [Nullable[double]]$FirstPageMs,
    [Nullable[double]]$ReleaseMs,
    [switch]$NoGpu,
    [System.Management.Automation.Job]$UntilJob
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$appHome = if ($env:HERDR_APP_HOME) { $env:HERDR_APP_HOME } else { Join-Path $HOME '.config\herdr-app' }
$release = Join-Path $root 'tmp\target\release'
$installed = Join-Path $appHome 'mods\porthole\porthole.exe'
$binary = @("$root\bin\porthole.exe","$release\porthole.exe",$installed) |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (!$binary) { throw 'No packaged, Release or installed Porthole executable found.' }
$result = Join-Path $root ("tmp\benchmarks\{0}-{1}" -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), $Scenario)
New-Item -ItemType Directory -Path $result -Force | Out-Null
$machine = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$app = Get-Process -Name herdr-app -ErrorAction SilentlyContinue | Select-Object -First 1
$envInfo = [ordered]@{
    run = $Scenario
    timestamp = (Get-Date).ToString('o')
    os = "$($os.Caption) $($os.Version)"
    cpu = @(Get-CimInstance Win32_Processor | ForEach-Object Name)
    logicalProcessors = $machine.NumberOfLogicalProcessors
    ram = $machine.TotalPhysicalMemory
    gpu = @(Get-CimInstance Win32_VideoController | ForEach-Object Name)
    appVersion = if ($app.Path) { [string](Get-Item -LiteralPath $app.Path).VersionInfo.FileVersionRaw } else { $null }
    conditions = $Conditions
    intervalSeconds = $Interval
    durationSeconds = $Seconds
    coldStartMs = $ColdStartMs
    firstPageMs = $FirstPageMs
    browserReleaseMs = $ReleaseMs
    runtime = $null
    releaseSha256 = $null
    installedSha256 = $null
}
if (Test-Path -LiteralPath $binary) {
    $envInfo.releaseSha256 = (Get-FileHash -LiteralPath $binary).Hash
    $envInfo.runtime = (& $binary doctor 2>&1 | Out-String).Trim()
}
if (Test-Path -LiteralPath $installed) {
    $envInfo.installedSha256 = (Get-FileHash -LiteralPath $installed).Hash
    if ($Scenario -ne 'Snapshot' -and $envInfo.installedSha256 -ne $envInfo.releaseSha256) {
        throw 'The installed executable differs from the Release build. Update it or use Snapshot for diagnostics.'
    }
}
$envInfo | ConvertTo-Json | Set-Content -LiteralPath "$result\environment.json" -Encoding utf8

function Get-Scope {
    $processes = @(Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,Name,CreationDate,ExecutablePath)
    $types = @{}
    $byId = @{}
    foreach ($proc in $processes) {
        $number = [int]$proc.ProcessId
        $byId[$number] = $proc
        if ($proc.Name -eq 'herdr-app.exe') { $types[$number] = 'Herdr' }
        elseif ($proc.Name -eq 'herdr-core.exe') { $types[$number] = 'Core' }
        elseif ($proc.ExecutablePath -in @($binary,$installed) -or
            ($proc.Name -match '^porthole-[a-f0-9]+\.exe$' -and $proc.ExecutablePath -like "$release\*")) {
            $types[$number] = 'Rust'
        }
    }
    do {
        $changed = $false
        foreach ($proc in $processes) {
            $number = [int]$proc.ProcessId
            if ($number -eq $PID) { continue }
            $parent = [int]$proc.ParentProcessId
            if ($types.ContainsKey($number) -or !$types.ContainsKey($parent)) { continue }
            if ($byId[$parent].CreationDate -gt $proc.CreationDate) { continue }
            if ($types[$parent] -in 'Core','Herdr','CoreSSH') {
                if ($proc.Name -ne 'ssh.exe') { continue }
                $types[$number] = 'CoreSSH'
            } elseif ($proc.Name -eq 'msedgewebview2.exe') { $types[$number] = 'WebView2' }
            elseif ($proc.Name -eq 'ssh.exe') { $types[$number] = 'SSH' }
            else { $types[$number] = 'Helper' }
            $changed = $true
        }
    } while ($changed)
    return $types
}

function Get-Gpu([hashtable]$Types) {
    $values = @{}
    if ($NoGpu) { return $values }
    $memory = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory -ErrorAction SilentlyContinue
    foreach ($record in $memory) {
        if ($record.Name -notmatch '^pid_(\d+)_') { continue }
        $number = [int]$Matches[1]
        if (!$Types.ContainsKey($number)) { continue }
        if (!$values[$number]) { $values[$number] = @{Dedicated=0;Shared=0;PeakEngine=$null} }
        $values[$number].Dedicated += $record.DedicatedUsage
        $values[$number].Shared += $record.SharedUsage
    }
    $engines = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue
    foreach ($record in $engines) {
        if ($record.Name -notmatch '^pid_(\d+)_') { continue }
        $number = [int]$Matches[1]
        if ($values[$number]) {
            $values[$number].PeakEngine = [Math]::Max([double]$values[$number].PeakEngine,[double]$record.UtilizationPercentage)
        }
    }
    return $values
}

function Measure-Group($Records, [string]$Group, [int]$Sample) {
    $measure = @($Records)
    $row = [ordered]@{sample=$Sample; group=$Group; processes=$measure.Count}
    foreach ($field in 'privateWS','workingSet','privateBytes','threads','handles','cpuPercent','gpuDedicated','gpuShared','gpuPeakEngine') {
        $present = @($measure | Where-Object { $null -ne $_.$field })
        if (!$present.Count) {
            $row[$field] = if (!$measure.Count -and $field -notlike 'gpu*') {0} else {$null}
        } elseif ($field -eq 'gpuPeakEngine') { $row[$field] = ($present | Measure-Object -Property $field -Maximum).Maximum }
        else { $row[$field] = ($present | Measure-Object -Property $field -Sum).Sum }
    }
    [pscustomobject]$row
}

$stopwatch = [Diagnostics.Stopwatch]::StartNew()
$csvOptions = if ($PSVersionTable.PSVersion.Major -lt 6) { @{NoTypeInformation=$true} } else { @{} }
$previous = @{}
$sample = 0
do {
    $started = $stopwatch.Elapsed.TotalSeconds
    $types = Get-Scope
    $counters = Get-CimInstance Win32_PerfRawData_PerfProc_Process
    $gpuData = Get-Gpu $types
    $current = @{}
    $rows = @(foreach ($item in $counters) {
        $number = [int]$item.IDProcess
        if (!$types.ContainsKey($number)) { continue }
        $key = "$number-$($item.ElapsedTime)"
        $prior = $previous[$key]
        $current[$key] = $item
        $cpu = $null
        if ($prior -and $item.Timestamp_Sys100NS -gt $prior.Timestamp_Sys100NS) {
            $cpu = 100.0 * ($item.PercentProcessorTime - $prior.PercentProcessorTime) /
                ($item.Timestamp_Sys100NS - $prior.Timestamp_Sys100NS) / $machine.NumberOfLogicalProcessors
        }
        [pscustomobject]@{
            sample=$sample; elapsedSeconds=[Math]::Round($started,3); group=$types[$number]
            pid=$number; identity=$key; name=$item.Name
            privateWS=$item.WorkingSetPrivate; workingSet=$item.WorkingSet; privateBytes=$item.PrivateBytes
            threads=$item.ThreadCount; handles=$item.HandleCount; cpuPercent=$cpu
            gpuDedicated=$gpuData[$number].Dedicated; gpuShared=$gpuData[$number].Shared
            gpuPeakEngine=$gpuData[$number].PeakEngine
        }
    })
    $previous = $current
    if (!$rows.Count) { throw 'No Herdr or Porthole process captured.' }
    $rows | Export-Csv @csvOptions -Encoding utf8 -Append -LiteralPath "$result\processes.csv"
    $groups = @(
        Measure-Group $rows 'Total' $sample
        Measure-Group @($rows | Where-Object group -in 'Rust','SSH','WebView2','Helper') 'Porthole' $sample
        foreach ($category in 'Herdr','Core','CoreSSH','Rust','SSH','WebView2','Helper') {
            Measure-Group @($rows | Where-Object group -eq $category) $category $sample
        }
    )
    $groups | Export-Csv @csvOptions -Encoding utf8 -Append -LiteralPath "$result\groups.csv"
    $sample++
    if ($started -ge $Seconds -or ($UntilJob -and $UntilJob.State -in 'Completed','Failed','Stopped')) { break }
    $delay = [Math]::Min($started+$Interval,$Seconds) - $stopwatch.Elapsed.TotalSeconds
    if ($delay -gt 0) { Start-Sleep -Milliseconds ([int]($delay * 1000)) }
} while ($true)
$measurements = Import-Csv -LiteralPath "$result\groups.csv"
if ($Scenario -in 'B05','B06','B07','B08' -and !($measurements | Where-Object { $_.group -eq 'WebView2' -and [int]$_.processes -gt 0 })) {
    throw "No attributed WebView2 process was sampled. Incomplete measurements: $result"
}
$summary = [ordered]@{}
foreach ($bucket in ($measurements | Group-Object group)) {
    $stats = [ordered]@{}
    foreach ($field in 'privateWS','workingSet','privateBytes','cpuPercent','gpuDedicated','gpuShared','gpuPeakEngine','threads','handles','processes') {
        $values = @($bucket.Group | Where-Object { $_.$field -ne '' -and !($field -eq 'cpuPercent' -and $_.sample -eq '0') } | ForEach-Object { [double]$_.$field })
        if (!$values.Count) { continue }
        $factor = if ($field -in 'privateWS','workingSet','privateBytes','gpuDedicated','gpuShared') {1MB} else {1}
        $metrics = $values | Measure-Object -Average -Maximum
        $stats[$field] = [ordered]@{mean=[Math]::Round($metrics.Average/$factor,4);peak=[Math]::Round($metrics.Maximum/$factor,4)}
    }
    $summary[$bucket.Name] = $stats
}
if ($Baseline) {
    $original = Get-Content -LiteralPath (Join-Path $Baseline 'summary.json') -Raw | ConvertFrom-Json
    $summary['DeltaPrivateWSMiB'] = [Math]::Round($summary.Total.privateWS.mean - $original.Total.privateWS.mean,3)
}
$summary | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$result\summary.json" -Encoding utf8
$elapsed = [Math]::Round($stopwatch.Elapsed.TotalSeconds,2)
$report = @("# Porthole / $Scenario", '', "$sample samples, $Seconds s requested, $elapsed s elapsed; memory in MiB and CPU normalized by logical processors.", $Conditions, '',
    '| Group | Private WS mean / peak | WS mean | Private bytes mean | CPU % | GPU peak engine % | Dedicated / shared mean | Processes peak | Threads peak | Handles peak |',
    '|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|')
foreach ($name in 'Total','Porthole','Herdr','Core','CoreSSH','Rust','SSH','WebView2','Helper') {
    $row = $summary[$name]
    $report += "| $name | $($row.privateWS.mean) / $($row.privateWS.peak) | $($row.workingSet.mean) | $($row.privateBytes.mean) | $($row.cpuPercent.mean) | $($row.gpuPeakEngine.peak) | $($row.gpuDedicated.mean) / $($row.gpuShared.mean) | $($row.processes.peak) | $($row.threads.peak) | $($row.handles.peak) |"
}
if ($Baseline) { $report += "`nPrivate WS delta vs baseline: $($summary.DeltaPrivateWSMiB) MiB" }
$report += "`nTiming (ms): cold start $ColdStartMs / first page $FirstPageMs / browser release $ReleaseMs. Blank = not collected."
$report += "`nPorthole is a subtotal, not an additional process. Total includes Herdr, Core and their SSH. Overlapping working sets and missed short-lived processes are possible."
$report | Set-Content -LiteralPath "$result\report.md" -Encoding utf8
Write-Host "$result\report.md"
