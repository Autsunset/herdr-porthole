[CmdletBinding()]
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (!$SkipBuild) { & "$PSScriptRoot\build.ps1" -Release -Check }
$release = Join-Path $root 'tmp\target\release'
$rust = Join-Path $root 'tmp\rustup\toolchains\stable-x86_64-pc-windows-gnu\bin'
$priorPath = $env:PATH
$priorHome = $env:CARGO_HOME
try {
    if (Test-Path "$rust\cargo.exe") {
        $env:PATH = "$rust;$env:PATH"
        $env:CARGO_HOME = Join-Path $root 'tmp\cargo'
    }
    $platform = ((rustc -vV | Where-Object { $_ -match '^host:' }) -split ' ')[1]
    if ($platform -notin 'x86_64-pc-windows-msvc','x86_64-pc-windows-gnu') { throw 'Build on x64 Windows.' }
    $metadata = cargo metadata --manifest-path "$root\Cargo.toml" --locked --offline --format-version 1 --filter-platform $platform | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Could not resolve dependencies.' }
} finally {
    $env:PATH = $priorPath
    $env:CARGO_HOME = $priorHome
}
$package = $metadata.packages | Where-Object name -eq 'porthole'
$name = "herdr-porthole-$($package.version)-windows-x64"
$scratch = Join-Path $root "tmp\packages\$([guid]::NewGuid().ToString('N'))"
$folder = Join-Path $scratch $name
foreach ($part in 'bin','scripts','licenses','mod','tests','docs','assets') {
    New-Item -ItemType Directory -Path "$folder\$part" -Force | Out-Null
}
Copy-Item -LiteralPath "$root\README.md","$root\LICENSE" -Destination $folder
Copy-Item -LiteralPath "$root\assets\porthole.png" -Destination "$folder\assets"
Copy-Item -LiteralPath "$release\porthole.exe" -Destination "$folder\bin"
if ($platform -like '*-gnu') {
    if ((Get-FileHash "$release\WebView2Loader.dll").Hash -ne '86545B66CDB0603BC26B626FB9AD610CB6E71F28D468F5EA66DF23B03DDA96D5') {
        throw 'WebView2Loader version changed. Verify the SDK license and binary before packaging.'
    }
    Copy-Item -LiteralPath "$release\WebView2Loader.dll" -Destination "$folder\bin"
}
foreach ($script in 'stage','install','sheet','doctor','benchmark','check-mod') {
    Copy-Item -LiteralPath "$root\scripts\$script.ps1" -Destination "$folder\scripts"
}
Copy-Item -LiteralPath "$root\tests\panel.js","$root\tests\preview.js" -Destination "$folder\tests"
foreach ($source in 'docs','mod','licenses') {
    Get-ChildItem -LiteralPath "$root\$source" -File | Where-Object Extension -in '.js','.json','.svg','.txt','.md' |
        Copy-Item -Destination "$folder\$source"
}
$inventory = foreach ($dependency in $metadata.packages | Where-Object source | Sort-Object name,version) {
    $label = "$($dependency.name)-$($dependency.version)"
    $notices = @(Get-ChildItem -LiteralPath (Split-Path $dependency.manifest_path) -File |
        Where-Object Name -Match '^(LICENSE|LICENCE|COPYING|NOTICE)(\.|-|$)')
    if (!$notices.Count -and $dependency.name -notlike 'webview2-com*') { throw "Missing license for $label" }
    if ($notices.Count) {
        $target = New-Item -ItemType Directory -Path "$folder\licenses\$label"
        foreach ($file in $notices) { Copy-Item -LiteralPath $file.FullName -Destination $target.FullName }
    }
    "$label`t$($dependency.license)"
}
$inventory | Set-Content -LiteralPath "$folder\licenses\dependencies.txt" -Encoding utf8
Get-ChildItem -LiteralPath $folder -File -Recurse | Sort-Object FullName | ForEach-Object {
    "$((Get-FileHash -LiteralPath $_.FullName).Hash)  $($_.FullName.Substring($folder.Length+1))"
} | Set-Content -LiteralPath "$scratch\SHA256SUMS.txt" -Encoding ascii
Copy-Item -LiteralPath "$scratch\SHA256SUMS.txt" -Destination $folder
New-Item -ItemType Directory -Path "$root\dist" -Force | Out-Null
$zip = Join-Path $root "dist\$name.zip"
if (Test-Path -LiteralPath $zip) { $zip = Join-Path $root "dist\$name-$(Get-Date -Format yyyyMMdd-HHmmss).zip" }
Compress-Archive -LiteralPath $folder -DestinationPath $zip
Get-FileHash -LiteralPath $zip | Format-List Path,Hash
