$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$script = Join-Path $root 'scripts\install.ps1'
$base = Join-Path $root "tmp\deploy-test\$([guid]::NewGuid().ToString('N'))"
$source = Join-Path $base 'layouts\main-ssh-links.json'
$layout = Join-Path $base 'layouts\main-porthole.json'
$seen = Join-Path $base 'seen.json'
$live = Join-Path $base 'mods\porthole'
$placeholder = Join-Path $base 'mods\Porthole'
New-Item -ItemType Directory -Path "$base\layouts","$base\mods\ssh-links",$placeholder -Force | Out-Null
[IO.File]::WriteAllText($source, '{"theme":"dark","children":[{"id":"tabs","type":"block","content":{"mod":"sheet-tabs"}}],"link_handlers":["before","ssh-links","after"]}')
[IO.File]::WriteAllText($seen, '{}')
$refused = $false
try { & $script -AppHome $base } catch { $refused = $_.Exception.Message -like '*seen.json*' }
if (!$refused -or (Get-Item -LiteralPath $placeholder).Name -cne 'Porthole' -or (Test-Path $layout)) {
    throw 'Failed install did not restore the original empty directory.'
}
[IO.File]::WriteAllText($seen, '["links:ssh-links","example"]')
$hash = (Get-FileHash $source).Hash
& $script -AppHome $base -WaitForExit
if ((Get-Item -LiteralPath $live).Name -cne 'porthole') { throw 'Mod ID casing is incorrect' }
if ((Get-FileHash $source).Hash -ne $hash) { throw 'source layout changed' }
if (((ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($layout))).link_handlers -join ',') -ne 'before,porthole,after') { throw 'bad handler order' }
if ((ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($seen))) -notcontains 'links:porthole') { throw 'missing enrollment marker' }
if (!(Test-Path "$live\preview.js") -or (Test-Path "$live\picture.py")) { throw 'incomplete native package' }
$refused = $false
try { & $script -AppHome $base } catch { $refused = $true }
if (!$refused) { throw 'install overwrote existing files' }
[IO.File]::WriteAllText("$live\previous-test.txt", 'original')
$originalHash = (Get-FileHash $layout).Hash
$hostHome = if ($env:HERDR_APP_HOME) { $env:HERDR_APP_HOME } else { Join-Path $HOME '.config\herdr-app' }
$tabs = Join-Path $hostHome 'mods\sheet-tabs'
if (Test-Path -LiteralPath "$tabs\main.js") {
    New-Item -ItemType Directory -Path "$base\mods\sheet-tabs" | Out-Null
    Copy-Item -LiteralPath "$tabs\main.js","$tabs\sidebar.js" -Destination "$base\mods\sheet-tabs"
}
& $script -AppHome $base -Action Update -Live
if (Test-Path "$live\previous-test.txt") { throw 'update failed' }
if (Test-Path -LiteralPath "$live\sidebar.js") {
    $newBar = (ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($layout))).children[0].content
    if ($newBar.mod -cne 'porthole' -or $newBar.props.role -cne 'chrome') { throw 'tab bar update failed' }
}
& $script -AppHome $base -Action Rollback -Live
if ((Get-FileHash $layout).Hash -ne $originalHash) { throw 'rollback did not restore tab bar' }
if (!(Test-Path "$live\previous-test.txt")) { throw 'rollback did not restore previous version' }
& $script -AppHome $base -Action Uninstall
if ((Test-Path $live) -or (Test-Path $layout) -or !(Test-Path "$base\mods\ssh-links")) { throw 'uninstall failed' }
if (((ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($seen))) -join ',') -ne 'links:ssh-links,example') { throw 'unrelated enrollments changed' }
New-Item -ItemType Directory -Path "$placeholder\private" | Out-Null
$refused = $false
try { & $script -AppHome $base } catch { $refused = $_.Exception.Message -like '*Not an empty directory*' }
if (!$refused -or !(Test-Path "$placeholder\private") -or (Test-Path $layout)) { throw 'unmanaged folder not protected' }
Rename-Item -LiteralPath $placeholder -NewName 'unmanaged-test'
& $script -AppHome $base
[IO.File]::AppendAllText($layout, "`n")
& $script -AppHome $base -Action Rollback
if (!(Test-Path $layout) -or (Get-FileHash $source).Hash -ne $hash) { throw 'personal layout not preserved' }
Write-Host 'Deployment checks passed.'
