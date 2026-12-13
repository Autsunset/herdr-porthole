[CmdletBinding()]
param([Parameter(Mandatory)][string]$Archive, [switch]$CheckMod)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$scratch = Join-Path $root "tmp\package-test\$([guid]::NewGuid().ToString('N'))"
Expand-Archive -LiteralPath $Archive -DestinationPath $scratch
$folders = @(Get-ChildItem -LiteralPath $scratch -Directory)
if ($folders.Count -ne 1 -or $folders[0].Name -notlike 'herdr-porthole-*-windows-x64') {
    throw 'Unexpected archive layout.'
}
$folder = $folders[0].FullName
$inventory = @{}
foreach ($record in [IO.File]::ReadLines("$folder\SHA256SUMS.txt")) {
    if ($record -notmatch '^([A-F0-9]{64})  (.+)$') { throw 'Malformed inventory.' }
    $inventory.Add($Matches[2], $Matches[1])
}
foreach ($file in Get-ChildItem -LiteralPath $folder -Recurse -File -Force) {
    $name = $file.FullName.Substring($folder.Length + 1)
    if ($name -eq 'SHA256SUMS.txt') { continue }
    if ($name -like '*.py' -or $name -eq 'mod\sidebar.js') { throw "Unexpected runtime file: $name" }
    if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne $inventory[$name]) {
        throw "Missing or incorrect digest for $name"
    }
    $inventory.Remove($name)
}
if ($inventory.Count) { throw "Missing files: $($inventory.Keys -join ', ')" }
if (!(Test-Path -LiteralPath "$folder\licenses\dependencies.txt" -PathType Leaf)) { throw 'Missing dependency inventory.' }
foreach ($name in 'LICENSE','docs\performance.md','README.md','mod\sheet.js') {
    if ((Get-FileHash "$folder\$name").Hash -ne (Get-FileHash "$root\$name").Hash) {
        throw "Stale packaged file: $name"
    }
}
if ((Get-FileHash "$folder\bin\porthole.exe").Hash -ne (Get-FileHash "$root\tmp\target\release\porthole.exe").Hash) {
    throw 'Packaged executable differs from the Release build.'
}
$status = & "$folder\scripts\doctor.ps1" -AppHome "$scratch\isolated"
if ($status.Executable -ne "$folder\bin\porthole.exe" -or $status.Preview -ne 'Rust') {
    throw 'Packaged runtime failed the diagnostic.'
}
if ($CheckMod) { & "$folder\scripts\check-mod.ps1" }
Write-Host "Verified package: $folder"
