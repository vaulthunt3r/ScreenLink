param([string]$Bin = $env:SCREENLINK_LLVM_BIN)
$ErrorActionPreference = 'Stop'
if (!$Bin) {
    $local = Join-Path (Split-Path $PSScriptRoot -Parent) '.tools/llvm/bin'
    $command = Get-Command clang-cl.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (Test-Path -LiteralPath "$local/clang-cl.exe") { $Bin = $local }
    elseif ($command) { $Bin = Split-Path $command.Source -Parent }
}
foreach ($name in 'clang-cl.exe','llvm-lib.exe','llvm-rc.exe','llvm-readobj.exe') {
    if (!$Bin -or !(Test-Path -LiteralPath (Join-Path $Bin $name) -PathType Leaf)) {
        throw "Missing $name. Set SCREENLINK_LLVM_BIN to the LLVM bin directory. See BUILDING.md."
    }
}
(Resolve-Path -LiteralPath $Bin).Path
