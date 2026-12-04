param([Parameter(Mandatory)][string]$Msi)
$ErrorActionPreference = 'Stop'
$package = (Resolve-Path -LiteralPath $Msi).Path
$root = Split-Path $PSScriptRoot -Parent
$work = Join-Path $PSScriptRoot ('tmp\msi-test-' + [guid]::NewGuid())
$folder = Join-Path $work 'installed'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'ScreenLink.lnk'
$installer = New-Object -ComObject WindowsInstaller.Installer
$family = '{55B147CA-4CFB-4A5B-9B93-1553C8A80112}'
$defaultFolder = Join-Path $env:LOCALAPPDATA 'Programs\ScreenLink'
if ($installer.RelatedProducts($family).Count -gt 0 -or (Test-Path -LiteralPath $shortcut) -or (Test-Path -LiteralPath $defaultFolder)) {
    throw 'A ScreenLink installation or Start menu shortcut already exists. Use a clean account for the MSI lifecycle test.'
}
New-Item -ItemType Directory -Path $work | Out-Null
$db = $installer.OpenDatabase($package, 0)
$view = $db.OpenView("SELECT Value FROM Property WHERE Property='ProductCode'")
$view.Execute()
$code = $view.Fetch().StringData(1)
$view.Close()
function Invoke-Msi([string]$arguments, [string]$phase) {
    $log = Join-Path $work ($phase + '.log')
    $process = Start-Process msiexec.exe -Wait -PassThru -WindowStyle Hidden -ArgumentList "$arguments /qn /norestart /L*v ""$log"""
    if ($process.ExitCode -ne 0) { throw "Windows Installer returned $($process.ExitCode) during $phase. See $log" }
}
$expected = (Get-Content -LiteralPath (Join-Path $root 'checks/results/seamless-package-check.json') -Raw | ConvertFrom-Json).exe_sha256
$exe = Join-Path $folder 'ScreenLink.exe'
try {
    Invoke-Msi "/i ""$package"" INSTALLFOLDER=""$folder""" 'install'
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $expected) { throw 'Installed binary differs from the verified release.' }
    $shell = New-Object -ComObject WScript.Shell
    if (!(Test-Path -LiteralPath $shortcut) -or $shell.CreateShortcut($shortcut).TargetPath -ne $exe) { throw 'Unexpected Start menu shortcut.' }
    $sentinel = Join-Path $folder 'user-file.txt'
    Set-Content -LiteralPath $sentinel -Value 'Keep this user-owned file.'
    $readme = Join-Path $folder 'README.txt'
    Remove-Item -LiteralPath $readme
    Invoke-Msi "/fomus $code" 'repair'
    if (!(Test-Path -LiteralPath $readme) -or (Get-FileHash -LiteralPath $exe).Hash -ne $expected -or $shell.CreateShortcut($shortcut).TargetPath -ne $exe) { throw 'Repair changed the binary or installation path.' }
} finally {
    if ($installer.ProductState($code) -eq 5) { Invoke-Msi "/x $code" 'uninstall' }
}
if ((Test-Path -LiteralPath $exe) -or (Test-Path -LiteralPath $shortcut) -or $installer.ProductState($code) -eq 5) { throw 'Uninstall left package resources behind.' }
if (!(Test-Path -LiteralPath $sentinel)) { throw 'Uninstall removed the user-owned file.' }
[ordered]@{msi_sha256=(Get-FileHash -LiteralPath $package).Hash;exe_sha256=$expected;install=$true;repair=$true;start_menu=$true;uninstall=$true;preserved_user_file=$true} |
    ConvertTo-Json | Tee-Object -FilePath (Join-Path $PSScriptRoot 'results/installer-lifecycle.json')
