[CmdletBinding()]
param(
    [ValidateSet('Install','Update','Uninstall','Rollback')][string]$Action = 'Install',
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$SourceLayout = 'main-ssh-links',
    [string]$AppHome = $env:HERDR_APP_HOME,
    [switch]$WaitForExit,
    [Alias('Live')][switch]$LiveUpdate
)
$ErrorActionPreference = 'Stop'
if (!$AppHome) { $AppHome = Join-Path $HOME '.config\herdr-app' }
$base = (Resolve-Path -LiteralPath $AppHome).ProviderPath.TrimEnd('\')
$testBase = [IO.Path]::GetFullPath((Join-Path (Split-Path $PSScriptRoot) 'tmp\deploy-test')) + '\'
$testing = $base.StartsWith($testBase, [StringComparison]::OrdinalIgnoreCase)
if ($LiveUpdate) {
    if ($Action -notin 'Update','Rollback' -or $WaitForExit) { throw 'Live mode is for managed updates and their rollback only.' }
    if (!$testing) {
        if (!$env:HC_TERMINAL_ID -or !(Get-Process -Name herdr-app -ErrorAction SilentlyContinue)) {
            throw 'Use live update only from a running Herdr App terminal.'
        }
        if (Get-Process -Name porthole -ErrorAction SilentlyContinue) { throw 'Close Porthole windows before updating.' }
        $current = herdr-app status | ConvertFrom-Json
        if ($LASTEXITCODE -or $current.layout -cne 'main-porthole') { throw 'Use offline update for another layout.' }
        $activeHome = if ($env:HERDR_APP_HOME) { $env:HERDR_APP_HOME } else { Join-Path $HOME '.config\herdr-app' }
        if ($base -ne (Resolve-Path -LiteralPath $activeHome).ProviderPath.TrimEnd('\')) { throw 'Not the active Herdr home.' }
        if ($Action -eq 'Update') { & "$PSScriptRoot\check-mod.ps1" }
    }
} elseif (!$testing) {
    $running = @(Get-Process -Name herdr-app,porthole -ErrorAction SilentlyContinue)
    if ($running.Count -and $WaitForExit) {
        Write-Host 'Waiting for Herdr App and Porthole to exit. Close them normally, then keep this PowerShell window open until installation completes.'
        foreach ($process in $running) {
            if (!$process.HasExited) { $process.WaitForExit() }
        }
    }
    $running = @(Get-Process -Name herdr-app,porthole -ErrorAction SilentlyContinue)
    if ($running.Count) {
        $names = ($running | ForEach-Object { "$($_.ProcessName) (PID $($_.Id))" }) -join ', '
        throw "Still running: $names. From a separate PowerShell, run .\scripts\install.ps1 -Action $Action -WaitForExit and then close these apps."
    }
}
$mods = Join-Path $base 'mods'
$layouts = Join-Path $base 'layouts'
$live = Join-Path $mods 'porthole'
$layout = Join-Path $layouts 'main-porthole.json'
$seen = Join-Path $base 'seen.json'
$backups = Join-Path $base 'data\porthole\backups'
$id = [guid]::NewGuid().ToString('N')
$backup = Join-Path $backups $id
$marker = '.porthole-install.json'
$utf8 = [Text.UTF8Encoding]::new($false)

function Assert-LocalPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if (!$full.StartsWith("$base\", [StringComparison]::OrdinalIgnoreCase)) { throw "Path outside Herdr home: $full" }
    while ($full -ne $base) {
        if ((Test-Path -LiteralPath $full) -and ((Get-Item -LiteralPath $full -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing a linked installation path: $full"
        }
        $full = Split-Path $full
    }
}

function Move-Local([string]$From, [string]$To) {
    Assert-LocalPath $From
    Assert-LocalPath $To
    if (Test-Path -LiteralPath $To) { throw "Destination exists: $To" }
    $source = (Resolve-Path -LiteralPath $From).ProviderPath
    if ($source -ne [IO.Path]::GetFullPath($From)) { throw "Unexpected source: $source" }
    Move-Item -LiteralPath $source -Destination $To
}

function Assert-EmptyDirectory([string]$Path) {
    Assert-LocalPath $Path
    if (!(Test-Path -LiteralPath $Path -PathType Container) -or
        (Get-ChildItem -LiteralPath $Path -Force -ErrorAction Stop | Select-Object -First 1)) {
        throw "Not an empty directory: $Path. Nothing will be overwritten."
    }
}

function Write-Data([string]$Path, $Data) {
    $json = ConvertTo-Json -InputObject $Data -Depth 100 -WarningAction Stop
    [IO.File]::WriteAllText($Path, "$json`n", $utf8)
}

function Find-TabBar($Node) {
    if ($Node.id -ceq 'tabs' -and $Node.type -eq 'block') { return $Node }
    foreach ($child in $Node.children) {
        $match = Find-TabBar $child
        if ($match) { return $match }
    }
}

function Enable-TabBar($Tree, [string]$Stage) {
    $bar = Find-TabBar $Tree
    if (!$bar) { return $false }
    if (!(Test-Path -LiteralPath "$Stage\sidebar.js")) {
        if ($bar.content.mod -eq 'porthole' -and $bar.content.props.role -eq 'chrome') {
            throw 'New Herdr sheet-tabs format is not supported. Existing installation retained.'
        }
        return $false
    }
    if ($bar.content.mod -cne 'sheet-tabs' -or $bar.content.props) { return $false }
    $bar.content.mod = 'porthole'
    $bar.content | Add-Member -NotePropertyName props -NotePropertyValue ([pscustomobject]@{role='chrome'}) -Force
    return $true
}

function Set-Enrollment([bool]$Enabled) {
    $prior = Test-Path -LiteralPath $seen
    $entries = @()
    if ($prior) {
        $raw = [IO.File]::ReadAllText($seen)
        if (!$raw.TrimStart().StartsWith('[')) { throw 'Unknown seen.json format.' }
        $entries = @(ConvertFrom-Json -InputObject $raw | ForEach-Object { $_ })
        foreach ($entry in $entries) {
            if ($entry -isnot [string]) { throw 'Unknown seen.json entry.' }
        }
    }
    if (($entries -ccontains 'links:porthole') -eq $Enabled) { return $false }
    if ($Enabled) { $entries += 'links:porthole' }
    else { $entries = @($entries | Where-Object { $_ -cne 'links:porthole' }) }
    $pending = Join-Path $backup 'seen.new'
    Write-Data $pending $entries
    if ($prior) {
        if ([IO.File]::ReadAllText($seen) -cne $raw) { throw 'Concurrent change to seen.json.' }
        [IO.File]::Replace($pending, $seen, (Join-Path $backup 'seen.before'))
    } else {
        Move-Local $pending $seen
    }
    return $true
}

foreach ($path in $mods,$layouts,$live,$layout,$seen,$backup) { Assert-LocalPath $path }
if (!(Test-Path -LiteralPath $mods -PathType Container) -or !(Test-Path -LiteralPath $layouts -PathType Container)) {
    throw 'Expected an existing Herdr home with mods and layouts.'
}
$placeholder = $null
if ($Action -eq 'Install') {
    if (Test-Path -LiteralPath $live) {
        $placeholder = (Get-Item -LiteralPath $live -Force).FullName
        if (Test-Path -LiteralPath (Join-Path $placeholder $marker) -PathType Leaf) {
            throw "Porthole is already installed at $placeholder. Use -Action Update for a new build."
        }
        Assert-EmptyDirectory $placeholder
    }
    if (Test-Path -LiteralPath $layout) {
        throw "Layout already exists: $layout. No changes made."
    }
    $source = Join-Path $layouts "$SourceLayout.json"
    Assert-LocalPath $source
    $tree = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($source))
    $handlers = @()
    foreach ($handler in $tree.link_handlers) {
        if ($handler -cin 'ssh-links','porthole') {
            if ($handlers -cnotcontains 'porthole') { $handlers += 'porthole' }
        } else { $handlers += $handler }
    }
    if ($handlers -cnotcontains 'porthole') { $handlers += 'porthole' }
    $tree | Add-Member -NotePropertyName link_handlers -NotePropertyValue $handlers -Force
} else {
    $manifest = Join-Path $live $marker
    Assert-LocalPath $manifest
    if (!(Test-Path -LiteralPath $manifest -PathType Leaf)) {
        throw "No managed Porthole installation at $live. Run .\scripts\install.ps1 for a first install."
    }
    $state = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($manifest))
    if ($state.id -cne 'herdr-porthole-v1') { throw 'Not a managed Porthole installation.' }
    if ($Action -eq 'Rollback' -and !$state.previous) {
        if ($LiveUpdate) { throw 'First-install removal requires Herdr to be closed.' }
        $Action = 'Uninstall'
    }
}
New-Item -ItemType Directory -Path $backup -Force | Out-Null
$priorMod = Join-Path $backup 'previous'
$stage = Join-Path $backup 'staged'
$savedLayout = Join-Path $backup 'layout.json'
$emptyBackup = Join-Path $backup 'empty-directory'
$changedSeen = $false
$madeLayout = $false
$replaceLayout = $false
$previousLayout = Join-Path $backup 'previous-layout.json'
$layoutChanged = $false
try {
    if ($Action -in 'Install','Update') {
        & "$PSScriptRoot\stage.ps1" -Destination $stage -HerdrHome $base
        if ($Action -eq 'Install') {
            $null = Enable-TabBar $tree $stage
            Write-Data $savedLayout $tree
            $layoutHash = (Get-FileHash -LiteralPath $savedLayout).Hash
            if ($placeholder) {
                while ($true) {
                    Assert-EmptyDirectory $placeholder
                    try {
                        Move-Local $placeholder $emptyBackup
                        break
                    } catch {
                        $cause = $_.Exception.GetBaseException()
                        $busy = ($cause.HResult -band 0xffff) -in 5,32,33
                        if (!$WaitForExit -or !$busy -or $testing -or [Console]::IsInputRedirected) {
                            throw "Cannot set aside $placeholder. Close any shell, Codex session or Explorer tab using this folder, then retry. $($cause.Message)"
                        }
                        Write-Warning "Directory is busy: $placeholder. Close terminals using it, including sessions kept alive by Herdr Core."
                        $answer = Read-Host 'Press Enter to retry or Q to cancel'
                        if ($answer -eq 'q') { throw 'Installation cancelled.' }
                        if (Get-Process -Name herdr-app,porthole -ErrorAction SilentlyContinue) {
                            throw 'Herdr or Porthole was restarted. Close it and rerun the installer.'
                        }
                    }
                }
                Assert-EmptyDirectory $emptyBackup
            }
            $changedSeen = Set-Enrollment $true
            $state = [pscustomobject]@{id='herdr-porthole-v1'; previous=$null; layoutHash=$layoutHash; enrolled=$changedSeen}
            Move-Local $savedLayout $layout
            $madeLayout = $true
        } else {
            $state.previous = $id
            if (Test-Path -LiteralPath $layout) {
                $originalHash = (Get-FileHash -LiteralPath $layout).Hash
                $tree = ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($layout))
                if (Enable-TabBar $tree $stage) {
                    if ($state.layoutHash -eq $originalHash) {
                        Write-Data $savedLayout $tree
                        $state.layoutHash = (Get-FileHash -LiteralPath $savedLayout).Hash
                        $replaceLayout = $true
                    } else {
                        Write-Warning 'Personal layout edited; keeping original tab bar.'
                    }
                }
            }
        }
        Write-Data (Join-Path $stage $marker) $state
        if ($Action -eq 'Update') { Move-Local $live $priorMod }
        Move-Local $stage $live
        if ($replaceLayout) {
            if ($originalHash -ne (Get-FileHash -LiteralPath $layout).Hash) { throw 'Layout changed during update.' }
            [IO.File]::Replace($savedLayout,$layout,$previousLayout)
            $layoutChanged = $true
        }
    } elseif ($Action -eq 'Rollback') {
        if ($state.previous -cnotmatch '^[0-9a-f]{32}$') { throw 'Invalid backup id.' }
        $restore = Join-Path $backups "$($state.previous)\previous"
        Assert-LocalPath (Join-Path $restore $marker)
        if (!(Test-Path -LiteralPath (Join-Path $restore $marker))) { throw 'Previous package is missing.' }
        $restoreLayout = Join-Path $backups "$($state.previous)\previous-layout.json"
        Assert-LocalPath $restoreLayout
        if (Test-Path -LiteralPath $restoreLayout) {
            if ((Get-FileHash -LiteralPath $layout).Hash -ne $state.layoutHash) {
                throw 'Edited layout detected: restore the managed layout before rollback.'
            }
            Copy-Item -LiteralPath $restoreLayout -Destination $savedLayout
            [IO.File]::Replace($savedLayout,$layout,$previousLayout)
            $layoutChanged = $true
        }
        Move-Local $live $priorMod
        Move-Local $restore $live
    } else {
        Move-Local $live $priorMod
        if ($state.enrolled) { $changedSeen = Set-Enrollment $false }
        if (Test-Path -LiteralPath $layout) {
            if ((Get-FileHash -LiteralPath $layout).Hash -eq $state.layoutHash) {
                Move-Local $layout $savedLayout
            } else {
                Write-Warning 'Edited main-porthole layout preserved. Remove its porthole handler manually.'
            }
        }
    }
} catch {
    if ($layoutChanged) { [IO.File]::Replace($previousLayout,$layout,(Join-Path $backup 'failed-layout.json')) }
    if ($Action -eq 'Update' -and (Test-Path -LiteralPath $priorMod) -and (Test-Path -LiteralPath $live)) {
        Move-Local $live (Join-Path $backup 'failed-update')
    }
    if ($placeholder -and (Test-Path -LiteralPath $emptyBackup) -and !(Test-Path -LiteralPath $live)) {
        Move-Local $emptyBackup $placeholder
    }
    if ((Test-Path -LiteralPath $priorMod) -and !(Test-Path -LiteralPath $live)) { Move-Local $priorMod $live }
    if ($madeLayout) { Move-Local $layout $savedLayout }
    if ($changedSeen) {
        $before = Join-Path $backup 'seen.before'
        Move-Local $seen (Join-Path $backup 'seen.failed')
        if (Test-Path -LiteralPath $before) { Move-Local $before $seen }
    }
    throw
}
Write-Host "$Action complete. Backup: $backup"
if ($Action -eq 'Install') {
    Write-Host "Installed: $live"
    Write-Host 'After starting Herdr App, switch to main-porthole to test.'
}
