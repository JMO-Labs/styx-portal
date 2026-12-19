<#
.SYNOPSIS  Enroll (or upgrade) this Windows workstation with a Styx portal. Run elevated.
.DESCRIPTION
  Served by the portal at /api/enroll/script.ps1; mirrors agent/enroll.sh (same E-codes).
    E00 bad arguments   E01 system requirements   E03 optional drivers (warning only)
    E05 portal unreachable / download / register failed   E06 TLS pin mismatch
    E07 install failed (see the MSI log)
.PARAMETER Server  Portal base URL, https://host[:port]
.PARAMETER Token   One-time enrollment token (not needed with -Upgrade)
.PARAMETER CaPin   sha256 fingerprint of the portal certificate (self-signed LAN portals)
.PARAMETER Upgrade Install the portal's current MSI over this machine's enrollment
#>
param(
    [string]$Server,
    [string]$Token,
    [string]$CaPin = '',
    [switch]$Upgrade
)
$ErrorActionPreference = 'Stop'
function Step($n, $m) { Write-Host "[$n/8] $m" }
function Note($m) { Write-Host "      $m" }
function Fail($code, $msg) { Write-Host "${code}: $msg" -ForegroundColor Red; exit 1 }

# 1. arguments
if (-not $Server -or ($Server -notmatch '^https://')) { Write-Host 'E00: -Server https://host[:port] is required.'; exit 2 }
if (-not $Upgrade -and -not $Token) { Write-Host 'E00: -Token is required (or use -Upgrade).'; exit 2 }
$Server = $Server.TrimEnd('/')

Step 1 'Checking system requirements (E01)'
$id = [Security.Principal.WindowsIdentity]::GetCurrent()
if (-not (New-Object Security.Principal.WindowsPrincipal $id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Fail E01 'Run this from an elevated (Administrator) PowerShell.'
}
$os = Get-CimInstance Win32_OperatingSystem
if ([int]$os.BuildNumber -lt 17763) { Fail E01 "Windows 10 1809 (build 17763) or newer is required (found build $($os.BuildNumber))." }
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { Fail E01 "x64 Windows is required (found $env:PROCESSOR_ARCHITECTURE)." }
if ($Upgrade -and -not (Test-Path "$env:ProgramData\Styx\config.json")) {
    Fail E01 '-Upgrade needs an existing enrollment (no config.json). Run a normal enroll.'
}

# TLS: with -CaPin only a certificate with exactly that SHA-256 fingerprint is accepted.
# The callback is compiled C#: a PowerShell scriptblock cannot be used here, Windows PowerShell
# 5.1 runs it on a thread without a runspace so it always fails.
Add-Type -TypeDefinition @'
using System;
using System.Net;
using System.Net.Security;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
public static class StyxPin {
    public static string Pin = "";
    public static readonly RemoteCertificateValidationCallback Callback = Check;
    public static bool Check(object s, X509Certificate cert, X509Chain chain, SslPolicyErrors e) {
        if (Pin.Length == 0) return e == SslPolicyErrors.None;
        using (var sha = SHA256.Create()) {
            var h = BitConverter.ToString(sha.ComputeHash(cert.GetRawCertData())).Replace("-", "").ToLowerInvariant();
            return h == Pin;
        }
    }
}
'@
[StyxPin]::Pin = (($CaPin -replace '^sha256[:/=]', '') -replace '[:\s]', '').ToLowerInvariant()
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
[Net.ServicePointManager]::ServerCertificateValidationCallback = [StyxPin]::Callback

Step 2 'Checking server reachability (E05/E06)'
function Get-Bytes($path) {
    $wc = New-Object Net.WebClient
    try { return $wc.DownloadData("$Server$path") } finally { $wc.Dispose() }
}
try { [void](Get-Bytes '/api/health') } catch {
    $m = $_.Exception.ToString()
    if ($m -match 'SSL|TLS|certificate|trust') { Fail E06 "TLS certificate check failed for $Server (wrong server, MITM, or wrong -CaPin)." }
    Fail E05 "Cannot reach $Server from this machine ($($_.Exception.Message)). Use the portal's LAN address."
}
Note 'server reachable'

Step 3 'Finding the current agent build (E05)'
try { $ver = [Text.Encoding]::ASCII.GetString((Get-Bytes '/api/enroll/artifacts/styx-agent-windows.version')).Trim() -split '\s+' }
catch { Fail E05 'The portal has no Windows agent build (styx-agent-windows.version). Publish one with scripts\build_windows_agent.ps1.' }
if ($ver.Count -lt 2 -or $ver[0] -notmatch '^\d+\.\d+\.\d+$' -or $ver[1] -notmatch '^[0-9a-f]{64}$') { Fail E05 'Malformed styx-agent-windows.version on the portal.' }
$version, $sha = $ver[0], $ver[1]
$name = "styx-agent-$version-x64.msi"
Note "agent $version"

Step 4 'Downloading the installer (E05)'
$dir = Join-Path $env:TEMP ("styx-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $dir | Out-Null
$msi = Join-Path $dir $name
try { [IO.File]::WriteAllBytes($msi, (Get-Bytes "/api/enroll/artifacts/$name")) } catch { Fail E05 "Could not download $name ($($_.Exception.Message))." }
if ((Get-FileHash -Algorithm SHA256 $msi).Hash.ToLower() -ne $sha) { Remove-Item -Recurse -Force $dir; Fail E05 "sha256 mismatch for $name. Server mid-publish? Retry." }
Note 'sha256 verified'

Step 5 'Installing optional drivers (E03, best effort)'
function Winget-Install($id) {
    $w = Get-Command winget -ErrorAction SilentlyContinue
    if (-not $w) { Note "WARNING (E03): winget not found; install $id manually."; return }
    & winget install --id $id -e --silent --accept-package-agreements --accept-source-agreements 2>&1 | Out-Null
    # 0 = installed; -1978335189 = already installed / no applicable upgrade
    if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) { Note "WARNING (E03): $id was not installed (winget $LASTEXITCODE). Gamepad / virtual display features may be missing." }
}
Winget-Install 'ViGEm.ViGEmBus'
Winget-Install 'Parsec.ParsecVDD'
# Browser microphone: Windows has no virtual mic, the engine plays the voice into VB-Audio's
# cable and apps record "CABLE Output". Not on winget: vendor zip, pinned by sha256.
function Install-VbCable {
    if (Get-PnpDevice -FriendlyName 'VB-Audio Virtual Cable' -ErrorAction SilentlyContinue | Where-Object Status -eq 'OK') { Note 'VB-Cable present'; return }
    $zip = Join-Path $dir 'vbcable.zip'
    & curl.exe -sSfL --proto '=https' -o $zip 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip'
    if ($LASTEXITCODE -ne 0) { Note 'WARNING (E03): VB-Cable download failed; the browser microphone will not reach apps.'; return }
    if ((Get-FileHash -Algorithm SHA256 $zip).Hash -ne 'B950E39F01AF1D04EA623C8F6D8EB9B6EA5C477C637295FABF20631C85116BFB') {
        Note 'WARNING (E03): VB-Cable package changed upstream (sha256); not installed.'; return
    }
    Expand-Archive -Force $zip (Join-Path $dir 'vbcable')
    $setup = Join-Path $dir 'vbcable\VBCABLE_Setup_x64.exe'
    $sig = Get-AuthenticodeSignature $setup
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'BUREL VINCENT') { Note 'WARNING (E03): VB-Cable installer signature invalid; not installed.'; return }
    $p = Start-Process -Wait -PassThru $setup -ArgumentList '-i', '-h'
    if ($p.ExitCode -ne 0) { Note "WARNING (E03): VB-Cable setup exited $($p.ExitCode)." } else { Note 'VB-Cable installed (microphone)' }
}
Install-VbCable

Step 6 'Installing the agent (E07)'
$log = Join-Path $dir 'msi.log'
$msiArgs = @('/i', "`"$msi`"", '/qn', '/norestart', '/l*v', "`"$log`"")
$tokenFile = Join-Path "$env:ProgramData\Styx" 'enroll.token'
if (-not $Upgrade) {
    # The token goes through a file in a SYSTEM/Administrators-only folder, never onto a command
    # line: the MSI log records every custom-action command line verbatim.
    # Standard users can create folders under ProgramData, so never reuse one we didn't make:
    # anything not Administrators/SYSTEM-owned with a protected DACL is moved aside, and the new
    # folder is created with its DACL in place (same rule as the agent's secure_state_dir).
    $sd = Split-Path $tokenFile
    $sddl = 'O:BAG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)'
    $ok = @('S-1-5-18', 'S-1-5-32-544')   # SYSTEM, Administrators (SIDs: names are localized)
    function Test-Trusted($path) {
        $item = Get-Item -LiteralPath $path -Force
        if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return $false }
        $acl = Get-Acl -LiteralPath $path
        $sid = [Security.Principal.SecurityIdentifier]
        if (-not $acl.AreAccessRulesProtected) { return $false }
        if ($ok -notcontains $acl.GetOwner($sid).Value) { return $false }
        foreach ($r in $acl.GetAccessRules($true, $true, $sid)) {
            if ($ok -notcontains $r.IdentityReference.Value) { return $false }
        }
        return $true
    }
    if ((Test-Path -LiteralPath $sd) -and -not (Test-Trusted $sd)) {
        $aside = "$sd.untrusted-$([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())"
        Move-Item -LiteralPath $sd -Destination $aside -Force
        Note "WARNING: moved an untrusted $sd aside to $aside"
    }
    if (-not (Test-Path -LiteralPath $sd)) {
        $ds = New-Object Security.AccessControl.DirectorySecurity
        $ds.SetSecurityDescriptorSddlForm($sddl)
        [void][IO.Directory]::CreateDirectory($sd, $ds)
    }
    # Re-check after creating: a racing standard user could have made the folder in between.
    if (-not (Test-Trusted $sd)) { Fail 7 "$sd is not a SYSTEM/Administrators-only folder; refusing to write the enroll token." }
    Remove-Item -LiteralPath $tokenFile -Force -ErrorAction SilentlyContinue
    # The file carries its own protected DACL, so it never inherits from the parent; CreateNew fails on any existing file.
    $fsec = New-Object Security.AccessControl.FileSecurity
    $fsec.SetSecurityDescriptorSddlForm('O:BAG:SYD:P(A;;FA;;;SY)(A;;FA;;;BA)')
    $fs = New-Object IO.FileStream($tokenFile, [IO.FileMode]::CreateNew, [Security.AccessControl.FileSystemRights]::Write,
        [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $fsec)
    try { $b = [Text.Encoding]::UTF8.GetBytes($Token); $fs.Write($b, 0, $b.Length) } finally { $fs.Dispose() }
    $msiArgs += "STYX_SERVER=`"$Server`""
    if ($CaPin) { $msiArgs += "STYX_CA_PIN=`"$CaPin`"" }
}
$p = Start-Process -FilePath msiexec.exe -ArgumentList $msiArgs -Wait -PassThru
Remove-Item -Force $tokenFile -ErrorAction SilentlyContinue
if ($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010) {
    $why = ''
    if (Test-Path $log) {
        $hit = Select-String -Path $log -Pattern 'CustomAction EnrollAgent\w* returned actual error code (\d+)' | Select-Object -First 1
        if ($hit) { $n = [int]$hit.Matches[0].Groups[1].Value; $why = " (enroll step failed: E{0:D2}; see $env:ProgramData\Styx\logs\enroll.log)" -f $n }
    }
    Fail E07 "msiexec exited $($p.ExitCode)$why. MSI log: $log"
}

Step 7 'Waiting for the service'
$svc = $null
for ($i = 0; $i -lt 30; $i++) {
    $svc = Get-Service StyxAgent -ErrorAction SilentlyContinue
    if ($svc -and $svc.Status -eq 'Running') { break }
    Start-Sleep 1
}
if (-not $svc -or $svc.Status -ne 'Running') { Fail E07 'The StyxAgent service is not running. See C:\ProgramData\Styx\logs\agent.log.' }

Step 8 'Status'
Start-Sleep 3
& "$env:ProgramFiles\Styx\Agent\styx-agent.exe" status
Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
Write-Host 'Done.'
