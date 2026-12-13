[CmdletBinding()]
param([Parameter(Mandatory)][string]$SshTarget, [ValidateRange(5,3600)][int]$Seconds=20)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$exe = Join-Path $root 'tmp\target\release\porthole.exe'
function Invoke-Tool {
    $result = & $exe @args
    if ($LASTEXITCODE) { throw "Porthole CLI failed: $LASTEXITCODE" }
    $result | ConvertFrom-Json
}
if ((Invoke-Tool tunnels list).hostPid) { throw 'Close CLI-managed routes before benchmarking.' }
$ids = @()
$manager = $null
try {
    foreach ($port in 33450..33454) {
        $state = Invoke-Tool forward $SshTarget "http://127.0.0.1:$port/porthole-benchmark"
        if (!$manager) { $manager = Get-Process -Id $state.hostPid }
        if ($state.hostPid -ne $manager.Id) { throw 'Unexpected manager change' }
        $ids += $state.id
    }
    $deadline = [DateTime]::UtcNow.AddSeconds(18)
    do {
        Start-Sleep -Milliseconds 500
        $state = Invoke-Tool tunnels list
    } while (($state.routes.state -contains 'connecting') -and [DateTime]::UtcNow -lt $deadline)
    if ($state.routes.Count -ne 5 -or @($state.routes | Where-Object { $_.state -ne 'ready' -or $_.id -notin $ids }).Count) {
        throw 'Five active isolated forwards required.'
    }
    $children = @(Get-Process -Id $state.routes.sshPid)
    & "$root\scripts\benchmark.ps1" -Scenario B04 -Seconds $Seconds -Interval 2 -Conditions 'Five idle Windows OpenSSH local forwards, one Linux target, same CLI manager. No browser. Active Herdr session, not an unloaded baseline.'
} finally {
    if ($manager -and !$manager.HasExited) {
        $routes = (Invoke-Tool tunnels list).routes
        if ($routes.Count -gt 0 -and !@($routes | Where-Object { $_.id -notin $ids }).Count) {
            $null = Invoke-Tool tunnels stop-all
        } else {
            foreach ($id in $ids) {
                if ($routes.id -contains $id) { $null = Invoke-Tool tunnels stop $id }
            }
        }
        if (!$manager.WaitForExit(5000)) { throw 'Manager still in use; verify active routes.' }
    }
}
foreach ($child in $children) { if (!$child.WaitForExit(3000)) { throw 'SSH child did not exit.' } }
Write-Host 'Verified release of five SSH children and the CLI manager.'
