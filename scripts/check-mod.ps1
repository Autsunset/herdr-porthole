[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
if (!$env:HC_TERMINAL_ID -or !(Get-Process -Name herdr-app -ErrorAction SilentlyContinue)) {
    throw 'Run this check in a live Herdr App terminal.'
}
$null = herdr-app status | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Cannot verify the active Herdr App.' }
$root = Split-Path $PSScriptRoot
$originalHome = $env:HERDR_APP_HOME
$sourceHome = if ($originalHome) { $originalHome } else { Join-Path $HOME '.config\herdr-app' }
try {
    $env:HERDR_APP_HOME = Join-Path $root 'tmp\check-home'
    $destination = Join-Path $env:HERDR_APP_HOME 'mods\porthole'
    & "$PSScriptRoot\stage.ps1" -Destination $destination -HerdrHome $sourceHome
    herdr-app check $destination | Out-Host
    if ($LASTEXITCODE) { throw 'Herdr Mod check failed.' }
    $panel = Join-Path $env:HERDR_APP_HOME 'mods\panel-check'
    New-Item -ItemType Directory -Force $panel | Out-Null
    foreach ($file in (Get-ChildItem -LiteralPath $destination -Filter '*.js' -File)) {
        $target = if ($file.Name -eq 'main.js') {'porthole.js'} else {$file.Name}
        Copy-Item -LiteralPath $file.FullName -Destination "$panel\$target" -Force
    }
    Copy-Item -LiteralPath "$root\tests\panel.js" -Destination "$panel\main.js" -Force
    herdr-app check $panel | Out-Host
    if ($LASTEXITCODE) { throw 'Herdr control panel check failed.' }
    Copy-Item -LiteralPath "$root\tests\preview.js" -Destination "$panel\main.js" -Force
    herdr-app check $panel | Out-Host
    if ($LASTEXITCODE) { throw 'Herdr preview check failed.' }
    if (Test-Path -LiteralPath "$destination\sidebar.js") {
        $chrome = Join-Path $env:HERDR_APP_HOME 'mods\bar-check'
        New-Item -ItemType Directory -Force $chrome | Out-Null
        Copy-Item -LiteralPath "$destination\sheet.js" -Destination "$chrome\main.js" -Force
        Copy-Item -LiteralPath "$destination\sidebar.js","$destination\bar.js" -Destination $chrome -Force
        herdr-app check $chrome | Out-Host
        if ($LASTEXITCODE) { throw 'Herdr browser button check failed.' }
    }
} finally {
    $env:HERDR_APP_HOME = $originalHome
}
