# Builds Kept and puts it inside its installer: target\Kept-Setup.exe
# With -Quick the programs are not optimized, to try the installer itself.
param([switch]$Quick)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$kind = if ($Quick) { 'debug' } else { 'release' }
$how = @(if (-not $Quick) { '--release' })
$config = Join-Path $root 'target\installer.toml'
Push-Location $root
try {
    # Keeps the folders of whoever builds this out of the programs.
    $home_ = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    New-Item -ItemType Directory -Force target | Out-Null
    $flags = "'--remap-path-prefix=$home_=cargo', '--remap-path-prefix=$root=kept'"
    [IO.File]::WriteAllText($config, "[target.'cfg(windows)']`nrustflags = [$flags]`n")
    cargo build --config $config @how -p kept-recorder -p kept-library -p kept-setup
    if ($LASTEXITCODE) { throw 'The build failed.' }
    & "target\$kind\kept-pack.exe" "target\$kind" 'target\Kept-Setup.exe'
    if ($LASTEXITCODE) { throw 'The installer could not be made.' }
} finally { Pop-Location }
