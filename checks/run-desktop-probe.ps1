param([string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target\x86_64-win7-windows-msvc\release\kvm-compatibility.exe'))
$ErrorActionPreference='Stop'
$report=Join-Path $PSScriptRoot 'results\desktop-host-report.json'
$snapshot=Join-Path $PSScriptRoot 'results\desktop-host.bmp'
$started=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$process=Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru -ArgumentList @('--desktop-self-test','--report',('"'+$report+'"'),'--snapshot',('"'+$snapshot+'"'))
if(-not $process.WaitForExit(30000)){$process.Kill();throw 'Desktop probe timed out'}
$data=Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
if($process.ExitCode -ne 0 -or $data.timestamp_ms -lt $started -or -not $data.handoffs_verified -or -not $data.indication_verified -or -not $data.painted -or -not $data.automated -or $data.real_input_exercised){$data | ConvertTo-Json -Depth 4;throw 'Desktop handoff/render probe failed'}
$hash=(Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
[ordered]@{exe_sha256=$hash;exit_code=$process.ExitCode;report=$data} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $PSScriptRoot 'results\desktop-host-run.json')
[pscustomobject]@{sha256=$hash;handoffs_verified=$data.handoffs_verified;painted=$data.painted;peers=@($data.peers).Count;snapshot=$snapshot}
