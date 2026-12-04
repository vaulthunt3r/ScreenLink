param([string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target\x86_64-win7-windows-msvc\release\kvm-compatibility.exe'))
$ErrorActionPreference = 'Stop'
$results = Join-Path $PSScriptRoot 'results'
New-Item -ItemType Directory -Force $results | Out-Null
$report = Join-Path $results 'lan-host-report.json'
$snapshot = Join-Path $results 'lan-connected.bmp'
$started = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$process = Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru -ArgumentList @('--lan-self-test','--report',('"' + $report + '"'),'--snapshot',('"' + $snapshot + '"'))
if (-not $process.WaitForExit(30000)) { $process.Kill(); throw 'LAN probe exceeded 30 seconds' }
if ($process.ExitCode -ne 0) {
    if (Test-Path -LiteralPath $report) { Get-Content -LiteralPath $report -Raw }
    throw "LAN probe exited with $($process.ExitCode)"
}
$data = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
$secondPath = Join-Path $results 'lan-host-report-peer2-1.json'
$second = Get-Content -LiteralPath $secondPath -Raw | ConvertFrom-Json
$hash = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
if ($data.created_unix_ms -lt $started -or $data.executable_sha256 -ne $hash -or -not $data.automated_loopback_test -or -not $data.local_approved -or -not $data.peer_approved -or -not $data.connected_once -or -not $data.gui_window_created -or -not $data.gui_painted -or $data.echoes_received -lt 1 -or $data.peer_probes_received -lt 1) { throw 'LAN report is stale or failed' }
foreach ($peer in @($data,$second)) {
    if ($peer.created_unix_ms -lt $started -or $peer.executable_sha256 -ne $hash -or -not $peer.automated_loopback_test -or -not $peer.input_simulated -or $peer.input_sent -ne 6 -or $peer.input_mode -ne 'local' -or $peer.input_pending_release -ne 0 -or -not $peer.connected_once) { throw 'Two-peer input GUI check failed or stale' }
}
[ordered]@{exe_sha256=$hash;exit_code=$process.ExitCode;report=$data;second_report=$second;two_peers_verified=$true;real_sendinput_exercised=$false} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $results 'lan-host-run.json')
$data | ConvertTo-Json -Depth 8
