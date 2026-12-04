param([string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target\x86_64-win7-windows-msvc\release\kvm-compatibility.exe'))
$ErrorActionPreference='Stop'
$report=Join-Path $PSScriptRoot 'results\ui-host-report.json'
$snapshot=Join-Path $PSScriptRoot 'results\ui-status.bmp'
$started=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$process=Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru -ArgumentList @('--ui-self-test','--report',('"'+$report+'"'),'--snapshot',('"'+$snapshot+'"'))
if(-not $process.WaitForExit(30000)){$process.Kill();throw 'UI probe timed out'}
$data=Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
if($process.ExitCode -ne 0 -or $data.timestamp_ms -lt $started -or -not $data.button_layout_verified -or -not $data.idle_render_verified -or -not $data.responsive_ui_verified -or -not $data.pairing_ui_verified -or -not $data.discovery_ui_verified -or -not $data.manual_report_verified -or -not $data.shortcuts_transfer_verified -or -not $data.localization_verified -or -not $data.preferences_verified -or -not $data.indication_verified -or -not $data.painted -or -not $data.render_fixture -or $data.real_input_exercised){throw ('UI probe failed: '+$data.status)}
$hash=(Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
if($data.executable_sha256 -ne $hash){throw 'Stale UI report'}
[ordered]@{exe_sha256=$hash;exit_code=$process.ExitCode;report=$data} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $PSScriptRoot 'results\ui-host-run.json')
[pscustomobject]@{sha256=$hash;idle_render_verified=$data.idle_render_verified;painted=$data.painted;snapshot=$snapshot}
