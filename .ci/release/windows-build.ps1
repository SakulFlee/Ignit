param(
    [Parameter(Mandatory = $true)][string]$Target,
    [Parameter(Mandatory = $true)][string]$Version
)

$ErrorActionPreference = "Stop"

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Invoke-WebRequest -Uri "https://win.rustup.rs/x86_64" -OutFile "rustup-init.exe"
    .\rustup-init.exe -y --profile minimal --default-toolchain 1.100.1
    $cargoBin = if ($env:CARGO_HOME) {
        Join-Path $env:CARGO_HOME "bin"
    } else {
        Join-Path $env:USERPROFILE ".cargo\bin"
    }
    $env:Path = "$cargoBin;$env:Path"
}

rustup target add $Target

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) {
    throw "vswhere.exe not found; the Windows image has no Visual Studio Build Tools"
}

$installPath = & $vswhere -latest -products * -property installationPath
if (-not $installPath) {
    throw "Visual Studio Build Tools not found"
}

$devCmd = Join-Path $installPath "Common7\Tools\VsDevCmd.bat"
if (-not (Test-Path $devCmd)) {
    throw "VsDevCmd.bat not found in $installPath"
}

# Load the MSVC environment into this PowerShell process so cargo can find
# link.exe and the Windows SDK.
$hostArch = if ($Target.StartsWith("aarch64")) { "x64" } else { "x64" }
$arch = if ($Target.StartsWith("aarch64")) { "arm64" } else { "amd64" }
cmd /c "call `"$devCmd`" -arch=$arch -host_arch=$hostArch >nul && set" | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') {
        Set-Item -Path "env:$($matches[1])" -Value $matches[2]
    }
}

cargo build --release --target $Target -j 2

& (Join-Path $PSScriptRoot "stage-desktop.ps1") -Target $Target -Version $Version
