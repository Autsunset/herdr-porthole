[CmdletBinding()]
param([switch]$Release, [switch]$Check, [switch]$Probe, [string]$SshTarget, [switch]$Stress, [ValidateSet(0,1,3)][int]$MeasurePages = 0, [switch]$MeasurePreviews)
$ErrorActionPreference = 'Stop'
if ($MeasurePreviews -and (!$Release -or !$SshTarget -or $MeasurePages)) {
    throw 'Use -MeasurePreviews with -Release -SshTarget only, not with -MeasurePages.'
}
$inHerdr = $env:HC_TERMINAL_ID -and (Get-Process herdr-app -ErrorAction SilentlyContinue)
if ($MeasurePreviews -and !$inHerdr) { throw 'Run preview measurements from a live Herdr App terminal.' }
$root = Split-Path $PSScriptRoot
Push-Location $root
$saved = @{}
foreach ($key in 'PATH','CARGO_HOME','RUSTUP_HOME','CARGO_TARGET_DIR','TEMP','TMP','PORTHOLE_TEST_TARGET','PORTHOLE_TEST_EXE','PORTHOLE_PAGE_BENCHMARK','PORTHOLE_CORE_TEST') {
    $saved[$key] = [Environment]::GetEnvironmentVariable($key)
}
try {
    $env:CARGO_TARGET_DIR = Join-Path $root 'tmp\target'
    $env:TEMP = $env:TMP = Join-Path $root 'tmp'
    New-Item -ItemType Directory -Force $env:TEMP | Out-Null
    $portable = Join-Path $root 'tmp\rustup\toolchains\stable-x86_64-pc-windows-gnu\bin'
    if (Test-Path "$portable\cargo.exe") {
        $env:CARGO_HOME = Join-Path $root 'tmp\cargo'
        $env:RUSTUP_HOME = Join-Path $root 'tmp\rustup'
        $env:PATH = "$portable;$root\tmp\mingw64\bin;$portable\..\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;$env:PATH"
    }
    $profile = if ($Release) { 'release' } else { 'debug' }
    $options = @('--locked')
    if ($Release) { $options += '--release' }
    if ($Check) {
        cargo fmt --check
        if ($LASTEXITCODE) { throw 'cargo fmt failed' }
        cargo clippy --locked --all-targets -- -D warnings
        if ($LASTEXITCODE) { throw 'cargo clippy failed' }
    }
    cargo build @options
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    $output = Join-Path $env:CARGO_TARGET_DIR $profile
    $env:PORTHOLE_TEST_EXE = Join-Path $output 'porthole.exe'
    if ((rustc -vV) -match '^host: x86_64-pc-windows-gnu') {
        $loader = Get-ChildItem "$output\build\webview2-com-sys*\*\out\x64\WebView2Loader.dll","$output\build\webview2-com-sys-*\out\x64\WebView2Loader.dll" -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
        if (!$loader) { throw 'WebView2Loader.dll not found' }
        Copy-Item -LiteralPath $loader.FullName -Destination $output -Force
        $env:PATH = "$output;$env:PATH"
    }
    if ($Check -or $Probe) {
        cargo test @options
        if ($LASTEXITCODE) { throw 'cargo test failed' }
    }
    if ($Probe) {
        cargo test @options -- --ignored --skip live_ssh_loopback --skip stress_ --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'WebView2 probe failed' }
    }
    if ($SshTarget) {
        $env:PORTHOLE_TEST_TARGET = $SshTarget
        if ($MeasurePages -and !$Release) { throw 'Page benchmarks require -Release.' }
        $env:PORTHOLE_PAGE_BENCHMARK = "$MeasurePages"
        $env:PORTHOLE_CORE_TEST = if ($MeasurePreviews) { 'previews' } elseif ($inHerdr) { 'fixture' } else { 'off' }
        cargo test @options -- --ignored --exact browser::probe::live_ssh_loopback --nocapture
        if ($LASTEXITCODE) { throw 'Linux SSH probe failed' }
    }
    if ($Stress) {
        if (!$Release) { throw 'Stress measurements require -Release.' }
        cargo test @options -- --ignored stress_ --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'Lifecycle stress checks failed' }
    }
    Write-Host "$output\porthole.exe"
} finally {
    foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
    Pop-Location
}
