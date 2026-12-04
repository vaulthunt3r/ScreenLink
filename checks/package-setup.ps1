$ErrorActionPreference = 'Stop'
$project = Split-Path $PSScriptRoot -Parent
$manifest = Get-Content -LiteralPath (Join-Path $project 'Cargo.toml') -Raw
$version = [regex]::Match($manifest, '(?m)^version = "([^"]+)"').Groups[1].Value
$base = Join-Path $project "dist\ScreenLink-$version-x64"
$receipt = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'results\seamless-package-check.json') -Raw | ConvertFrom-Json
$appHash = (Get-FileHash -LiteralPath (Join-Path $base 'ScreenLink.exe')).Hash
if (!$receipt.matches_tested_exe -or $appHash -ne $receipt.exe_sha256 -or !(Test-Path -LiteralPath "$base.msi")) {
    throw 'Build the matching portable release and MSI first.'
}
& (Join-Path $PSScriptRoot 'build.ps1') -Setup -Action build -Offline
$compiled = Join-Path $project 'target\x86_64-win7-windows-msvc\release\screenlink-setup.exe'
Copy-Item -LiteralPath $compiled -Destination "$base-Setup.exe" -Force
Get-FileHash -LiteralPath "$base-Setup.exe"
