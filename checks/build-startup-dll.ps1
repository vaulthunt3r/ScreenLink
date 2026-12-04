param([Parameter(Mandatory=$true)][string]$OutputFile, [switch]$TestDefinition, [switch]$TestClipboardAccount,
      [string]$LlvmRoot = $env:SCREENLINK_LLVM_BIN)
$LlvmRoot = & (Join-Path $PSScriptRoot 'resolve-llvm.ps1') $LlvmRoot
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$sdk = Join-Path $root '.tools\msvc-sysroot\Windows Kits\10'
$crt = Join-Path $root '.tools\msvc-sysroot\VC\Tools\MSVC\14.29.16.10'
$env:INCLUDE = (@("$crt\include") + @('um','shared','ucrt','winrt').ForEach({ "$sdk\Include\10.0.19041\$_" })) -join ';'
$env:LIB = @("$crt\lib\x86_64","$sdk\Lib\10.0.19041\um\x86_64","$sdk\Lib\10.0.19041\ucrt\x86_64") -join ';'
$obj = [IO.Path]::ChangeExtension($OutputFile, '.obj')
$source = if ($TestClipboardAccount) { "$root\checks\test-clipboard-account.cpp" } elseif ($TestDefinition) { "$root\checks\test-machine-startup.cpp" } else { "$root\setup\startup.cpp" }
& "$LlvmRoot\clang-cl.exe" /nologo /c /O2 /MT /EHsc /std:c++17 "/Fo$obj" $source
if ($LASTEXITCODE) { throw 'Startup DLL compilation failed' }
$link = Join-Path $root '.tools\rust-1.99.1\lib\rustlib\x86_64-pc-windows-gnullvm\bin\rust-lld.exe'
$kind = if ($TestDefinition -or $TestClipboardAccount) { '/subsystem:console' } else { '/dll' }
& $link -flavor link $kind /machine:x64 /dynamicbase /nxcompat "/out:$OutputFile" $obj taskschd.lib msi.lib shell32.lib advapi32.lib ole32.lib oleaut32.lib uuid.lib kernel32.lib user32.lib
if ($LASTEXITCODE) { throw 'Startup DLL linking failed' }
