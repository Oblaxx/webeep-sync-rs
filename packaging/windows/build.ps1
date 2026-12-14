# Builds webeep-sync.exe and the installer on Windows.
#   pwsh packaging/windows/build.ps1
# Needs: Rust (MSVC toolchain), Inno Setup 6 (iscc on PATH or default install path).
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
Set-Location $root
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches.Groups[1].Value

cargo build --release -p webeep-sync
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
& $iscc "/DAppVersion=$version" "packaging\windows\webeep-sync.iss"
if ($LASTEXITCODE -ne 0) { throw "installer build failed" }

# Zip like the original release asset (WeBeep.Sync.Windows.Setup.zip)
New-Item -ItemType Directory -Force target\windows | Out-Null
Compress-Archive -Force -Path "target\windows\WeBeep Sync Windows Setup.exe" -DestinationPath "target\windows\WeBeep.Sync.Windows.Setup.zip"
Write-Host "built target\windows\WeBeep Sync Windows Setup.exe ($version)"
