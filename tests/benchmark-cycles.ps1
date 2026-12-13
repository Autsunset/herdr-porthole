[CmdletBinding()]
param([ValidateRange(30,600)][int]$Seconds=76, [string]$PreviewTarget)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$scenario = 'B08'
$conditions = 'Release renderer and Rust test runner, 30 hidden windows, local loopback fixture, no SSH.'
if ($PreviewTarget) {
    if (!$env:HC_TERMINAL_ID -or !(Get-Process herdr-app -ErrorAction SilentlyContinue)) {
        throw 'Run preview benchmarks from a live Herdr App terminal.'
    }
    if (!$PSBoundParameters.ContainsKey('Seconds')) { $Seconds = 180 }
    $scenario = 'B09'
    $conditions = '100 unique 800x600 in-memory Linux PNGs via Core, isolated Release preview subprocesses and test runner. No visible GPUI or WebView2.'
}
$job = Start-Job -ArgumentList $root,$PreviewTarget -ScriptBlock {
    param($Directory,$Target)
    Set-Location -LiteralPath $Directory
    if ($Target) {
        & .\scripts\build.ps1 -Release -MeasurePreviews -SshTarget $Target 2>&1 | ForEach-Object { "$_" }
    } else {
        & .\scripts\build.ps1 -Release -Stress 2>&1 | ForEach-Object { "$_" }
    }
}
try {
    & "$root\scripts\benchmark.ps1" -Scenario $scenario -Seconds $Seconds -Interval 1 `
        -Conditions $conditions -UntilJob $job
    $finished = $job.State -eq 'Completed'
} finally {
    $null = Wait-Job -Job $job
    try {
        Receive-Job -Job $job
        if ($job.State -ne 'Completed') { throw 'Stress job failed.' }
    } finally {
        Remove-Job -Job $job
    }
}
if (!$finished) { throw 'Sampling ended before the stress job finished. Increase -Seconds.' }
if ($PreviewTarget) { return }
$cycles = @(Import-Csv -LiteralPath "$root\tmp\porthole-browser-cycles.csv")
if ($cycles.Count -ne 30) { throw 'Expected 30 samples.' }
foreach ($name in 'firstPageMs','releaseMs','handles') {
    $sorted = @($cycles.$name | ForEach-Object { [int]$_ } | Sort-Object)
    [pscustomobject]@{
        Measurement = $name
        Min = $sorted[0]
        Median = ($sorted[14] + $sorted[15]) / 2
        P95 = $sorted[28]
        Max = $sorted[29]
    }
}
