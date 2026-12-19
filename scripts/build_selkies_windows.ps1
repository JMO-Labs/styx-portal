<#
.SYNOPSIS
  Build the Styx Windows selkies engine: upstream PR #758 head + docs/upstream/windows/*.patch.
.DESCRIPTION
  Reproduces the VM build. Needs the toolchain from the bootstrap (VS Build Tools VCTools, rustup MSVC,
  Git, LLVM, CMake, NASM, vcpkg x64-windows: pkgconf x264 x265 libvpx svt-av1 dav1d libde265 opus)
  and the web client built on Linux by scripts/ci/build-web.sh (copy its dist/web here, -WebDist).
  Output: selkies-<sha7>-styx<N>-x86_64-pc-windows-msvc.zip (selkies.exe, selkies-display-agent.exe, runtime DLLs).
.EXAMPLE
  .\build_selkies_windows.ps1 -WebDist C:\spike\web -Styx 1
#>
param(
  [string]$WebDist = 'C:\spike\web',
  [int]$Styx = 1,
  [string]$Work = 'C:\build\selkies',
  [string]$Out = (Get-Location).Path,
  [string]$Vcpkg = 'C:\vcpkg',
  [string]$PatchDir = (Join-Path $PSScriptRoot '..\docs\upstream\windows')
)
$ErrorActionPreference = 'Stop'
$Sha = '5923b3f5c36af5b69702c3b3d711f0e87a118dd0'
$Target = 'x86_64-pc-windows-msvc'
$Dlls = 'dav1d.dll', 'fastfeat.dll', 'libde265.dll', 'libx264-165.dll', 'libx265.dll', 'opus.dll', 'SvtAv1Enc.dll'

function Need($cmd) { if (-not (Get-Command $cmd -ErrorAction SilentlyContinue)) { throw "missing $cmd; run the toolchain bootstrap first" } }
'git', 'cargo', 'cmake', 'nasm' | ForEach-Object { Need $_ }
if (-not (Test-Path "$WebDist\index.html")) { throw "no web client at $WebDist (build it with scripts/ci/build-web.sh on Linux and copy dist/web)" }
$patches = Get-ChildItem $PatchDir -Filter '*.patch' | Sort-Object Name
if (-not $patches) { throw "no patches in $PatchDir" }

$vi = "$Vcpkg\installed\x64-windows"
$env:PKG_CONFIG = "$vi\tools\pkgconf\pkgconf.exe"
$env:PKG_CONFIG_PATH = "$vi\lib\pkgconfig"
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
$env:SELKIES_WEB_DIST = (Resolve-Path $WebDist).Path

if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
New-Item -ItemType Directory -Force $Work | Out-Null
git init -q $Work
git -C $Work remote add origin https://github.com/contiora-dev/selkies
git -C $Work fetch -q --depth 1 origin $Sha
git -C $Work checkout -q FETCH_HEAD
git -C $Work -c user.name=styx-build -c user.email=build@localhost am --3way ($patches.FullName)
if ($LASTEXITCODE) { throw 'git am failed' }

Push-Location $Work
try {
  cargo build --release --target $Target -p selkies -p selkies-display-agent
  if ($LASTEXITCODE) { throw 'cargo build failed' }
} finally { Pop-Location }

$short = $Sha.Substring(0, 7)
$name = "selkies-$short-styx$Styx-$Target"
$stage = Join-Path $Work "stage\$name"
New-Item -ItemType Directory -Force $stage | Out-Null
$rel = "$Work\target\$Target\release"
Copy-Item "$rel\selkies.exe", "$rel\selkies-display-agent.exe" $stage
foreach ($d in $Dlls) { Copy-Item "$vi\bin\$d" $stage }
$zip = Join-Path $Out "$name.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path "$stage\*" -DestinationPath $zip
Write-Host "wrote $zip"
