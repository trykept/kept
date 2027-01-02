# Run once before building with the Windows GNU toolchain. The MSVC toolchain
# does not need this.
#
# The GNU toolchain's own linker and dlltool produce programs that crash when
# they use many Windows APIs. Rust ships LLVM versions of both. This copies them
# to .tools and points Cargo at them. It also builds a small program that assembles
# the voice model's library, which otherwise needs a C compiler. Nothing is downloaded.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$bin = Join-Path (rustc --print sysroot) 'lib\rustlib\x86_64-pc-windows-gnu\bin'
$tools = (New-Item -ItemType Directory -Force (Join-Path $root '.tools')).FullName
foreach ($pair in @(@('rust-lld.exe', 'ld.exe'), @('llvm-ar.exe', 'dlltool.exe'), @('llvm-ar.exe', 'ar.exe'))) {
    $from = Join-Path $bin $pair[0]
    if (-not (Test-Path $from)) {
        throw "$($pair[0]) is missing. Run: rustup component add llvm-tools"
    }
    Copy-Item $from (Join-Path $tools $pair[1]) -Force
}
$path = $tools.Replace('\', '/')
& rustc -O -o (Join-Path $tools 'gcc.exe') (Join-Path $PSScriptRoot 'assemble.rs') "-Cdlltool=$path/dlltool.exe" "-Clink-arg=-B$path/"
if ($LASTEXITCODE -ne 0) { throw 'assemble.rs could not be built' }
$config = @"
# Written by scripts/setup-toolchain.ps1 for this PC.
[target.x86_64-pc-windows-gnu]
rustflags = ["-Cdlltool=$path/dlltool.exe", "-Clink-arg=-B$path/"]

[env]
CC_x86_64_pc_windows_gnu = "$path/gcc.exe"
AR_x86_64_pc_windows_gnu = "$path/ar.exe"
"@
New-Item -ItemType Directory -Force (Join-Path $root '.cargo') | Out-Null
[IO.File]::WriteAllText((Join-Path $root '.cargo\config.toml'), $config)
Write-Output "Build tools are ready in $tools"
