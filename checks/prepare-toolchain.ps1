param(
    [string]$SeedRust
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$toolsRoot = Join-Path $projectRoot '.tools'
$downloads = Join-Path $toolsRoot 'downloads'
$rustRoot = Join-Path $toolsRoot 'rust-1.99.1'
New-Item -ItemType Directory -Force $downloads, $rustRoot | Out-Null

function Get-VerifiedDownload([string]$Url, [string]$Path, [string]$Hash) {
    if (-not (Test-Path -LiteralPath $Path)) {
        Invoke-WebRequest -Uri $Url -OutFile $Path
    }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Path).Hash.ToLowerInvariant()
    if ($actual -ne $Hash.ToLowerInvariant()) { throw "SHA256 mismatch: $Path" }
}

if (-not (Test-Path -LiteralPath (Join-Path $rustRoot 'bin\rustc.exe'))) {
    if (!$SeedRust) {
        $compiler = & rustup which --toolchain 1.99.1-x86_64-pc-windows-gnullvm rustc
        if ($LASTEXITCODE -or !$compiler) { throw 'Install the pinned Rust toolchain as described in BUILDING.md.' }
        $SeedRust = Split-Path (Split-Path $compiler -Parent) -Parent
    }
    if (-not (Test-Path -LiteralPath (Join-Path $SeedRust 'bin\rustc.exe'))) {
        throw 'Supply -SeedRust pointing to the official Rust 1.99.1 x86_64-pc-windows-gnullvm toolchain.'
    }
    Copy-Item -LiteralPath (Join-Path $SeedRust 'bin') -Destination $rustRoot -Recurse
    New-Item -ItemType Directory -Force (Join-Path $rustRoot 'lib\rustlib') | Out-Null
    Copy-Item -LiteralPath (Join-Path $SeedRust 'lib\rustlib\x86_64-pc-windows-gnullvm') -Destination (Join-Path $rustRoot 'lib\rustlib') -Recurse
}

$srcUrl = 'https://static.rust-lang.org/dist/rust-src-1.99.1.tar.xz'
$srcArchive = Join-Path $downloads 'rust-src-1.99.1.tar.xz'
$srcHash = 'e485a88c45db546b73571df7bebfcb4454ba4fb552c492e25fc5b00eeb5bf22d'
Get-VerifiedDownload $srcUrl $srcArchive $srcHash
if (-not (Test-Path -LiteralPath (Join-Path $rustRoot 'lib\rustlib\src\rust\library\Cargo.toml'))) {
    & tar.exe -xf $srcArchive -C $downloads
    if ($LASTEXITCODE -ne 0) { throw 'rust-src extraction failed' }
    Copy-Item -LiteralPath (Join-Path $downloads 'rust-src-1.99.1\rust-src\lib\rustlib\src') -Destination (Join-Path $rustRoot 'lib\rustlib') -Recurse
}

$xwinArchive = Join-Path $downloads 'xwin-0.10.0-x86_64-pc-windows-msvc.tar.gz'
Get-VerifiedDownload 'https://github.com/Jake-Shadle/xwin/releases/download/0.10.0/xwin-0.10.0-x86_64-pc-windows-msvc.tar.gz' $xwinArchive '96e83665ef5c1406aabd0be603a8d08e67e604f36fda630b6807ee948a614e26'
if (-not (Test-Path -LiteralPath (Join-Path $toolsRoot 'xwin-0.10.0-x86_64-pc-windows-msvc\xwin.exe'))) {
    & tar.exe -xf $xwinArchive -C $toolsRoot
    if ($LASTEXITCODE -ne 0) { throw 'xwin extraction failed' }
}
& (Join-Path $rustRoot 'bin\rustc.exe') -Vv
$notices = Join-Path $rustRoot 'notices'
New-Item -ItemType Directory -Force $notices | Out-Null
if (!(Test-Path -LiteralPath (Join-Path $notices 'COPYRIGHT-library.html'))) {
    if (!$SeedRust) { throw 'Supply -SeedRust with the rust-docs component for the library copyright notice.' }
    $notice = Join-Path $SeedRust 'share\doc\rust\COPYRIGHT-library.html'
    if (!(Test-Path -LiteralPath $notice)) { $notice = Join-Path $SeedRust 'notices\COPYRIGHT-library.html' }
    Copy-Item -LiteralPath $notice -Destination $notices
}
Get-ChildItem -LiteralPath $toolsRoot -Directory | Select-Object Name
