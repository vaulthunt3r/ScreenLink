param([string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target\x86_64-win7-windows-msvc\release\kvm-compatibility.exe'))
$ErrorActionPreference = 'Stop'
$results = Join-Path $PSScriptRoot 'results'
New-Item -ItemType Directory -Force $results | Out-Null
$report = Join-Path $results 'host-report.json'
$snapshot = Join-Path $results 'host-window.bmp'
$started = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$process = Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru -ArgumentList @('--self-test','--report',('"' + $report + '"'),'--snapshot',('"' + $snapshot + '"'))
if (-not $process.WaitForExit(30000)) { $process.Kill(); throw 'Probe exceeded 30 seconds' }
if ($process.ExitCode -ne 0) {
    if (Test-Path -LiteralPath $report) { Get-Content -LiteralPath $report -Raw }
    throw "Probe exited with $($process.ExitCode)"
}
$data = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
if ($data.unix_time_ms -lt $started -or -not $data.passed) { throw 'Report is stale or failed' }
[ordered]@{
    exe_sha256 = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
    exit_code = $process.ExitCode
    report = $data
} | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath (Join-Path $results 'host-run.json')
$data | ConvertTo-Json -Depth 6
