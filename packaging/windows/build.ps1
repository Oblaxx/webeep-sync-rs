# Builds webeep-sync.exe and the installer on Windows.
#   pwsh packaging/windows/build.ps1
# Needs: Rust (MSVC toolchain), Inno Setup 6 (iscc on PATH or default install path).
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value

# Preflight dependency checks
$missing = @()
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $missing += "Rust toolchain (>= 1.89, MSVC): install from https://rustup.rs (or: winget install Rustlang.Rustup)"
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$hasMsvc = [bool](Get-Command link.exe -ErrorAction SilentlyContinue)
if (-not $hasMsvc -and (Test-Path $vswhere)) {
    $vsPath = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $hasMsvc = -not [string]::IsNullOrWhiteSpace($vsPath)
}
if (-not $hasMsvc) {
    $missing += "Visual Studio C++ Build Tools (MSVC): install with 'winget install Microsoft.VisualStudio.2022.BuildTools' and select 'Desktop development with C++'"
}

$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) {
    foreach ($candidate in @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )) {
        if (Test-Path $candidate) { $iscc = $candidate; break }
    }
}
if (-not $iscc) {
    $missing += "Inno Setup 6 (iscc): install with 'winget install JRSoftware.InnoSetup' or 'choco install innosetup' (https://jrsoftware.org/isdl.php)"
}

if ($missing.Count -gt 0) {
    Write-Error ("Missing build dependencies:`n - " + ($missing -join "`n - "))
    exit 1
}

cargo build --release -p webeep-sync
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

& $iscc "/DAppVersion=$version" "packaging\windows\webeep-sync.iss"
if ($LASTEXITCODE -ne 0) { throw "installer build failed" }

# Zip like the original release asset (WeBeep.Sync.Windows.Setup.zip) + portable archive
New-Item -ItemType Directory -Force target\windows | Out-Null
Compress-Archive -Force -Path "target\windows\WeBeep Sync Windows Setup.exe" -DestinationPath "target\windows\WeBeep.Sync.Windows.Setup.zip"
Compress-Archive -Force -Path "target\release\webeep-sync.exe","LICENSE" -DestinationPath "target\windows\WeBeep-Sync-Windows-x86_64-portable.zip"
Write-Host "built target\windows\WeBeep Sync Windows Setup.exe and portable zip ($version)"
