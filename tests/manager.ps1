[CmdletBinding()]
param([Parameter(Mandatory)][string]$SshTarget)
$ErrorActionPreference = 'Stop'
$exe = Join-Path (Split-Path $PSScriptRoot) 'tmp\target\release\porthole.exe'
function Invoke-Tool {
    $result = & $exe @args
    if ($LASTEXITCODE) { throw "Porthole CLI failed: $LASTEXITCODE" }
    $result | ConvertFrom-Json
}
function Start-Lease([string]$Machine) {
    $identity = ConvertTo-Json -InputObject @($Machine,"lease-test") -Compress
    Invoke-Tool forward $SshTarget 'http://127.0.0.1:33447/lease-test' 'default' $identity 2
}
if ((Invoke-Tool tunnels list).hostPid) { throw 'Close CLI-managed test routes first.' }
$leases = @()
try {
    $first = Start-Lease 'lease-one'
    $leases += $first.id
    $hostProcess = Get-Process -Id $first.hostPid
    $second = Start-Lease 'lease-two'
    $leases += $second.id
    if ($first.hostPid -ne $second.hostPid -or $first.id -eq $second.id) { throw 'Wrong manager or machine isolation' }
    $end = [DateTime]::UtcNow.AddSeconds(18)
    do {
        Start-Sleep -Milliseconds 500
        $state = Invoke-Tool tunnels list
    } while (($state.routes.state -contains 'connecting') -and [DateTime]::UtcNow -lt $end)
    if ($state.routes.Count -ne 2 -or @($state.routes | Where-Object state -ne 'ready').Count) {throw 'SSH routes unavailable'}
    $one = $state.routes | Where-Object id -eq $first.id
    $two = $state.routes | Where-Object id -eq $second.id
    if ($one.port -eq $two.port -or $one.sshPid -eq $two.sshPid) {throw 'Different identities share a listener'}
    $ssh1 = Get-Process -Id $one.sshPid
    $ssh2 = Get-Process -Id $two.sshPid
    $reuse = Start-Lease 'lease-one'
    if ($reuse.id -ne $first.id -or $reuse.routes.Count -ne 2) {throw 'Same target not reused'}
    $null = Invoke-Tool tunnels stop $second.id
    if (!$ssh2.WaitForExit(4000) -or $ssh1.HasExited) {throw 'Incorrect stop scope'}
    $idle = Invoke-Tool tunnels unpin $first.id
    if ($idle.routes.state -notcontains 'idle') {throw 'No countdown'}
    $null = Invoke-Tool tunnels pin $first.id
    if ($ssh1.WaitForExit(2400)) {throw 'Pin did not prevent release'}
    $null = Invoke-Tool tunnels unpin $first.id
    if (!$hostProcess.WaitForExit(5000) -or !$ssh1.WaitForExit(3000)) {throw 'Leaked host or SSH process'}
    if ((Invoke-Tool tunnels list).hostPid) {throw 'Empty query started a host'}
    Write-Host 'Passed: per-machine separation, reuse, stop scope, pin, release and idle exit.'
} finally {
    foreach ($id in $leases) {
        if ((Invoke-Tool tunnels list).routes.id -contains $id) { $null = Invoke-Tool tunnels stop $id }
    }
}
