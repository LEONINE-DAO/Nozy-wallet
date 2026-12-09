# Start the Windows Crosslink GUI (v20) when it is not already running.
# Scheduled tasks:
#   CrosslinkGUI-Watchdog      every 30 minutes
#   CrosslinkGUI-StartAtLogon  after sign-in
#   CrosslinkGUI-OnCrash       after an Application Error event
# Starting this exe with no -c creates a new cache and a new wallet.
param(
    [switch]$Quiet
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path $PSScriptRoot -Parent
$GuiExe = Join-Path $RepoRoot "tools\crosslink\zebra-crosslink_v20_win32.exe"
$GuiConfig = Join-Path $env:LOCALAPPDATA "zebra\zebrad-crosslink-gui.toml"
$FeatureNetCacheName = "crosslink_featurenet_20261001"
$LogFile = Join-Path $env:LOCALAPPDATA "zebra\crosslink-gui-watchdog.log"

function Write-WatchLog([string]$Message) {
    $line = "{0:yyyy-MM-dd HH:mm:ss} {1}" -f (Get-Date), $Message
    if (-not $Quiet) {
        Write-Host $line
    }
    $dir = Split-Path $LogFile -Parent
    if (-not (Test-Path $dir)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    Add-Content -Path $LogFile -Value $line -Encoding utf8
}

function Get-CrosslinkGuiProcess {
    Get-CimInstance Win32_Process -Filter "Name = 'zebra-crosslink_v20_win32.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.ExecutablePath -and ($_.ExecutablePath -ieq $GuiExe) }
}

if (-not (Test-Path $GuiExe)) {
    Write-WatchLog "missing exe $GuiExe"
    exit 1
}

if (-not (Test-Path $GuiConfig)) {
    Write-WatchLog "missing config $GuiConfig"
    exit 1
}

$cacheDir = Join-Path $env:LOCALAPPDATA "zebra\zebra_crosslink_workshop_season_one_v3_ehtedht_cache_delete_me\$FeatureNetCacheName"
$seed = Join-Path $env:LOCALAPPDATA "crosslink\crosslink_featurenet_20261001\secret.seed"
if (-not (Test-Path $cacheDir)) {
    Write-WatchLog "missing Feature Net cache $cacheDir"
    exit 1
}
if (-not (Test-Path $seed) -or (Get-Item $seed).Length -ne 32) {
    Write-WatchLog "missing migrated seed $seed"
    exit 1
}

$running = @(Get-CrosslinkGuiProcess)
if ($running.Count -gt 0) {
    Write-WatchLog ("already running pid={0}" -f $running[0].ProcessId)
    exit 0
}

Write-WatchLog "starting $GuiExe"
Start-Process -FilePath $GuiExe -ArgumentList @("-c", $GuiConfig) | Out-Null
Start-Sleep -Seconds 3

$started = @(Get-CrosslinkGuiProcess)
if ($started.Count -gt 0) {
    Write-WatchLog ("started pid={0}" -f $started[0].ProcessId)
    exit 0
}

Write-WatchLog "start failed; process not found after launch"
exit 1
