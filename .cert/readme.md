# Self Signed Certificates

## Creation

The subject (`CN=...`) must match the `Publisher` in `src/templates/AppxManifest.xml`.

```pwsh
$cert = New-SelfSignedCertificate `
  -Type CodeSigningCert `
  -Subject "CN=7E60225C-94CB-4B2E-B17F-0159A11074CB" `
  -KeyAlgorithm RSA -KeyLength 2048 -HashAlgorithm SHA256 `
  -KeyExportPolicy Exportable `
  -NotAfter (Get-Date).AddYears(100) `
  -CertStoreLocation Cert:\CurrentUser\My

$password = ConvertTo-SecureString -String Seelen -Force -AsPlainText
Export-PfxCertificate -Cert $cert -FilePath .\.cert\Seelen.pfx -Password $password
Export-Certificate  -Cert $cert -FilePath .\.cert\Seelen.cer
Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -Force
```

## Usage

In this directory, you will find the self-signed certificates used in the development environment. You can add it to
your system to trust nightly msix packages.

1. Download Seelen.pfx
2. Open a powershell terminal as administrator
3. Go to the directory where you downloaded the file
4. Run the following command

```pwsh
$password = ConvertTo-SecureString -String Seelen -Force -AsPlainText
Import-PfxCertificate -FilePath .\Seelen.pfx -CertStoreLocation Cert:\LocalMachine\root -Password $password
```

> [!NOTE]
> These certificates are valid for 100 years, so they effectively never expire. If you ever need to replace them, keep
> the same subject so it still matches the manifest `Publisher`.
