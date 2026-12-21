<#
  Trust and install the Styx virtual display driver on this machine (styx-agent runs this as
  SYSTEM; see agent-rs/crates/styx-win/src/driver.rs).
  -Pkg <dir>: sign <dir>\styxvda.cat with a certificate made for this machine, trusted as a root
  and a publisher, whose private key is deleted once the catalog is signed; then add the
  package to the driver store.
  -Remove: delete this machine's Styx certificates.
#>
param([string]$Pkg, [switch]$Remove)
$ErrorActionPreference = 'Stop'
$Subject = 'CN=Styx Virtual Display (this PC)'

function Remove-StyxCerts {
    foreach ($store in 'My', 'Root', 'TrustedPublisher') {
        foreach ($c in Get-ChildItem "Cert:\LocalMachine\$store" | Where-Object Subject -eq $Subject) {
            # -DeleteKey binds only with a literal Cert: path, and only My holds keys.
            $path = "Cert:\LocalMachine\$store\$($c.Thumbprint)"
            if ($store -eq 'My') { Remove-Item -LiteralPath $path -DeleteKey } else { Remove-Item -LiteralPath $path }
        }
    }
}

if ($Remove) { Remove-StyxCerts; exit 0 }
if (-not $Pkg -or -not (Test-Path -LiteralPath $Pkg -PathType Container)) { throw "-Pkg <dir> required" }

Remove-StyxCerts
$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $Subject `
    -CertStoreLocation Cert:\LocalMachine\My -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 `
    -NotAfter (Get-Date).AddYears(30) -KeyExportPolicy NonExportable
try {
    foreach ($name in 'Root', 'TrustedPublisher') {
        $store = [Security.Cryptography.X509Certificates.X509Store]::new($name, 'LocalMachine')
        $store.Open('ReadWrite')
        $store.Add([Security.Cryptography.X509Certificates.X509Certificate2]::new($cert.RawData))
        $store.Close()
    }
    $sig = Set-AuthenticodeSignature -LiteralPath (Join-Path $Pkg 'styxvda.cat') -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne 'Valid') { throw "catalog signature: $($sig.Status) $($sig.StatusMessage)" }
} finally {
    Remove-Item "Cert:\LocalMachine\My\$($cert.Thumbprint)" -DeleteKey
}
$out = & pnputil.exe /add-driver (Join-Path $Pkg 'StyxVDA.inf') /install
# 3010 = reboot needed, 259 = package already installed and current
if ($LASTEXITCODE -notin 0, 259, 3010) { throw "pnputil /add-driver exited $LASTEXITCODE`: $($out -join ' ')" }
