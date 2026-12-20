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

Get-ChildItem $Out -File | Where-Object { $_.Name -match '\.(zip|msi|version)$' } | ForEach-Object {
    '{0}  {1}' -f (Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLower(), $_.Name
}
'release wall time: {0:n0} s' -f $sw.Elapsed.TotalSeconds
