#!/usr/bin/env bash
# Linux/macOS equivalent of test.ps1 (used for the Phase 1 CI run).
set -euo pipefail
cd "$(dirname "$0")/../core/rust"
cargo test --workspace
cargo test -p tv-cli --features fault-injection
if [[ "${1:-}" == "--large" || "${1:-}" == "--huge" ]]; then
  for t in large_100mb many_chunks_small_chunk_size large_2gb; do
    cargo test --release -p tv-engine --test large_files -- --ignored --exact --nocapture --test-threads=1 "$t"
  done
fi
if [[ "${1:-}" == "--huge" ]]; then
  for t in large_10gb large_50gb; do
    cargo test --release -p tv-engine --test large_files -- --ignored --exact --nocapture --test-threads=1 "$t"
  done
fi
