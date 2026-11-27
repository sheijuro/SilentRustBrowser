$ErrorActionPreference = 'Stop'
$compiler = @(
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe')
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')
    (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source
) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
if (!$compiler) { throw 'Inno Setup 6 (ISCC.exe) was not found.' }
$sign = Join-Path $PSScriptRoot 'sign.ps1'
$browser = Join-Path $PSScriptRoot '..\target\release\silent.exe'
& $sign $browser
$hostExe = (Get-Process -Id $PID).Path
$signCommand = '/SSilentLocal=$q' + $hostExe + '$q -NoProfile -NonInteractive -File $q' + $sign + '$q $f'
$version = (Get-Item -LiteralPath $browser).VersionInfo.ProductVersion
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "Unexpected browser version: $version" }
& $compiler "/DAppVersion=$version" '/DLocalSigning=1' $signCommand (Join-Path $PSScriptRoot 'SilentSetup.iss')
if ($LASTEXITCODE) { throw "Inno Setup compilation failed ($LASTEXITCODE)." }
$setup = Join-Path $PSScriptRoot 'SilentSetup.exe'
$public = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new((Join-Path $PSScriptRoot 'SilentLocalCert.cer'))
foreach ($file in @($browser, $setup)) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $public.Thumbprint) { throw "Invalid signature: $file" }
    Get-Item -LiteralPath $file | Select-Object FullName, Length
}

