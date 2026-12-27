# Runs USBPcap elevated and records only devices plugged in AFTER the capture starts,
# so other keyboards on the same root hub are not logged. Replug the K40 to include it.
# Stop by creating the stop-flag file (no elevation needed to stop).
#
#   powershell -File start-capture.ps1 -OutFile captures\raw\session.pcap
param(
    [Parameter(Mandatory)] [string] $OutFile,
    [string] $Interface = '\\.\USBPcap1',
    [string] $StopFlag = "$OutFile.stop",
    # USB address of an already-connected device to record (see decode.py output). 127 = none.
    [int] $DeviceAddress = 127,
    [switch] $Elevated
)

$ErrorActionPreference = 'Stop'
$OutFile = [IO.Path]::GetFullPath($OutFile)
$StopFlag = [IO.Path]::GetFullPath($StopFlag)

if (-not $Elevated) {
    New-Item -ItemType Directory -Force (Split-Path $OutFile) | Out-Null
    Remove-Item $StopFlag -ErrorAction SilentlyContinue
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-WindowStyle', 'Minimized', '-File', "`"$PSCommandPath`"",
        '-OutFile', "`"$OutFile`"", '-Interface', $Interface, '-StopFlag', "`"$StopFlag`"", '-DeviceAddress', $DeviceAddress, '-Elevated')
    Start-Process powershell -Verb RunAs -ArgumentList $argList
    return
}

$cmd = 'C:\Program Files\USBPcap\USBPcapCMD.exe'
# Records the given address plus anything that enumerates after start. Address 127 is never
# assigned in practice, so the default records new devices only.
$p = Start-Process $cmd -PassThru -WindowStyle Hidden -ArgumentList @(
    '-d', $Interface, '-o', "`"$OutFile`"", '-s', '65535', '-b', '1048576',
    '--devices', "$DeviceAddress", '--capture-from-new-devices')
while (-not (Test-Path $StopFlag) -and -not $p.HasExited) { Start-Sleep -Milliseconds 500 }
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }
Remove-Item $StopFlag -ErrorAction SilentlyContinue
