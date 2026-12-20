<#
.SYNOPSIS  Build styx-agent-<version>-x64.msi and styx-agent-windows.version.
.DESCRIPTION
  Needs the Rust toolchain and WiX v5 (dotnet tool install --global wix, then
  wix extension add -g WixToolset.Firewall.wixext/5.0.2 WixToolset.Util.wixext/5.0.2).
  The engine (selkies.exe + web client) comes from -EngineZip or -EngineDir.
  styx-agent-windows.version holds "<version> <msi sha256>"; the portal serves it next to the MSI
  (ARTIFACT_CACHE_DIR) and enroll.ps1 reads both from it.
#>
param(
    [string]$Version,
    [string]$EngineZip,
    [string]$EngineDir,
    [string]$OutDir = (Join-Path $PSScriptRoot 'out'),
    [string]$ServiceArgs = 'service',
    [string]$DriverDir,
    [switch]$SkipBuild,
    # Test only: label the MSI with a version the exe does not report. The updater's health gate
    # then never confirms it, which exercises the rollback path.
    [switch]$AllowVersionMismatch
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:USERPROFILE\.dotnet\tools;$env:Path"

if (-not $Version) {
    $m = Select-String -Path (Join-Path $root 'bins\styx-agent\Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    $Version = $m.Matches[0].Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must be x.y.z (got '$Version')" }

if (-not $SkipBuild) {
    Push-Location $root
    $ErrorActionPreference = 'Continue'   # cargo logs to stderr
    try { cargo build --release -p styx-agent; if ($LASTEXITCODE) { throw 'cargo build failed' } } finally { Pop-Location; $ErrorActionPreference = 'Stop' }
}
$exe = Join-Path $root 'target\release\styx-agent.exe'
if (-not (Test-Path $exe)) { throw "missing $exe" }
$reported = (& $exe --version) -replace '^styx-agent\s+', ''
if ($reported -ne $Version -and -not $AllowVersionMismatch) { throw "styx-agent.exe reports $reported but the MSI would be $Version" }

$tmp = $null
if ($EngineZip) {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ("styx-engine-" + [guid]::NewGuid())
    Expand-Archive -LiteralPath $EngineZip -DestinationPath $tmp
    $EngineDir = $tmp
}
if (-not $EngineDir -or -not (Test-Path (Join-Path $EngineDir 'selkies.exe'))) { throw 'engine: pass -EngineZip or -EngineDir containing selkies.exe' }

New-Item -ItemType Directory -Force $OutDir | Out-Null
$msi = Join-Path $OutDir "styx-agent-$Version-x64.msi"
try {
    $wixArgs = @('-arch', 'x64', '-ext', 'WixToolset.Firewall.wixext', '-ext', 'WixToolset.Util.wixext',
                 '-d', "Version=$Version", '-d', "AgentExe=$exe", '-d', "EngineDir=$EngineDir", '-d', "ServiceArgs=$ServiceArgs",
                 '-o', $msi, (Join-Path $PSScriptRoot 'Product.wxs'))
    if ($DriverDir) {
        $wixArgs = @('-d', "DriverDir=$DriverDir") + $wixArgs
    }
    & wix build @wixArgs
    if ($LASTEXITCODE) { throw 'wix build failed' }
} finally { if ($tmp) { Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue } }

$sha = (Get-FileHash -Algorithm SHA256 $msi).Hash.ToLower()
Set-Content -NoNewline -Encoding ascii -Path (Join-Path $OutDir 'styx-agent-windows.version') -Value "$Version $sha"
Write-Host "built $msi ($sha)"
