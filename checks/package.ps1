param([switch]$Candidate)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
Set-Location -LiteralPath $projectRoot
$rustRoot = Join-Path $projectRoot '.tools\rust-1.99.1'
$env:CARGO_HOME = Join-Path $projectRoot '.tools\cargo'
$env:RUSTC = Join-Path $rustRoot 'bin\rustc.exe'
$exe = Join-Path $projectRoot 'target\x86_64-win7-windows-msvc\release\kvm-compatibility.exe'
$hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
$pe = Get-Content checks/results/pe-check.json -Raw | ConvertFrom-Json
$run = Get-Content checks/results/host-run.json -Raw | ConvertFrom-Json
$lan = Get-Content checks/results/lan-host-run.json -Raw | ConvertFrom-Json
$desktop = Get-Content checks/results/desktop-host-run.json -Raw | ConvertFrom-Json
$ui = Get-Content checks/results/ui-host-run.json -Raw | ConvertFrom-Json
$testLog = Get-Content checks/results/release-tests.log -Raw
$testResult = [regex]::Match($testLog,'test result: ok\. (\d+) passed; 0 failed')
if (-not $testResult.Success) {throw 'Current Rust test suite has not passed'}
$testCount = [int]$testResult.Groups[1].Value
if ($pe.exe_sha256 -ne $hash) { throw 'PE inspection is stale' }
if (-not $Candidate) {
    if ($ui.exe_sha256 -ne $hash -or -not $ui.report.button_layout_verified -or -not $ui.report.shortcuts_transfer_verified -or -not $ui.report.localization_verified -or -not $ui.report.preferences_verified -or -not $ui.report.indication_verified -or -not $ui.report.idle_render_verified -or -not $ui.report.responsive_ui_verified -or -not $ui.report.pairing_ui_verified -or -not $ui.report.discovery_ui_verified -or -not $ui.report.manual_report_verified) {throw 'UI checks are stale or failed'}
    if ($run.exe_sha256 -ne $hash -or -not $run.report.passed) { throw 'Checks are stale: run this EXE first' }
    if ($lan.exe_sha256 -ne $hash -or -not $lan.report.connected_once -or $lan.report.echoes_received -lt 1 -or $lan.report.peer_probes_received -lt 1) { throw 'LAN checks are stale or failed' }
    if (-not $lan.two_peers_verified -or $lan.second_report.executable_sha256 -ne $hash -or $lan.report.input_sent -ne 6 -or $lan.second_report.input_sent -ne 6) { throw 'Two-peer input GUI checks are stale or failed' }
    if ($desktop.exe_sha256 -ne $hash -or $desktop.report.executable_sha256 -ne $hash -or -not $desktop.report.indication_verified -or -not $desktop.report.handoffs_verified -or -not $desktop.report.painted -or -not $desktop.report.automated -or $desktop.report.real_input_exercised) { throw 'Seamless handoff/render checks are stale or failed' }
}
if (@($pe.checks.PSObject.Properties | Where-Object {-not $_.Value}).Count) { throw 'PE checks failed' }
$version = [regex]::Match((Get-Content Cargo.toml -Raw),'(?m)^version = "([0-9.]+)"').Groups[1].Value
if (!$version) { throw 'Missing release version in Cargo.toml' }
$base = "ScreenLink-$version-" + $(if ($Candidate) {'candidate-x64'} else {'x64'})
$dist = [IO.Path]::GetFullPath((Join-Path $projectRoot 'dist'))
$work = Join-Path $projectRoot ('checks/tmp/package-' + [guid]::NewGuid().ToString('N'))
$folder = Join-Path $work $base
New-Item -ItemType Directory -Force $dist | Out-Null
$licenses = Join-Path $folder 'licenses'
New-Item -ItemType Directory -Force $folder, $licenses | Out-Null
Copy-Item -LiteralPath $exe -Destination (Join-Path $folder 'ScreenLink.exe') -Force
Get-Content -LiteralPath checks/seamless-portable-readme.txt -Raw | Set-Content -LiteralPath (Join-Path $folder 'README-RU.txt') -Encoding utf8BOM
Get-Content -LiteralPath checks/seamless-portable-readme-en.txt -Raw | Set-Content -LiteralPath (Join-Path $folder 'README.txt') -Encoding utf8BOM
Copy-Item -LiteralPath LICENSE -Destination (Join-Path $folder 'LICENSE.txt')
if ($Candidate) {
    Add-Content -LiteralPath (Join-Path $folder 'README.txt') -Value "Candidate build with incomplete native validation."
    Add-Content -LiteralPath (Join-Path $folder 'README-RU.txt') -Value "Тестовая сборка с неполной проверкой."
}
($hash + '  ScreenLink.exe') | Set-Content -LiteralPath (Join-Path $folder 'SHA256SUMS.txt')

$metadata = & (Join-Path $rustRoot 'bin\cargo.exe') metadata --offline --locked --format-version 1 --filter-platform x86_64-win7-windows-msvc
if ($LASTEXITCODE -ne 0) { throw 'Cargo metadata failed' }
$packages = ($metadata | ConvertFrom-Json).packages | Where-Object {$_.source} | Sort-Object name
$index = @('Third-party components (including build dependencies).', 'Exact versions: Cargo.lock in the source project.', 'Microsoft Visual C++ CRT and Universal CRT are statically linked.', 'Rust standard-library notices: licenses/COPYRIGHT-library.html', '')
foreach ($package in $packages) {
    $source = Split-Path $package.manifest_path -Parent
    $destination = Join-Path $licenses ($package.name + '-' + $package.version)
    $files = @(Get-ChildItem -LiteralPath $source -File -Recurse | Where-Object {$_.Name -match '^(LICENSE|LICENCE|COPYING|NOTICE|UNLICENSE)([-.]|$)'})
    # yasna's published crate omits license files; retain upstream's exact-version MIT text.
    if (-not $files.Count -and $package.name -eq 'yasna' -and $package.version -eq '0.5.2') {
        $source = Join-Path $PSScriptRoot 'licenses\yasna-0.5.2'
        $files = @(Get-ChildItem -LiteralPath $source -File)
    }
    if (-not $files.Count) { throw "No license files found for $($package.name)" }
    foreach ($file in $files) {
        $target = Join-Path $destination ([IO.Path]::GetRelativePath($source, $file.FullName))
        New-Item -ItemType Directory -Force (Split-Path $target -Parent) | Out-Null
        Copy-Item -LiteralPath $file.FullName -Destination $target -Force
    }
    $index += "$($package.name) $($package.version) | $($package.license) | https://crates.io/crates/$($package.name)/$($package.version)"
}
Copy-Item -LiteralPath (Join-Path $rustRoot 'notices\COPYRIGHT-library.html') -Destination $licenses -Force
$index | Set-Content -LiteralPath (Join-Path $folder 'THIRD-PARTY-NOTICES.txt')
$archive = $folder + '.zip'
Compress-Archive -LiteralPath $folder -DestinationPath $archive -Force
$zip = [IO.Compression.ZipFile]::OpenRead($archive)
try {
    $entry = @($zip.Entries | Where-Object {$_.FullName -match '(^|[/\\])ScreenLink\.exe$'})
    if ($entry.Count -ne 1) { throw 'Expected one executable in the archive' }
    $stream = $entry[0].Open()
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $archiveExeHash = [Convert]::ToHexString($sha.ComputeHash($stream)).ToLowerInvariant() }
    finally { $stream.Dispose(); $sha.Dispose() }
    if ($archiveExeHash -ne $hash) { throw 'Archive EXE does not match the checked binary' }
    $rootFiles = @('ScreenLink.exe','README.txt','README-RU.txt','LICENSE.txt','SHA256SUMS.txt','THIRD-PARTY-NOTICES.txt')
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($item in $zip.Entries) {
        $name = $item.FullName.Replace('\','/')
        if (!$name.StartsWith("$base/") -or $name -match '(^|/)\.\.?(/|$)') { throw "Unexpected ZIP path: $name" }
        if (!$item.Name) { continue }
        $rel = $name.Substring($base.Length + 1)
        $legal = $rel -ceq 'licenses/COPYRIGHT-library.html' -or $rel -ceq 'licenses/yasna-0.5.2/SOURCE.txt' -or
            $rel -match '^licenses/[^/]+/(?:[^/]+/)*(?:LICENSE|LICENCE|COPYING|NOTICE|UNLICENSE)(?:[-.][\w.-]+)?$'
        if (!$seen.Add($rel) -or ($rel -cnotin $rootFiles -and !$legal) -or $rel -match '\.(json|log|bmp|pdb)$') { throw "Unexpected public file: $rel" }
    }
    foreach ($required in $rootFiles + 'licenses/COPYRIGHT-library.html') {
        if (!$seen.Contains($required)) { throw "Missing $required" }
    }
    $entryCount = $seen.Count
} finally { $zip.Dispose() }

# Promote the verified clean staging directory. Preserve any previous payload privately.
$final = [IO.Path]::GetFullPath((Join-Path $dist $base))
if ((Split-Path $final -Parent) -ne $dist -or !(($work + '\').StartsWith((Join-Path $projectRoot 'checks\tmp\'), [StringComparison]::OrdinalIgnoreCase))) { throw 'Unexpected output location' }
if (Test-Path -LiteralPath $final) { [IO.Directory]::Move($final,(Join-Path $work 'previous')) }
try {
    [IO.Directory]::Move($folder,$final)
    [IO.File]::Move($archive,($final + '.zip'),$true)
} catch {
    if (Test-Path -LiteralPath $final) { [IO.Directory]::Move($final,$folder) }
    if (Test-Path -LiteralPath (Join-Path $work 'previous')) { [IO.Directory]::Move((Join-Path $work 'previous'),$final) }
    throw
}
$archive = $final + '.zip'
[ordered]@{archive=$archive;archive_sha256=(Get-FileHash -LiteralPath $archive).Hash.ToLowerInvariant();exe_sha256=$hash;matches_built_exe=$true;matches_tested_exe=(-not $Candidate);entries=$entryCount;candidate=[bool]$Candidate} |
    ConvertTo-Json | Set-Content -LiteralPath checks/results/seamless-package-check.json
Get-Item -LiteralPath $archive, (Join-Path $final 'ScreenLink.exe') | Select-Object FullName,Length | ConvertTo-Json
