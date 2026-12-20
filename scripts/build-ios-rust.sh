#!/usr/bin/env bash
# Builds the Rust core (tv-ffi) as a static library for iPhone (arm64).
set -euo pipefail
cd "$(dirname "$0")/../core/rust"
rustup target add aarch64-apple-ios >/dev/null
export IPHONEOS_DEPLOYMENT_TARGET=14.0
# staticlib only: TDLib symbols are resolved when the app links (a cdylib would fail here)
CARGO_PROFILE_RELEASE_DEBUG=0 cargo rustc --release --locked --target aarch64-apple-ios -p tv-ffi --features tdjson --crate-type staticlib
OUT=../../apps/mobile/plugins/televault_native/ios/Frameworks
mkdir -p "$OUT"
cp target/aarch64-apple-ios/release/libtv_ffi.a "$OUT/libtv_ffi.a"
ls -la "$OUT/libtv_ffi.a"
