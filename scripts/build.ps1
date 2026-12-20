# Build the Rust core and the televault CLI (release).
$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot\..\core\rust"
try { cargo build --release --workspace; Write-Host "Binary: core\rust\target\release\televault.exe" }
finally { Pop-Location }
