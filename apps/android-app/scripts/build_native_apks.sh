#!/usr/bin/env bash
set -euo pipefail

# Builds our native FongMi-architecture Android APKs (Media3 ExoPlayer + TVBox JAR DexClassLoader + Rust core-ffi):
#   1. Dragonfly-Mobile-${VER}-android-arm64.apk       (dev.dragonfly.app, arm64-v8a, minSdk 21)
#   2. Dragonfly-TV-${VER}-android8plus-arm64.apk      (dev.dragonfly.tv, arm64-v8a, minSdk 21)
#   3. Dragonfly-TV-${VER}-android8plus-armv7.apk      (dev.dragonfly.tv, armeabi-v7a, minSdk 21)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$APP_ROOT/../.." && pwd)"
VER="${1:-v26.12.23_fix3}"
VER_NAME="${VER#v}"
VER_CODE="${2:-2612233}"

SDK="${ANDROID_HOME:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/android-sdk}"
NDK="${ANDROID_NDK_HOME:-$SDK/ndk/27.2.12479018}"
GRADLE="${GRADLE_BIN:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/gradle-8.11.1/bin/gradle}"
APKSIGNER="$SDK/build-tools/35.0.0/apksigner"

HOST_TAG="darwin-x86_64"
if [[ ! -d "$NDK/toolchains/llvm/prebuilt/$HOST_TAG" ]]; then
  HOST_TAG="linux-x86_64"
fi
LLVM_BIN="$NDK/toolchains/llvm/prebuilt/$HOST_TAG/bin"
SYSROOT="$NDK/toolchains/llvm/prebuilt/$HOST_TAG/sysroot"
AR_BIN="$LLVM_BIN/llvm-ar"
STRIP_BIN="$LLVM_BIN/llvm-strip"

export ANDROID_HOME="$SDK"
export ANDROID_SDK_ROOT="$SDK"
export LIBCLANG_PATH="${LIBCLANG_PATH:-/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib}"

echo "=== [1/4] Generating Android launcher icons & 320x180 Leanback TV banner ==="
python3 - "$REPO_ROOT/apps/nsh-app/assets/icon.png" "$APP_ROOT/app/src/main/res" <<'PY'
import os, sys
from PIL import Image, ImageDraw

src_icon, res_dir = sys.argv[1], sys.argv[2]
im = Image.open(src_icon).convert("RGBA")
for name, size in [("mipmap-mdpi", 48), ("mipmap-hdpi", 72), ("mipmap-xhdpi", 96), ("mipmap-xxhdpi", 144), ("mipmap-xxxhdpi", 192)]:
    d = os.path.join(res_dir, name)
    os.makedirs(d, exist_ok=True)
    im.resize((size, size), Image.Resampling.LANCZOS).save(os.path.join(d, "ic_launcher.png"))

banner_dir = os.path.join(res_dir, "drawable")
os.makedirs(banner_dir, exist_ok=True)
banner = Image.new("RGBA", (320, 180), (11, 14, 20, 255))
icon_small = im.resize((112, 112), Image.Resampling.LANCZOS)
banner.alpha_composite(icon_small, (32, 34))
draw = ImageDraw.Draw(banner)
draw.rectangle([162, 74, 286, 80], fill=(245, 165, 36, 255))
draw.rectangle([162, 92, 248, 97], fill=(203, 213, 225, 220))
banner.save(os.path.join(banner_dir, "tv_banner.png"))
PY

build_jni_so() {
  local RUST_TARGET="$1"
  local ABI="$2"
  local CC_BIN="$3"
  local CLANG_TARGET="$4"

  echo "=== Building Rust core-ffi + libdragonfly_core.so for $ABI ($RUST_TARGET) ==="
  export CC_aarch64_linux_android="$LLVM_BIN/aarch64-linux-android21-clang"
  export CXX_aarch64_linux_android="$LLVM_BIN/aarch64-linux-android21-clang++"
  export AR_aarch64_linux_android="$AR_BIN"
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$LLVM_BIN/aarch64-linux-android21-clang"
  export CC_armv7_linux_androideabi="$LLVM_BIN/armv7a-linux-androideabi21-clang"
  export CXX_armv7_linux_androideabi="$LLVM_BIN/armv7a-linux-androideabi21-clang++"
  export AR_armv7_linux_androideabi="$AR_BIN"
  export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$LLVM_BIN/armv7a-linux-androideabi21-clang"
  export BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$SYSROOT -target $CLANG_TARGET"

  (cd "$REPO_ROOT" && cargo build --release -p core-ffi --target "$RUST_TARGET" --lib)

  local STATIC_LIB="$REPO_ROOT/target/$RUST_TARGET/release/libcore_ffi.a"
  local OUT_DIR="$APP_ROOT/app/src/main/jniLibs/$ABI"
  local OBJ_DIR="$APP_ROOT/.jni-obj/$ABI"
  mkdir -p "$OUT_DIR" "$OBJ_DIR"

  "$CC_BIN" -O2 -fPIC -Wall -Wextra -c "$APP_ROOT/jni/dragonfly_jni.c" -o "$OBJ_DIR/dragonfly_jni.o"
  "$CC_BIN" -shared -Wl,--gc-sections \
    "$OBJ_DIR/dragonfly_jni.o" \
    -Wl,--whole-archive "$STATIC_LIB" -Wl,--no-whole-archive \
    -llog -ldl -lm -lc -o "$OUT_DIR/libdragonfly_core.so"
  "$STRIP_BIN" --strip-unneeded "$OUT_DIR/libdragonfly_core.so"
  ls -lh "$OUT_DIR/libdragonfly_core.so"
}

echo "=== [2/4] Building shared Rust core-ffi JNI libs (arm64-v8a + armeabi-v7a) ==="
build_jni_so "aarch64-linux-android" "arm64-v8a" "$LLVM_BIN/aarch64-linux-android21-clang" "aarch64-linux-android21"
build_jni_so "armv7-linux-androideabi" "armeabi-v7a" "$LLVM_BIN/armv7a-linux-androideabi21-clang" "armv7a-linux-androideabi21"

echo "=== [3/4] Running Android JVM Unit Tests (JarLoader / LocalProxy / Models / Sniffer) ==="
mkdir -p "$REPO_ROOT/dist"
(cd "$APP_ROOT" && "$GRADLE" --no-daemon testMobileDebugUnitTest)

echo "=== [4/4] Assembling all 3 native Android APKs (Mobile arm64, TV arm64, TV armv7) ==="
(cd "$APP_ROOT" && "$GRADLE" --no-daemon assembleMobileRelease \
  -PdragonflyAbi=arm64-v8a -PdragonflyVersionName="$VER_NAME" -PdragonflyVersionCode="$VER_CODE")
cp "$APP_ROOT/app/build/outputs/apk/mobile/release/app-mobile-release.apk" \
   "$REPO_ROOT/dist/Dragonfly-Mobile-${VER}-android-arm64.apk"

(cd "$APP_ROOT" && "$GRADLE" --no-daemon assembleTvRelease \
  -PdragonflyAbi=arm64-v8a -PdragonflyVersionName="$VER_NAME" -PdragonflyVersionCode="$VER_CODE")
cp "$APP_ROOT/app/build/outputs/apk/tv/release/app-tv-release.apk" \
   "$REPO_ROOT/dist/Dragonfly-TV-${VER}-android8plus-arm64.apk"

(cd "$APP_ROOT" && "$GRADLE" --no-daemon assembleTvRelease \
  -PdragonflyAbi=armeabi-v7a -PdragonflyVersionName="$VER_NAME" -PdragonflyVersionCode="$VER_CODE")
cp "$APP_ROOT/app/build/outputs/apk/tv/release/app-tv-release.apk" \
   "$REPO_ROOT/dist/Dragonfly-TV-${VER}-android8plus-armv7.apk"

for apk in \
  "$REPO_ROOT/dist/Dragonfly-Mobile-${VER}-android-arm64.apk" \
  "$REPO_ROOT/dist/Dragonfly-TV-${VER}-android8plus-arm64.apk" \
  "$REPO_ROOT/dist/Dragonfly-TV-${VER}-android8plus-armv7.apk"; do
  "$APKSIGNER" verify --print-certs "$apk"
done
echo "NATIVE_ANDROID_APKS_READY"
