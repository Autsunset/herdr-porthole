param([Parameter(Mandatory)][string]$Destination, [string]$HerdrHome)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$release = Join-Path $root 'tmp\target\release'
if (Test-Path -LiteralPath "$root\bin\porthole.exe" -PathType Leaf) { $release = Join-Path $root 'bin' }
if (!(Test-Path -LiteralPath "$release\porthole.exe" -PathType Leaf)) {
    throw 'Run scripts\build.ps1 -Release first.'
}
New-Item -ItemType Directory -Force $Destination | Out-Null
foreach ($name in 'mod.json','link.js','runtime.js','main.js','preview.js','bar.js','sheet.js','globe.svg','tunnels.js') {
    Copy-Item -LiteralPath "$root\mod\$name" -Destination $Destination -Force
}
if ($HerdrHome) { & "$PSScriptRoot\sheet.ps1" -HerdrHome $HerdrHome -Destination $Destination }
Copy-Item -LiteralPath "$release\porthole.exe" -Destination $Destination -Force
if (Test-Path -LiteralPath "$release\WebView2Loader.dll") {
    Copy-Item -LiteralPath "$release\WebView2Loader.dll" -Destination $Destination -Force
}
