<#
.SYNOPSIS  Windows release: agent MSI + version file, with sha256 lines.
.DESCRIPTION
  -EngineZip is the engine scripts/build_selkies_windows.sh cross-builds on Linux. This builds the driver
  and the agent, and packs all three with agent-rs\installer\build-msi.ps1. Everything lands in -Out:
  styx-agent-<v>-x64.msi, styx-agent-windows.version.
  Prerequisites: see build-msi.ps1 (Rust, WiX v5 + extensions), and VS Build Tools with the WDK for the driver.
.EXAMPLE   .\scripts\build_windows_release.ps1 -EngineZip C:\build\selkies-e0de415-styx-x86_64-pc-windows-gnu.zip -Out C:\build\out
#>
param(
    [Parameter(Mandatory)][string]$EngineZip,
    [string]$Out = (Join-Path (Get-Location).Path 'windows-release'),
    [string]$Version
)
$ErrorActionPreference = 'Stop'
$sw = [Diagnostics.Stopwatch]::StartNew()
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$zip = Get-Item $EngineZip

# Build StyxVDA driver if MSBuild is available
$repo = Split-Path $PSScriptRoot -Parent
$driverProj = Join-Path $repo 'drivers\styxvda\Virtual Display Driver (HDR)\SudoVDA\SudoVDA.vcxproj'
$driverOut = Join-Path $repo 'drivers\styxvda\Virtual Display Driver (HDR)\SudoVDA\x64\Release\SudoVDA'
$driverDll = Join-Path $driverOut 'StyxVDA.dll'
$driverInf = Join-Path $driverOut 'StyxVDA.inf'
$driverCat = Join-Path $driverOut 'styxvda.cat'
$msbuild = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\MSBuild\Current\Bin\MSBuild.exe'
$driverDir = $null

if (Test-Path $msbuild) {
    if (Test-Path $driverProj) {
        Write-Host "Building StyxVDA driver..."
        & $msbuild $driverProj /p:Configuration=Release /p:Platform=x64 /p:SignMode=Off /p:EnableInfVerif=false /m
        if ($LASTEXITCODE -eq 0 -and (Test-Path $driverDll) -and (Test-Path $driverInf) -and (Test-Path $driverCat)) {
            # The package and the script that trusts it on each machine, nothing else.
            $driverDir = Join-Path $Out 'driver'
            Remove-Item -Recurse -Force $driverDir -ErrorAction SilentlyContinue
            New-Item -ItemType Directory $driverDir | Out-Null
            Copy-Item $driverDll, $driverInf, $driverCat, (Join-Path $repo 'agent-rs\installer\sign-install.ps1') $driverDir
            Write-Host "Driver built: $driverDir"
        } else {
            Write-Warning "Driver build failed or output files missing; MSI will not include driver"
        }
    }
} else {
    Write-Warning "MSBuild not found at $msbuild; driver will not be built"
}

$msi = @{ EngineZip = $zip.FullName; OutDir = $Out }
if ($Version) { $msi.Version = $Version }
if ($driverDir) { $msi.DriverDir = $driverDir }
& (Join-Path $PSScriptRoot '..\agent-rs\installer\build-msi.ps1') @msi

Get-ChildItem $Out -File | Where-Object { $_.Name -match '\.(msi|version)$' } | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLower(), $_.Name
}
'release wall time: {0:n0} s' -f $sw.Elapsed.TotalSeconds
