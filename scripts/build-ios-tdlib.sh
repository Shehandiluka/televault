#!/usr/bin/env bash
# Builds the official TDLib (https://github.com/tdlib/td) + OpenSSL for iPhone
# (arm64, iOS 14+) as ONE static archive: libtdjson_all.a.
# macOS only. Output is cached by CI (key = TD_COMMIT + OPENSSL_VERSION).
set -euo pipefail
TD_COMMIT=${TD_COMMIT:-ba53e6aefe05047ca11c476bfad519c5d580e7d5}   # TDLib 1.8.72 (2026-12-10)
OPENSSL_VERSION=${OPENSSL_VERSION:-3.0.15}                         # OpenSSL 3.0 LTS
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${TDLIB_IOS_OUT:-$ROOT/.cache/tdlib-ios}
WORK=${RUNNER_TEMP:-/tmp}/tdlib-ios-work
JOBS=$(sysctl -n hw.ncpu)

if [[ -f "$OUT/libtdjson_all.a" ]]; then
  echo "TDLib (cached): $(ls -la "$OUT/libtdjson_all.a")"
else
  rm -rf "$WORK" && mkdir -p "$WORK" "$OUT"
  command -v gperf >/dev/null || brew install gperf
  command -v ninja >/dev/null || brew install ninja

  echo "== OpenSSL $OPENSSL_VERSION for iOS arm64"
  cd "$WORK"
  curl -fsSL -o openssl.tgz "https://github.com/openssl/openssl/releases/download/openssl-$OPENSSL_VERSION/openssl-$OPENSSL_VERSION.tar.gz"
  tar xzf openssl.tgz && cd "openssl-$OPENSSL_VERSION"
  ./Configure ios64-xcrun no-shared no-tests no-ui-console no-engine no-async -mios-version-min=14.0 --prefix="$WORK/openssl-ios" >/dev/null
  make -j"$JOBS" build_libs >/dev/null
  make install_dev >/dev/null
  SSL="$WORK/openssl-ios"

  echo "== TDLib $TD_COMMIT"
  cd "$WORK"
  git init -q td && cd td
  git remote add origin https://github.com/tdlib/td.git
  git fetch -q --depth 1 origin "$TD_COMMIT"
  git checkout -q FETCH_HEAD

  echo "== generate sources (native host)"
  mkdir native && cd native
  cmake -G Ninja -DCMAKE_BUILD_TYPE=Release .. >/dev/null
  cmake --build . --target prepare_cross_compiling -j"$JOBS" >/dev/null
  cd ..

  echo "== cross-compile for iPhone"
  mkdir ios && cd ios
  cmake -G Ninja .. \
    -DCMAKE_TOOLCHAIN_FILE=../CMake/iOS.cmake -DIOS_PLATFORM=OS -DIOS_ARCH=arm64 -DIOS_DEPLOYMENT_TARGET=14.0 \
    -DCMAKE_BUILD_TYPE=MinSizeRel -DTD_ENABLE_LTO=OFF \
    -DOPENSSL_FOUND=1 -DOPENSSL_INCLUDE_DIR="$SSL/include" \
    -DOPENSSL_CRYPTO_LIBRARY="$SSL/lib/libcrypto.a" -DOPENSSL_SSL_LIBRARY="$SSL/lib/libssl.a" \
    -DOPENSSL_LIBRARIES="$SSL/lib/libcrypto.a;$SSL/lib/libssl.a" \
    -DCMAKE_INSTALL_PREFIX="$WORK/td-install" >/dev/null
  ZERO_AR_DATE=1 cmake --build . --target tdjson_static -j"$JOBS"
  cmake --install . >/dev/null 2>&1 || true

  echo "== merge into one archive"
  LIBS=$(find . "$WORK/td-install" -name '*.a' 2>/dev/null | grep -v CMakeFiles | sort -u)
  echo "$LIBS"
  libtool -static -o "$OUT/libtdjson_all.a" $LIBS "$SSL/lib/libssl.a" "$SSL/lib/libcrypto.a" 2>/dev/null
  # (no `grep -q` in a pipe: with pipefail, nm's SIGPIPE would fail the check)
  nm -gU "$OUT/libtdjson_all.a" > "$WORK/symbols.txt" 2>/dev/null || true
  grep " _td_create_client_id" "$WORK/symbols.txt" || { echo "td_create_client_id missing"; exit 1; }
  ls -la "$OUT/libtdjson_all.a"
fi

DEST=$ROOT/apps/mobile/plugins/televault_native/ios/Frameworks
mkdir -p "$DEST"
cp "$OUT/libtdjson_all.a" "$DEST/libtdjson_all.a"
