# Launch Crosslink GUI v20 only — leave it running (no WSL, no auto-kill).
# Feature Net chain folder: crosslink_featurenet_20261001
# Seed lives outside that folder: %LOCALAPPDATA%\crosslink\crosslink_featurenet_20261001\secret.seed
# It must stay the network folder inside cache_dir from zebrad-crosslink-gui.toml.
# Starting this exe with no -c creates a new cache and a new wallet.
$ErrorActionPreference = "Stop"

$RpcUrl = "http://127.0.0.1:18232"
& "$PSScriptRoot\ensure-crosslink-gui.ps1"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host ""
Write-Host "In the GUI:"
Write-Host "  - Wait for sync (blocks one-at-a-time at tip = ready)"
Write-Host "  - Bottom-right: Receive cTAZ (faucet)"
Write-Host "  - Right panel: Copy Identity (must NOT be all zeros)"
Write-Host "  - On Staking Day: Stake, Paste Identity, 1 cTAZ"
Write-Host ""
Write-Host "When RPC is up:"
Write-Host "  .\target\release\nozy.exe config --set-crosslink-url $RpcUrl"
Write-Host "  .\target\release\nozy.exe crosslink status"
Write-Host ""
Write-Host "Do NOT start WSL background node until GUI staking works." -ForegroundColor Green
