[CmdletBinding()]
param([string]$AppHome=$env:HERDR_APP_HOME)
$ErrorActionPreference = 'Stop'
if (!$AppHome) { $AppHome = Join-Path $HOME '.config\herdr-app' }
$root = Split-Path $PSScriptRoot
$folder = Join-Path $AppHome 'mods\porthole'
$binary = @("$folder\porthole.exe","$root\bin\porthole.exe","$root\tmp\target\release\porthole.exe") |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
$status = [ordered]@{
    Installed = Test-Path -LiteralPath "$folder\.porthole-install.json"
    Executable = $binary
    OpenSSH = Test-Path -LiteralPath "$env:WINDIR\System32\OpenSSH\ssh.exe"
    Layout = Test-Path -LiteralPath "$AppHome\layouts\main-porthole.json"
    ActiveLayout = 'not queried'
    BrowserButton = $false
    WebView2 = 'not detected'
    Preview = 'not detected'
    Core = 'not detected'
}
if ($status.Layout) {
    $layout = [IO.File]::ReadAllText("$AppHome\layouts\main-porthole.json")
    $status.BrowserButton = $layout -match '"role"\s*:\s*"chrome"' -and (Test-Path -LiteralPath "$folder\sidebar.js")
}
if ($binary) {
    $version = & $binary doctor 2>$null
    if (!$LASTEXITCODE) { $status.WebView2 = $version }
    $preview = & $binary preview check | ConvertFrom-Json
    if (!$LASTEXITCODE) {
        $status.Preview = $preview.engine
        $status.Core = $preview.core
    }
}
if ($env:HC_TERMINAL_ID -and (Get-Process herdr-app -ErrorAction SilentlyContinue) -and (Get-Command herdr-app -ErrorAction SilentlyContinue)) {
    $info = herdr-app status | ConvertFrom-Json
    if (!$LASTEXITCODE) { $status.ActiveLayout = $info.layout }
}
[pscustomobject]$status
