# Checks whether this laptop's Lenovo firmware reports a CPU temperature.
# Needs admin. Only calls GetCPUTemp and GetGPUTemp; changes nothing.
param([string]$OutFile)

$lines = @("admin: " + ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator))
try {
    $zone = Get-CimInstance -Namespace root/WMI -ClassName LENOVO_GAMEZONE_DATA -OperationTimeoutSec 10 -ErrorAction Stop
    1..12 | ForEach-Object {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $cpu = (Invoke-CimMethod -InputObject $zone -MethodName GetCPUTemp -OperationTimeoutSec 10 -ErrorAction Stop).Data
        $ms = $watch.ElapsedMilliseconds
        $gpu = (Invoke-CimMethod -InputObject $zone -MethodName GetGPUTemp -OperationTimeoutSec 10 -ErrorAction Stop).Data
        $lines += "{0:HH:mm:ss} CPU={1} GPU={2} ({3} ms)" -f (Get-Date), $cpu, $gpu, $ms
        Start-Sleep -Seconds 1
    }
} catch {
    $lines += "ERROR: " + $_.Exception.Message
}
if ($OutFile) { $lines | Out-File -FilePath $OutFile -Encoding utf8 } else { $lines }
