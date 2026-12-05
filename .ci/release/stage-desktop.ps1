# Stage one desktop target for release packaging (Windows, PowerShell).
#
# Usage: .ci/release/stage-desktop.ps1 -Target <rust-target> -Version <version>
#
# Produces dist\<rust-target>\ with the CLI, every example binary, the
# all-in-one assets, and the license files. The archive step runs on Linux.
param(
    [Parameter(Mandatory = $true)][string]$Target,
    [Parameter(Mandatory = $true)][string]$Version
)

$ErrorActionPreference = "Stop"

$root = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$out = Join-Path $root "dist\$Target"

if (Test-Path $out) {
    Remove-Item -Recurse -Force $out
}
New-Item -ItemType Directory -Force -Path $out | Out-Null

Get-ChildItem (Join-Path $root "Examples") -Directory | ForEach-Object {
    $manifest = Join-Path $_.FullName "Cargo.toml"
    if (-not (Test-Path $manifest)) {
        return
    }

    $match = Select-String -Path $manifest -Pattern '^name = "(.*)"' | Select-Object -First 1
    if (-not $match) {
        throw "Could not read the package name from $manifest"
    }

    $package = $match.Matches[0].Groups[1].Value
    $dir = Join-Path $out $package
    New-Item -ItemType Directory -Force -Path $dir | Out-Null

    $binary = Join-Path $root "target\$Target\release\$package"
    if (Test-Path "$binary.exe") {
        $binary = "$binary.exe"
    }
    if (-not (Test-Path $binary)) {
        throw "Missing binary: $binary"
    }

    Copy-Item $binary $dir
}

$scenes = Join-Path $out "template_all_in_one\Assets\Scenes"
$models = Join-Path $out "template_all_in_one\Assets\Models"
New-Item -ItemType Directory -Force -Path $scenes | Out-Null
New-Item -ItemType Directory -Force -Path $models | Out-Null
Copy-Item (Join-Path $root "Examples\all-in-one\Assets\Scenes\procgeo_demo.ron") $scenes
Copy-Item (Join-Path $root "Examples\all-in-one\Assets\Models\DamagedHelmet.glb") $models

$cli = Join-Path $root "target\$Target\release\ignit"
if (Test-Path "$cli.exe") {
    $cli = "$cli.exe"
}
if (-not (Test-Path $cli)) {
    throw "Missing CLI binary: $cli"
}

Copy-Item $cli (Join-Path $out "ignit-cli.exe")
Copy-Item (Join-Path $root "LICENSE") $out
Copy-Item (Join-Path $root "Crates\text\assets\Inter-OFL.txt") $out

$readme = @"
Ignit examples $Version ($Target).

Each example lives in its own directory. Run it from that directory:
  cd template_minimal_3d
  .\template_minimal_3d.exe
  cd template_ui
  .\template_ui.exe

template_all_in_one needs the Assets/ directory next to its executable.

On Windows, use the .exe files.
"@
Set-Content -Path (Join-Path $out "README.txt") -Value $readme -Encoding UTF8
