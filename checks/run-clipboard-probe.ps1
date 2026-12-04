# Run in an elevated console. Windows restricts creation of named window stations.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location -LiteralPath $root
$env:TEMP = Join-Path $root 'checks\tmp'
$env:TMP = $env:TEMP
$testLog = Get-Content -LiteralPath 'checks/results/release-tests.log' -Raw
$match = [regex]::Match($testLog, 'Running [^\r\n]*\(([^()\r\n]+\.exe)\)')
if (-not $match.Success) {throw 'Build the Rust unit tests first'}
$exe = (Resolve-Path -LiteralPath $match.Groups[1].Value).Path
if (-not $exe.StartsWith((Join-Path $root 'target\tests\'), [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Unexpected test executable location'
}
$out = Join-Path $root 'checks\results\release-native.log'
$errors = Join-Path $root 'checks\results\release-native-errors.log'
$process = Start-Process -FilePath $exe -ArgumentList @('--exact','clipboard::native_tests::windows_clipboards_round_trip','--include-ignored','--nocapture') -WindowStyle Hidden -RedirectStandardOutput $out -RedirectStandardError $errors -Wait -PassThru
if ($process.ExitCode -ne 0) {exit $process.ExitCode}
if ((Get-Content -LiteralPath $out -Raw) -notmatch '1 passed; 0 failed') {exit 2}
