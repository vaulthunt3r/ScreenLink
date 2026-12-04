$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$cache = Join-Path $projectRoot '.tools\xwin-cache\dl'
$manifestPath = Join-Path $projectRoot '.tools\downloads\vs16-packages.json'
$manifestSource = (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'vs2019-channel.json') -Raw | ConvertFrom-Json).channelItems[0].payloads[0]
New-Item -ItemType Directory -Force (Split-Path $manifestPath -Parent), $cache | Out-Null
if (-not (Test-Path -LiteralPath $manifestPath)) { Invoke-WebRequest -Uri $manifestSource.url -OutFile $manifestPath }
# Pin the actual UTF-8 response obtained from this Microsoft HTTPS URL. Its hash
# differs from the channel's payload hash; retain both in the provenance notes.
if ((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash -ne '0db59044b850f4ba0a663a1230871b4c084cf3b131df618a2b20ca3a376ade44') { throw 'VS manifest checksum mismatch' }
Copy-Item -LiteralPath $manifestPath -Destination (Join-Path $cache ('pkg_manifest_' + $manifestSource.sha256 + '.vsman')) -Force
$packages = (Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json).packages
$sdk = $packages | Where-Object { $_.id -eq 'Win10SDK_10.0.19041' } | Select-Object -First 1
$plan = @()
foreach ($id in @('Microsoft.VC.14.29.16.10.CRT.Headers.base','Microsoft.VC.14.29.16.10.CRT.x64.Desktop.base','Microsoft.VC.14.29.16.10.CRT.x64.Store.base')) {
    $package = $packages | Where-Object { $_.id -eq $id } | Select-Object -First 1
    if (-not $package) { throw "Missing $id" }
    $plan += [pscustomobject]@{name=($id + '.vsix'); payload=$package.payloads[0]; package=$package}
}
$msiNames = @{
    'headers' = 'Windows SDK Desktop Headers x86-x86_en-us.msi'
    'store_headers' = 'Windows SDK for Windows Store Apps Headers-x86_en-us.msi'
    'x64_headers' = 'Windows SDK Desktop Headers x64-x86_en-us.msi'
    'libs_x86_64' = 'Windows SDK Desktop Libs x64-x86_en-us.msi'
    'store_libs' = 'Windows SDK for Windows Store Apps Libs-x86_en-us.msi'
}
foreach ($entry in $msiNames.GetEnumerator()) {
    $payload = $sdk.payloads | Where-Object {($_.fileName -replace '\\','/').EndsWith('/' + $entry.Value)} | Select-Object -First 1
    if (-not $payload) { throw "Missing SDK MSI $($entry.Value)" }
    $plan += [pscustomobject]@{name=($sdk.id + '_' + $entry.Key + '.msi'); payload=$payload; package=$sdk}
}
$ucrt = $packages | Where-Object {$_.id -eq 'Microsoft.Windows.UniversalCRT.HeadersLibsSources.Msi'} | Select-Object -First 1
$plan += [pscustomobject]@{name='ucrt.msi'; payload=($ucrt.payloads | Where-Object {$_.fileName.EndsWith('.msi')} | Select-Object -First 1); package=$ucrt}
function Download($Payload, [string]$Destination) {
    New-Item -ItemType Directory -Force (Split-Path $Destination -Parent) | Out-Null
    if (-not (Test-Path -LiteralPath $Destination)) { Invoke-WebRequest -Uri $Payload.url -OutFile $Destination }
    if ((Get-FileHash -LiteralPath $Destination -Algorithm SHA256).Hash -ne $Payload.sha256) { throw "Checksum mismatch: $Destination" }
}
$installer = New-Object -ComObject WindowsInstaller.Installer
foreach ($item in $plan) {
    Write-Output $item.name
    $destination = Join-Path $cache $item.name
    Download $item.payload $destination
    if ($item.name.EndsWith('.msi')) {
        $database = $installer.OpenDatabase($destination, 0)
        $view = $database.OpenView('SELECT Cabinet FROM Media')
        $view.Execute()
        while ($record = $view.Fetch()) {
            $cabName = $record.StringData(1).Trim('"')
            if (-not $cabName) { continue }
            $payload = $item.package.payloads | Where-Object {($_.fileName -replace '\\','/').Split('/')[-1] -eq $cabName} | Select-Object -First 1
            if (-not $payload) { throw "Missing CAB $cabName" }
            Download $payload (Join-Path $cache ([IO.Path]::GetFileNameWithoutExtension($item.name) + '/' + $cabName))
        }
        $view.Close()
    }
}
$plan | ForEach-Object {[pscustomobject]@{file=$_.name;url=$_.payload.url;sha256=$_.payload.sha256}} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $projectRoot '.tools\downloads\sdk-provenance.json')
$output = [IO.Path]::GetFullPath((Join-Path $projectRoot '.tools\msvc-sysroot'))
# xwin clears its output subdirectories on repeat runs: confine it to our tool cache.
if (-not $output.StartsWith([IO.Path]::GetFullPath($projectRoot) + '\', [StringComparison]::OrdinalIgnoreCase)) { throw 'SDK output escaped workspace' }
& (Join-Path $projectRoot '.tools\xwin-0.10.0-x86_64-pc-windows-msvc\xwin.exe') --accept-license --manifest (Join-Path $PSScriptRoot 'vs2019-channel.json') --crt-version 14.29.16.10 --sdk-version 10.0.19041 --arch x86_64 --cache-dir (Join-Path $projectRoot '.tools\xwin-cache') splat --disable-symlinks --use-winsysroot-style --copy --output $output
if ($LASTEXITCODE -ne 0) { throw 'SDK extraction failed' }
