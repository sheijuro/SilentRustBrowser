param([Parameter(Mandatory,Position=0)][string]$Path)
$ErrorActionPreference = 'Stop'
$exe = Get-Item -LiteralPath $Path
$public = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new((Join-Path $PSScriptRoot 'SilentLocalCert.cer'))
$cert = Get-Item -LiteralPath ("Cert:\CurrentUser\My\" + $public.Thumbprint)
if (!$cert.HasPrivateKey -or $cert.NotAfter -le (Get-Date)) { throw 'A valid private signing key is required.' }
$kits = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots' -ErrorAction SilentlyContinue).KitsRoot10
if (!$kits) { $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10' }
$tool = Get-ChildItem (Join-Path $kits 'bin\*\x64\signtool.exe') | Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$tool) { throw 'Windows SDK SignTool was not found.' }
& $tool.FullName sign /fd SHA256 /s My /sha1 $cert.Thumbprint $exe.FullName
if ($LASTEXITCODE) { throw "SignTool sign failed ($LASTEXITCODE)." }
& $tool.FullName verify /pa $exe.FullName
if ($LASTEXITCODE) { throw "SignTool verify failed ($LASTEXITCODE)." }
