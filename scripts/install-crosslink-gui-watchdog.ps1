# Point the Crosslink GUI watchdog at ensure-crosslink-gui.ps1 and check every 30 minutes.
# Removes ZebradWSL-Watchdog. Mainnet zebrad still starts at logon.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\install-crosslink-gui-watchdog.ps1
param(
    [int]$Minutes = 30
)

$ErrorActionPreference = "Stop"

if ($Minutes -lt 1) {
    throw "Minutes must be at least 1"
}

$EnsureScript = Join-Path $PSScriptRoot "ensure-crosslink-gui.ps1"
if (-not (Test-Path $EnsureScript)) {
    throw "Missing $EnsureScript"
}

$task = Get-ScheduledTask -TaskName "CrosslinkGUI-Watchdog" -ErrorAction SilentlyContinue
if (-not $task) {
    throw "CrosslinkGUI-Watchdog is not registered. Logon and crash tasks were not recreated."
}

[xml]$xml = Export-ScheduledTask -TaskName "CrosslinkGUI-Watchdog"
$ns = New-Object System.Xml.XmlNamespaceManager($xml.NameTable)
$ns.AddNamespace("t", "http://schemas.microsoft.com/windows/2004/02/mit/task")
$interval = $xml.SelectSingleNode("//t:TimeTrigger/t:Repetition/t:Interval", $ns)
if (-not $interval) {
    throw "CrosslinkGUI-Watchdog has no time-trigger repetition interval"
}
$interval.InnerText = "PT${Minutes}M"

$description = $xml.SelectSingleNode("//t:Description", $ns)
if ($description) {
    $description.InnerText = "Restart the Windows Crosslink GUI if it is not running. Checks every $Minutes minutes."
}

Register-ScheduledTask -TaskName "CrosslinkGUI-Watchdog" -Xml $xml.OuterXml -Force | Out-Null
Enable-ScheduledTask -TaskName "CrosslinkGUI-Watchdog" | Out-Null
Write-Host "CrosslinkGUI-Watchdog checks every $Minutes minutes." -ForegroundColor Green

$zebraWatchdog = Get-ScheduledTask -TaskName "ZebradWSL-Watchdog" -ErrorAction SilentlyContinue
if ($zebraWatchdog) {
    if ($zebraWatchdog.State -eq "Running") {
        Stop-ScheduledTask -TaskName "ZebradWSL-Watchdog" -ErrorAction SilentlyContinue
    }
    Unregister-ScheduledTask -TaskName "ZebradWSL-Watchdog" -Confirm:$false
    Write-Host "Removed ZebradWSL-Watchdog." -ForegroundColor Yellow
} else {
    Write-Host "ZebradWSL-Watchdog was already gone."
}

Write-Host "ZebradWSL-StartAtLogon is unchanged."
Write-Host "Crosslink logon and crash tasks still call $EnsureScript"
