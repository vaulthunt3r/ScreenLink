param(
    [ValidateSet('build','test','check','clippy','fmt','fetch','tree')][string]$Action='build',
    [switch]$Offline,
    [switch]$Setup,
    [string]$TestFilter = '',
    [string]$LlvmRoot = $env:SCREENLINK_LLVM_BIN
)
$LlvmRoot = & (Join-Path $PSScriptRoot 'resolve-llvm.ps1') $LlvmRoot
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
Set-Location -LiteralPath $projectRoot
$taskTemp = Join-Path $projectRoot 'checks\tmp'
New-Item -ItemType Directory -Force $taskTemp | Out-Null
$env:TEMP = $taskTemp
$env:TMP = $taskTemp
$rustRoot = Join-Path $projectRoot '.tools\rust-1.99.1'
$crtRoot = Join-Path $projectRoot '.tools\msvc-sysroot\VC\Tools\MSVC\14.29.16.10'
$sdkRoot = Join-Path $projectRoot '.tools\msvc-sysroot\Windows Kits\10'
$env:PATH = (Join-Path $rustRoot 'bin') + ';' + $llvmRoot + ';' + $env:PATH
$env:CARGO_HOME = Join-Path $projectRoot '.tools\cargo'
$env:RUSTC = Join-Path $rustRoot 'bin\rustc.exe'
$env:RUSTC_BOOTSTRAP = '1'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER = Join-Path $rustRoot 'lib\rustlib\x86_64-pc-windows-gnullvm\bin\rust-lld.exe'
$env:CARGO_TARGET_X86_64_WIN7_WINDOWS_MSVC_LINKER = Join-Path $rustRoot 'lib\rustlib\x86_64-pc-windows-gnullvm\bin\rust-lld.exe'
$env:CC_x86_64_win7_windows_msvc = Join-Path $llvmRoot 'clang-cl.exe'
$env:AR_x86_64_win7_windows_msvc = Join-Path $llvmRoot 'llvm-lib.exe'
$env:LLVM_RC = Join-Path $llvmRoot 'llvm-rc.exe'
$env:INCLUDE = (@((Join-Path $crtRoot 'include')) + @('ucrt','um','shared').ForEach({Join-Path $sdkRoot ('Include\10.0.19041\' + $_)})) -join ';'
$env:LIB = @((Join-Path $crtRoot 'lib\x86_64'), (Join-Path $sdkRoot 'Lib\10.0.19041\ucrt\x86_64'), (Join-Path $sdkRoot 'Lib\10.0.19041\um\x86_64')) -join ';'
$env:CFLAGS_x86_64_win7_windows_msvc = '/D_WIN32_WINNT=0x0601 /DWINVER=0x0601'
# Keep machine-specific source paths out of distributable panic messages.
$env:CARGO_ENCODED_RUSTFLAGS = @('-C','target-feature=+crt-static',"--remap-path-prefix=$projectRoot=/screenlink") -join [char]31
# The bundled GNU host toolchain has a minimal import-library set. Build scripts
# (not the shipped MSVC executable) also need these standard SDK import libraries.
foreach ($library in @('advapi32','ole32','oleaut32')) {
    $destination = Join-Path $rustRoot ('lib\rustlib\x86_64-pc-windows-gnullvm\lib\self-contained\lib' + $library + '.a')
    if (-not (Test-Path -LiteralPath $destination)) {
        Copy-Item -LiteralPath (Join-Path $sdkRoot ('Lib\10.0.19041\um\x86_64\' + $library + '.lib')) -Destination $destination
    }
}
$cargoArgs = @($Action)
if ($Setup) {
    $cargoArgs += @('--manifest-path', (Join-Path $projectRoot 'setup\Cargo.toml'))
    $env:CARGO_TARGET_DIR = Join-Path $projectRoot 'target'
}
if ($Action -eq 'fmt') { $cargoArgs += @('--','--check') }
elseif ($Action -eq 'tree') { $cargoArgs += @('--target','x86_64-win7-windows-msvc') }
else {
    $standardLibraries = if ($Action -eq 'test') { 'build-std=std,panic_abort,test' } else { 'build-std=std,panic_abort' }
    $cargoArgs += @('--target','x86_64-win7-windows-msvc','-Z',$standardLibraries)
    # Align std and test-harness panic settings (cargo issue #7359). Release stays abort.
    if ($Action -eq 'test') { $cargoArgs += @('--config', 'profile.release.panic="unwind"', '--target-dir', (Join-Path $projectRoot 'target\tests')) }
    if ($Action -ne 'fetch') { $cargoArgs += '--release' }
    if (Test-Path -LiteralPath $(if ($Setup) { 'setup/Cargo.lock' } else { 'Cargo.lock' })) { $cargoArgs += '--locked' }
    if ($Offline) { $cargoArgs += '--offline' }
    if ($Action -eq 'clippy') { $cargoArgs += @('--','-D','warnings') }
    if ($Action -eq 'test' -and $TestFilter) { $cargoArgs += @('--',$TestFilter) }
}
& (Join-Path $rustRoot 'bin\cargo.exe') @cargoArgs
if ($LASTEXITCODE -ne 0) { throw "cargo $Action failed with exit code $LASTEXITCODE" }
