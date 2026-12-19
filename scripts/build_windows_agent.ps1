<#
.SYNOPSIS  Build the Windows agent MSI and publish it to the portal's artifact cache.
.EXAMPLE   .\scripts\build_windows_agent.ps1 -EngineZip C:\build\selkies-windows.zip -Artifacts C:\portal\data\artifacts
#>
param(
    [Parameter(Mandatory)][string]$Artifacts,
    [string]$EngineZip,
    [string]$EngineDir,
    [string]$Version
)
$ErrorActionPreference = 'Stop'
$args2 = @{ OutDir = $Artifacts }
foreach ($k in 'EngineZip', 'EngineDir', 'Version') { if ((Get-Variable $k).Value) { $args2[$k] = (Get-Variable $k).Value } }
& (Join-Path $PSScriptRoot '..\agent-rs\installer\build-msi.ps1') @args2
