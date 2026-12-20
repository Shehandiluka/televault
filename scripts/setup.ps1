# TeleVault environment audit for Windows 11. Read-only: installs nothing.
# Usage:  powershell -ExecutionPolicy Bypass -File scripts\setup.ps1
$ErrorActionPreference = 'Continue'
function Check($name, $cmd, $cmdArgs, $needFor) {
    $exe = Get-Command $cmd -ErrorAction SilentlyContinue
    if ($exe) {
        $v = (& $cmd @cmdArgs 2>&1 | Select-Object -First 1)
        Write-Host ("[OK]      {0,-22} {1}" -f $name, $v) -ForegroundColor Green
    } else {
        Write-Host ("[MISSING] {0,-22} needed for {1}" -f $name, $needFor) -ForegroundColor Yellow
    }
}
Write-Host "TeleVault environment audit - $(Get-Date -Format s)"
Write-Host ("OS: {0}" -f (Get-CimInstance Win32_OperatingSystem).Caption)
Check "git" git @("--version") "all phases"
Check "rustup" rustup @("--version") "Phase 1 (https://rustup.rs)"
Check "cargo" cargo @("--version") "Phase 1"
Check "rustc" rustc @("--version") "Phase 1"
Check "dotnet" dotnet @("--version") "Phase 2 (.NET 10 SDK)"
Check "flutter" flutter @("--version") "Phase 4"
Check "dart" dart @("--version") "Phase 4"
Check "adb" adb @("version") "Phase 4 (Android SDK platform-tools)"
Check "cmake" cmake @("--version") "Phase 3 (only if building TDLib)"
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    $vc = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property displayName
    if ($vc) { Write-Host ("[OK]      {0,-22} {1}" -f "MSVC C++ build tools", $vc) -ForegroundColor Green }
    else { Write-Host "[MISSING] MSVC C++ build tools    needed for Phase 1 (Rust MSVC target + bundled SQLite)" -ForegroundColor Yellow }
} else { Write-Host "[MISSING] Visual Studio Installer  needed for Phase 1 (Build Tools 'Desktop development with C++')" -ForegroundColor Yellow }
if (Get-Command dotnet -ErrorAction SilentlyContinue) { dotnet --list-sdks }
$free = (Get-PSDrive -Name ($PWD.Drive.Name)).Free / 1GB
Write-Host ("Free space on {0}: {1:N1} GB (large-file tests need ~2x the test file size)" -f $PWD.Drive.Name, $free)
Write-Host "iOS builds require a Mac with Xcode; this cannot be done on Windows."
