# Run the Phase 1 test suite.
#   scripts\test.ps1            unit + integration + process-crash tests
#   scripts\test.ps1 -Large     also 100 MiB, 5,000-chunk and 2 GiB streaming tests (release mode)
#   scripts\test.ps1 -Huge      also 10 GiB (needs ~25 GB free) and 50 GiB (needs ~110 GB free)
param([switch]$Large, [switch]$Huge)
$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot\..\core\rust"
try {
    cargo test --workspace
    if ($LASTEXITCODE) { throw "unit/integration tests failed" }
    cargo test -p tv-cli --features fault-injection
    if ($LASTEXITCODE) { throw "process-crash tests failed" }
    if ($Large -or $Huge) {
        foreach ($t in @("large_100mb", "many_chunks_small_chunk_size", "large_2gb")) {
            cargo test --release -p tv-engine --test large_files -- --ignored --exact --nocapture --test-threads=1 $t
            if ($LASTEXITCODE) { throw "$t failed" }
        }
    }
    if ($Huge) {
        foreach ($t in @("large_10gb", "large_50gb")) {
            cargo test --release -p tv-engine --test large_files -- --ignored --exact --nocapture --test-threads=1 $t
            if ($LASTEXITCODE) { throw "$t failed" }
        }
    }
    Write-Host "All requested tests passed." -ForegroundColor Green
} finally { Pop-Location }
