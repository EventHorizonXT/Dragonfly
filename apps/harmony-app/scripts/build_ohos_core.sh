#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
HARMONY_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT_DIR="$(cd "$HARMONY_DIR/../.." && pwd)"

TARGET="aarch64-unknown-linux-ohos"

if [[ -z "${OHOS_NDK_HOME:-}" ]]; then
  echo "ERROR: OHOS_NDK_HOME is not set." >&2
  echo "Example: export OHOS_NDK_HOME=/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native" >&2
  exit 1
fi

if [[ ! -d "$OHOS_NDK_HOME/llvm/bin" ]]; then
  echo "ERROR: Invalid OHOS_NDK_HOME ($OHOS_NDK_HOME): missing llvm/bin." >&2
  exit 1
fi

if ! rustup target list --installed | grep -q "^${TARGET}$"; then
  echo "ERROR: Rust target '${TARGET}' is not installed." >&2
  echo "Run: rustup target add ${TARGET}" >&2
  exit 1
fi

echo "==> Cross-compiling core-ffi for ${TARGET}"
export CC_aarch64_unknown_linux_ohos="$OHOS_NDK_HOME/llvm/bin/aarch64-unknown-linux-ohos-clang"
export CXX_aarch64_unknown_linux_ohos="$OHOS_NDK_HOME/llvm/bin/aarch64-unknown-linux-ohos-clang++"
export AR_aarch64_unknown_linux_ohos="$OHOS_NDK_HOME/llvm/bin/llvm-ar"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER="$CC_aarch64_unknown_linux_ohos"

cd "$ROOT_DIR"
cargo build --locked --release -p core-ffi --target "$TARGET"

LIB_DST="$HARMONY_DIR/entry/libs/arm64-v8a"
INC_DST="$HARMONY_DIR/entry/src/main/cpp/include"
mkdir -p "$LIB_DST" "$INC_DST"

cp "$ROOT_DIR/target/${TARGET}/release/libcore_ffi.so" "$LIB_DST/libcore_ffi.so"
cp "$ROOT_DIR/crates/core-ffi/include/omnibox_ffi.h" "$INC_DST/omnibox_ffi.h"

echo "==> Done! Copied libcore_ffi.so -> $LIB_DST and omnibox_ffi.h -> $INC_DST"
