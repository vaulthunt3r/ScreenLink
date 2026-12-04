param([switch]$TestsAlreadyRun, [string]$Python = 'python')
$ErrorActionPreference='Stop'
$projectRoot=Split-Path $PSScriptRoot -Parent
Set-Location -LiteralPath $projectRoot
New-Item -ItemType Directory -Force checks/results | Out-Null
if(-not $TestsAlreadyRun){& checks/build.ps1 -Action test -Offline *> checks/results/release-tests.log}
& checks/run-ui-probe.ps1 *> checks/results/release-render.log
& checks/run-desktop-probe.ps1 *> checks/results/release-handoffs.log
& checks/run-probe.ps1 *> checks/results/release-compatibility.log
& checks/run-lan-probe.ps1 *> checks/results/release-lan.log
& checks/inspect-pe.ps1 *> checks/results/release-pe.log
& $Python checks/check-localization.py *> checks/results/release-catalog.log
if($LASTEXITCODE -ne 0){throw 'Localization coverage failed'}
$ui=Get-Content checks/results/ui-host-run.json -Raw | ConvertFrom-Json
$desktop=Get-Content checks/results/desktop-host-run.json -Raw | ConvertFrom-Json
$tests=Get-Content checks/results/release-tests.log -Raw
[pscustomobject]@{version=$ui.report.version;exe_sha256=$ui.exe_sha256;tests=[regex]::Match($tests,'test result: ok\..+').Value;idle_ui_verified=$ui.report.idle_render_verified;two_receiver_handoffs=$desktop.report.handoffs_verified;computer_use=$false}
