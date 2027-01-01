# The key that signs updates. With one, an installed barometer only accepts
# updates that were signed with it, even if somebody took over the account on
# GitHub that offers them.
#
# Once:  .\scripts\update-key.ps1 -New private.txt
#        Keep private.txt safe and out of this folder. Whoever has it can sign
#        updates, and without it nobody can. Then, in the settings of the
#        repository under Secrets and variables, Actions, add
#          the secret   BAROMETER_PRIVATE_KEY  with what is in private.txt
#          the variable BAROMETER_UPDATE_KEY   with what this prints
#        Versions built from then on ask for signatures.
# Later: .\scripts\update-key.ps1 -Sign barometer.exe
#        reads the private key from the environment variable
#        BAROMETER_PRIVATE_KEY and writes barometer.exe.sig.
#
# Needs PowerShell 7.
param([string]$New, [string[]]$Sign)
$ErrorActionPreference = 'Stop'
$key = [Security.Cryptography.ECDsa]::Create([Security.Cryptography.ECCurve+NamedCurves]::nistP256)
function Get-Public($key) {
    $point = $key.ExportParameters($false).Q
    [Convert]::ToHexString([byte[]]($point.X + $point.Y)).ToLower()
}
if ($New) {
    if (Test-Path $New) { throw "$New exists already." }
    [IO.File]::WriteAllText(
        $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($New),
        [Convert]::ToBase64String($key.ExportPkcs8PrivateKey()))
    Get-Public $key
}
if ($Sign) {
    if (-not $env:BAROMETER_PRIVATE_KEY) { throw 'BAROMETER_PRIVATE_KEY is not set.' }
    $read = 0
    $key.ImportPkcs8PrivateKey([Convert]::FromBase64String($env:BAROMETER_PRIVATE_KEY.Trim()), [ref]$read)
    foreach ($file in $Sign) {
        $data = [IO.File]::ReadAllBytes((Resolve-Path $file).Path)
        $signature = $key.SignData($data, [Security.Cryptography.HashAlgorithmName]::SHA256)
        [IO.File]::WriteAllText((Resolve-Path $file).Path + '.sig', [Convert]::ToHexString($signature).ToLower())
        Write-Host "signed $file with the key $(Get-Public $key)"
    }
}
