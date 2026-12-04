param(
    [string]$Exe = (Join-Path (Split-Path $PSScriptRoot -Parent) 'target\x86_64-win7-windows-msvc\release\kvm-compatibility.exe'),
    [string]$LlvmRoot = $env:SCREENLINK_LLVM_BIN
)
$LlvmRoot = & (Join-Path $PSScriptRoot 'resolve-llvm.ps1') $LlvmRoot
$ErrorActionPreference = 'Stop'
$results = Join-Path $PSScriptRoot 'results'
New-Item -ItemType Directory -Force $results | Out-Null
$dump = (& (Join-Path $LlvmRoot 'llvm-readobj.exe') --file-headers --coff-imports --coff-resources $Exe) -join "`n"
if ($LASTEXITCODE -ne 0) { throw 'PE inspection failed' }
$dump | Set-Content -LiteralPath (Join-Path $results 'pe-imports.txt')
$dlls = @([regex]::Matches($dump, '(?m)^  Name: (\S+\.dll)$') | ForEach-Object {$_.Groups[1].Value.ToLowerInvariant()})
$symbols = @([regex]::Matches($dump, '(?m)^  Symbol: (\S+) ') | ForEach-Object {$_.Groups[1].Value} | Sort-Object -Unique)
$allowedDlls = @('ntdll.dll','bcrypt.dll','advapi32.dll','kernel32.dll','user32.dll','gdi32.dll','ws2_32.dll','iphlpapi.dll','shell32.dll','comctl32.dll','comdlg32.dll','crypt32.dll')
$unknownDlls = @($dlls | Where-Object {$_ -notin $allowedDlls})
# This is a regression guard for known incompatible direct imports, not proof
# that every execution path works on Windows 7. Actual OS tests remain required.
$newerApis = @('WaitOnAddress','WakeByAddressSingle','WakeByAddressAll','GetSystemTimePreciseAsFileTime','CreateFile2','GetOverlappedResultEx','SetThreadDescription','GetDpiForWindow','GetDpiForMonitor','SetProcessDpiAwareness','SetProcessDpiAwarenessContext','GetDpiForSystem','BCryptGenRandom2','ProcessPrng')
$blockedImports = @($symbols | Where-Object {$_ -in $newerApis})
$checks = [ordered]@{
    x64 = $dump.Contains('Machine: IMAGE_FILE_MACHINE_AMD64')
    native_gui = $dump.Contains('Subsystem: IMAGE_SUBSYSTEM_WINDOWS_GUI')
    subsystem_6_1 = $dump.Contains('MajorSubsystemVersion: 6') -and $dump.Contains('MinorSubsystemVersion: 1')
    os_6_1 = $dump.Contains('MajorOperatingSystemVersion: 6') -and $dump.Contains('MinorOperatingSystemVersion: 1')
    no_clr = $dump.Contains('CLRRuntimeHeaderRVA: 0x0')
    no_delay_imports = $dump.Contains('DelayImportDescriptorRVA: 0x0')
    embedded_manifest = $dump.Contains('Type: MANIFEST (ID 24)')
    only_expected_system_dlls = $dlls.Count -gt 0 -and $unknownDlls.Count -eq 0
    no_known_newer_direct_apis = $blockedImports.Count -eq 0
}
$report = [ordered]@{
    exe_sha256 = (Get-FileHash -LiteralPath $Exe -Algorithm SHA256).Hash.ToLowerInvariant()
    size_bytes = (Get-Item -LiteralPath $Exe).Length
    checks = $checks
    imported_dlls = $dlls
    symbol_count = $symbols.Count
    unexpected_dlls = $unknownDlls
    incompatible_imports = $blockedImports
    runtime_compatibility_evaluated = $false
    note = 'Static PE checks only. Runtime results are recorded separately for each application version.'
}
$report | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $results 'pe-check.json')
$report | ConvertTo-Json -Depth 5
if (@($checks.Values | Where-Object {-not $_}).Count) { throw 'PE checks failed' }
