# Build a local Windows x64 OpenTUI companion and headless CLI. No publication.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$OutputDirectory,
    [ValidateSet('debug', 'release')][string]$Profile = 'debug'
)
$ErrorActionPreference = 'Stop'
$target = 'x86_64-pc-windows-msvc'
$toolchain = '+1.89.0-x86_64-pc-windows-msvc'
$version = '0.9.18'
$digest = '92cf1041e22471e77939a1ff0653d4f9b8efa19ecf224412505a5936621826d5'
$root = Split-Path -Parent $PSScriptRoot
$out = [System.IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $out) { throw 'Choose a new output directory.' }
if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or
    [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Native x64 Windows is required.'
}
function Invoke-Cargo {
    & cargo.exe $toolchain @args
    if ($LASTEXITCODE -ne 0) { throw "Cargo exited with $LASTEXITCODE" }
}

$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("rejentt-opentui-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $stage | Out-Null
$oldLib = $env:OPENTUI_LIB_DIR
$oldTarget = $env:CARGO_TARGET_DIR
try {
    $archive = Join-Path $stage 'opentui.zip'
    if ($env:REJENTT_OPENTUI_ARCHIVE) {
        Copy-Item -LiteralPath $env:REJENTT_OPENTUI_ARCHIVE -Destination $archive
    } else {
        $url = "https://github.com/anomalyco/opentui/releases/download/v$version/opentui-native-v$version-windows-x64.zip"
        & curl.exe --fail --silent --show-error --location --proto '=https' --connect-timeout 20 --max-time 120 --retry 2 --output $archive $url
        if ($LASTEXITCODE -ne 0) { throw "OpenTUI artifact download failed: $LASTEXITCODE" }
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash.ToLowerInvariant() -ne $digest) {
        throw 'OpenTUI Windows x64 archive SHA-256 mismatch.'
    }
    $native = Join-Path $stage 'native'
    Expand-Archive -LiteralPath $archive -DestinationPath $native
    foreach ($entry in @('opentui.h', 'opentui-static.lib')) {
        if (-not (Test-Path -LiteralPath (Join-Path $native $entry) -PathType Leaf)) {
            throw "OpenTUI Windows x64 archive is missing $entry"
        }
    }
    $env:OPENTUI_LIB_DIR = $native
    # MSVC OpenTUI checks its generated ABI against opentui.h and links the
    # static archive. The local bundle never includes a DLL or import library.
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $root 'target' }
    $shell = Join-Path $root 'examples/opentui-shell/Cargo.toml'
    $cli = Join-Path $root 'Cargo.toml'
    $rendererPackages = Invoke-Cargo tree --locked --target $target --manifest-path $shell --features runtime-host -e normal --prefix none --format '{p}'
    $cliPackages = Invoke-Cargo tree --locked --target $target --manifest-path $cli --no-default-features --features opentui-launcher -e normal --prefix none --format '{p}'
    # Crossterm is intentional in the companion only: it normalizes Windows
    # input records. Rendering is exclusively OpenTUI.
    if ($rendererPackages -match '^ratatui(-[^ ]+)? v' -or
        $cliPackages -match '^(ratatui(-[^ ]+)?|crossterm) v') {
        throw 'Unexpected compatibility renderer in an installed executable.'
    }
    $release = @()
    if ($Profile -eq 'release') { $release = @('--release') }
    else {
        Invoke-Cargo test --locked --target $target --manifest-path $shell --features runtime-host
        Invoke-Cargo build --locked --target $target --manifest-path $shell --features runtime-host --example tui_windows_key_probe
    }

    Invoke-Cargo build --locked --target $target --manifest-path $shell --features runtime-host @release
    Invoke-Cargo build --locked --target $target --manifest-path $cli --no-default-features --features opentui-launcher --bin rejentt --bin rejentt-sandbox-runner @release
    $built = Join-Path (Join-Path $env:CARGO_TARGET_DIR $target) $Profile
    $notices = Join-Path $out 'notices/opentui'
    New-Item -ItemType Directory -Path $notices | Out-Null
    Copy-Item -LiteralPath (Join-Path $built 'rejentt-opentui-shell.exe') -Destination (Join-Path $out 'rejentt-tui.exe')
    foreach ($entry in @('rejentt.exe', 'rejentt-sandbox-runner.exe')) {
        Copy-Item -LiteralPath (Join-Path $built $entry) -Destination $out
    }
    Get-ChildItem -LiteralPath $native -File | Where-Object {
        $_.Name -eq 'LICENSE' -or $_.Name -eq 'FFMPEG-SOURCE.md' -or $_.Name -match '^(LICENSE|AUTHORS|PATENTS)-'
    } | Copy-Item -Destination $notices
} finally {
    $env:OPENTUI_LIB_DIR = $oldLib
    $env:CARGO_TARGET_DIR = $oldTarget
    Remove-Item -LiteralPath $stage -Recurse -Force
}
