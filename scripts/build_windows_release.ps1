<#
.SYNOPSIS  Reproducible Windows release: selkies engine zip + agent MSI + version file, with sha256 lines.
.DESCRIPTION
  Runs build_selkies_windows.ps1 (patched upstream engine) and agent-rs\installer\build-msi.ps1 consuming
  that zip. Everything lands in -Out: selkies-*.zip, styx-agent-<v>-x64.msi, styx-agent-windows.version.
  Prerequisites: see build_selkies_windows.ps1 and build-msi.ps1 (Rust, WiX v5 + extensions, VS Build Tools,
  vcpkg libs, NASM, CMake, Git, LLVM).
.EXAMPLE   .\scripts\build_windows_release.ps1 -Out C:\build\out -WebDist C:\spike\web -Work C:\build\engine
#>
param(
    [string]$Out = (Join-Path (Get-Location).Path 'windows-release'),
    [string]$WebDist,
    [string]$Work = 'C:\build\engine',
    [string]$Version,
    [int]$Styx = 1,
    [string]$Vcpkg = 'C:\vcpkg'
)
$ErrorActionPreference = 'Stop'
$sw = [Diagnostics.Stopwatch]::StartNew()
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

$eng = @{ Out = $Out; Work = $Work; Styx = $Styx; Vcpkg = $Vcpkg }
if ($WebDist) { $eng.WebDist = $WebDist }
& (Join-Path $PSScriptRoot 'build_selkies_windows.ps1') @eng
$zip = Get-ChildItem $Out -Filter 'selkies-*.zip' | Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $zip) { throw 'engine build produced no zip' }

$msi = @{ EngineZip = $zip.FullName; OutDir = $Out }
if ($Version) { $msi.Version = $Version }
& (Join-Path $PSScriptRoot '..\agent-rs\installer\build-msi.ps1') @msi

Get-ChildItem $Out -File | Where-Object { $_.Name -match '\.(zip|msi|version)$' } | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLower(), $_.Name
}
'release wall time: {0:n0} s' -f $sw.Elapsed.TotalSeconds
