param([Parameter(Mandatory)][string]$HerdrHome, [Parameter(Mandatory)][string]$Destination)
$ErrorActionPreference = 'Stop'
$source = Join-Path $HerdrHome 'mods\sheet-tabs'
if (!(Test-Path -LiteralPath "$source\main.js") -or !(Test-Path -LiteralPath "$source\sidebar.js")) { return }
$content = [IO.File]::ReadAllText("$source\main.js")
$changes = [ordered]@{
    'const panelWidths = ' = 'const panelWidths = 88 + '
    'const iconWidths = ' = 'const iconWidths = 32 + '
    'const on = panel && !panel.hidden && body?.active === id;' = 'const on = id === "porthole" ? Boolean(browserTab(space, allPanes)?.active) : panel && !panel.hidden && body?.active === id;'
    'this.choosePanel(space, on ? null : id, cx)' = 'id === "porthole" ? showBrowser(space) : this.choosePanel(space, on ? null : id, cx)'
    '.when(panelIcons && enabled.includes("files"),' = ".when(panelIcons, el => el.child(panelButton(`"porthole`", `"Browser`", globe)))`n        .when(panelIcons && enabled.includes(`"files`"),"
    'const program = lead?.program;' = 'const program = lead?.mod === "porthole" ? { icon: globe, tint: true } : lead?.program;'
}
foreach ($change in $changes.GetEnumerator()) {
    if (!$content.Contains($change.Key)) {
        Write-Warning 'Unsupported sheet-tabs revision. The command palette remains available.'
        return
    }
    $content = $content.Replace($change.Key, $change.Value)
}
$prefix = 'import { browserTab, globe, showBrowser } from "./bar.js";'
Copy-Item -LiteralPath "$source\sidebar.js" -Destination $Destination -Force
[IO.File]::WriteAllText("$Destination\sheet.js", "$prefix`n$content", [Text.UTF8Encoding]::new($false))
