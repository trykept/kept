# Run once before building with the Windows GNU toolchain. The MSVC toolchain
# does not need this.
#
# The GNU toolchain's own linker and dlltool produce programs that crash when
# they use many Windows APIs. Rust ships LLVM versions of both. This copies them
# to .tools and points Cargo at them. Nothing is downloaded.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$bin = Join-Path (rustc --print sysroot) 'lib\rustlib\x86_64-pc-windows-gnu\bin'
$tools = (New-Item -ItemType Directory -Force (Join-Path $root '.tools')).FullName
foreach ($pair in @(@('rust-lld.exe', 'ld.exe'), @('llvm-ar.exe', 'dlltool.exe'))) {
    $from = Join-Path $bin $pair[0]
    if (-not (Test-Path $from)) {
        throw "$($pair[0]) is missing. Run: rustup component add llvm-tools"
    }
    Copy-Item $from (Join-Path $tools $pair[1]) -Force
}
$path = $tools.Replace('\', '/')
$config = @"
# Written by scripts/setup-toolchain.ps1 for this PC.
[target.x86_64-pc-windows-gnu]
rustflags = ["-Cdlltool=$path/dlltool.exe", "-Clink-arg=-B$path/"]
"@
New-Item -ItemType Directory -Force (Join-Path $root '.cargo') | Out-Null
[IO.File]::WriteAllText((Join-Path $root '.cargo\config.toml'), $config)
Write-Output "Build tools are ready in $tools"
