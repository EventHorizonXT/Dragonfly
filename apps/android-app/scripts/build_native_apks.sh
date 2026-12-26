#!/usr/bin/env bash
set -euo pipefail

# Builds Dragonfly's 2 streamlined universal native Android APKs:
#   1. Dragonfly-Mobile-${VER}-android.apk        (Phone + Tablet, arm64-v8a + armeabi-v7a, minSdk 21)
#   2. Dragonfly-TV-${VER}-android-universal.apk  (Android TV 4.4 ~ 15, arm64-v8a + armeabi-v7a, minSdk 19)
#
# Architecture highlight:
# - `armeabi-v7a/libdragonfly_core.so` is compiled with NDK 25 (API 19) + `api19_compat.c`
#   and verified 100% API-19 Bionic-compatible via `llvm-readelf`, while `arm64-v8a/libdragonfly_core.so`
#   is compiled with NDK 27 (API 21). Both export modern + legacy JNI symbols!

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$APP_ROOT/../.." && pwd)"
# M12: Parse single source of truth from app/build.gradle only when CLI version args are omitted
# (supports single-quoted, double-quoted, and unquoted Groovy defaults cleanly).
read_gradle_default() {
  python3 - "$APP_ROOT/app/build.gradle" "$1" << 'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8").read()
prop = sys.argv[2]
m = re.search(
    rf"project\.hasProperty\(\s*['\"]{re.escape(prop)}['\"]\s*\)[^\n]*?:\s*(?:['\"]([^'\"]+)['\"]|([0-9]+))",
    text,
)
if m:
    print(m.group(1) or m.group(2))
PY
}

if [[ -n "${1:-}" ]]; then
  VER="$1"
else
  GRADLE_VER_NAME="$(read_gradle_default dragonflyVersionName)"
  if [[ -z "$GRADLE_VER_NAME" ]]; then
    echo "FAIL: Could not read default dragonflyVersionName from $APP_ROOT/app/build.gradle" >&2
    exit 1
  fi
  VER="v${GRADLE_VER_NAME}"
fi
VER_NAME="${VER#v}"

if [[ -n "${2:-}" ]]; then
  VER_CODE="$2"
else
  GRADLE_VER_CODE="$(read_gradle_default dragonflyVersionCode)"
  if [[ -z "$GRADLE_VER_CODE" ]]; then
    echo "FAIL: Could not read default dragonflyVersionCode from $APP_ROOT/app/build.gradle" >&2
    exit 1
  fi
  VER_CODE="$GRADLE_VER_CODE"
fi
echo "Building Dragonfly Android APKs: versionName=${VER_NAME}, versionCode=${VER_CODE} (tag=${VER})"

SDK="${ANDROID_HOME:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/android-sdk}"
NDK27="${ANDROID_NDK_HOME:-$SDK/ndk/27.2.12479018}"
NDK25="${ANDROID_NDK25_HOME:-$SDK/ndk/25.2.9519653}"
GRADLE="${GRADLE_BIN:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/gradle-8.11.1/bin/gradle}"
APKSIGNER="$SDK/build-tools/35.0.0/apksigner"
AAPT2="$SDK/build-tools/35.0.0/aapt2"

HOST_TAG="darwin-x86_64"
if [[ ! -d "$NDK27/toolchains/llvm/prebuilt/$HOST_TAG" ]]; then
  HOST_TAG="linux-x86_64"
fi
LLVM27_BIN="$NDK27/toolchains/llvm/prebuilt/$HOST_TAG/bin"
SYSROOT27="$NDK27/toolchains/llvm/prebuilt/$HOST_TAG/sysroot"
LLVM25_BIN="$NDK25/toolchains/llvm/prebuilt/$HOST_TAG/bin"
SYSROOT25="$NDK25/toolchains/llvm/prebuilt/$HOST_TAG/sysroot"

export ANDROID_HOME="$SDK"
export ANDROID_SDK_ROOT="$SDK"
export LIBCLANG_PATH="${LIBCLANG_PATH:-/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib}"

echo "=== [1/5] Generating Android launcher icons & 320x180 Sapphire Leanback TV banner ==="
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
banner = Image.new("RGBA", (320, 180), (8, 10, 15, 255))
icon_small = im.resize((112, 112), Image.Resampling.LANCZOS)
banner.alpha_composite(icon_small, (32, 34))
draw = ImageDraw.Draw(banner)
# Titanium Sapphire accent bars matching Dragonfly 3D icon
draw.rectangle([162, 74, 286, 80], fill=(74, 158, 255, 255))
draw.rectangle([162, 92, 248, 97], fill=(124, 192, 255, 210))
banner.save(os.path.join(banner_dir, "tv_banner.png"))
PY

echo "=== [2/5] Building arm64-v8a libdragonfly_core.so (NDK 27, API 21) ==="
(
  export CC_aarch64_linux_android="$LLVM27_BIN/aarch64-linux-android21-clang"
  export CXX_aarch64_linux_android="$LLVM27_BIN/aarch64-linux-android21-clang++"
  export AR_aarch64_linux_android="$LLVM27_BIN/llvm-ar"
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$LLVM27_BIN/aarch64-linux-android21-clang"
  export BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$SYSROOT27 -target aarch64-linux-android21"
  cd "$REPO_ROOT" && cargo build --release -p core-ffi --target aarch64-linux-android --lib
)
STATIC_ARM64="$REPO_ROOT/target/aarch64-linux-android/release/libcore_ffi.a"
OUT_ARM64="$APP_ROOT/app/src/main/jniLibs/arm64-v8a"
OBJ_ARM64="$APP_ROOT/.jni-obj/arm64-v8a"
mkdir -p "$OUT_ARM64" "$OBJ_ARM64"
"$LLVM27_BIN/aarch64-linux-android21-clang" -O2 -fPIC -Wall -Wextra -c "$APP_ROOT/jni/dragonfly_jni.c" -o "$OBJ_ARM64/dragonfly_jni.o"
"$LLVM27_BIN/aarch64-linux-android21-clang" -shared -Wl,--gc-sections -Wl,-soname,libdragonfly_core.so \
  "$OBJ_ARM64/dragonfly_jni.o" \
  -Wl,--whole-archive "$STATIC_ARM64" -Wl,--no-whole-archive \
  -llog -ldl -lm -lc -o "$OUT_ARM64/libdragonfly_core.so"
"$LLVM27_BIN/llvm-strip" --strip-unneeded "$OUT_ARM64/libdragonfly_core.so"
ls -lh "$OUT_ARM64/libdragonfly_core.so"

echo "=== [3/5] Building armeabi-v7a libdragonfly_core.so (NDK 25, API 19 + api19_compat.c) ==="
CC19="$LLVM25_BIN/armv7a-linux-androideabi19-clang"
CXX19="$LLVM25_BIN/armv7a-linux-androideabi19-clang++"
(
  export CC_armv7_linux_androideabi="$CC19"
  export CXX_armv7_linux_androideabi="$CXX19"
  export AR_armv7_linux_androideabi="$LLVM25_BIN/llvm-ar"
  export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$CC19"
  export BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$SYSROOT25 -target armv7a-linux-androideabi19"
  export BINDGEN_EXTRA_CLANG_ARGS_armv7_linux_androideabi="--sysroot=$SYSROOT25 -target armv7a-linux-androideabi19"
  cd "$REPO_ROOT" && cargo build --release -p core-ffi --target armv7-linux-androideabi --lib
)
STATIC_ARMV7="$REPO_ROOT/target/armv7-linux-androideabi/release/libcore_ffi.a"
OUT_ARMV7="$APP_ROOT/app/src/main/jniLibs/armeabi-v7a"
OBJ_ARMV7="$APP_ROOT/.jni-obj/armeabi-v7a"
mkdir -p "$OUT_ARMV7" "$OBJ_ARMV7"
"$CC19" -O2 -fPIC -Wall -Wextra -c "$REPO_ROOT/apps/android-tv-legacy/jni/api19_compat.c" -o "$OBJ_ARMV7/api19_compat.o"
"$CC19" -O2 -fPIC -Wall -Wextra -c "$APP_ROOT/jni/dragonfly_jni.c" -o "$OBJ_ARMV7/dragonfly_jni.o"
"$CC19" -shared -Wl,--gc-sections -Wl,-soname,libdragonfly_core.so \
  "$OBJ_ARMV7/dragonfly_jni.o" \
  "$STATIC_ARMV7" \
  "$OBJ_ARMV7/api19_compat.o" \
  -llog -ldl -lm -lc -o "$OUT_ARMV7/libdragonfly_core.so"
"$LLVM25_BIN/llvm-strip" --strip-unneeded "$OUT_ARMV7/libdragonfly_core.so"
ls -lh "$OUT_ARMV7/libdragonfly_core.so"

echo "=== Verifying 100% Android 4.4 (API 19) dynamic symbol compatibility for armeabi-v7a ==="
python3 - "$LLVM25_BIN/llvm-readelf" "$OUT_ARMV7/libdragonfly_core.so" "$SYSROOT25/usr/lib/arm-linux-androideabi/19" << 'PY'
import subprocess, sys
readelf, so, api19_dir = sys.argv[1], sys.argv[2], sys.argv[3]

def get_needed(p):
    out = subprocess.check_output([readelf, "-d", p], text=True)
    return [l.split("[")[1].split("]")[0] for l in out.splitlines() if "NEEDED" in l and "[" in l]

def syms(p, want_undef):
    out = subprocess.check_output([readelf, "--dyn-syms", p], text=True)
    s = set()
    for l in out.splitlines():
        parts = l.split()
        if len(parts) >= 8:
            is_und = (parts[6] == "UND")
            if want_undef and is_und and parts[4] != "WEAK":
                s.add(parts[7].split("@")[0])
            elif not want_undef and not is_und:
                s.add(parts[7].split("@")[0])
    return s

needed = get_needed(so)
avail = set()
for lib in needed:
    avail |= syms(f"{api19_dir}/{lib}", False)
undef = syms(so, True)
missing = sorted(undef - avail)
print(f"NEEDED={needed} | strong_UND={len(undef)} | missing_from_API19={len(missing)}")
if missing:
    print("FAIL: Missing symbols on Android 4.4 (API 19):", missing, file=sys.stderr)
    sys.exit(1)
print("OK: 100% of dynamic symbols exist in Android 4.4 (API 19) Bionic!")
PY

echo "=== [4/5] Running Android JVM Unit Tests (JarLoader / LocalProxy / Models / Sniffer) ==="
mkdir -p "$REPO_ROOT/dist"
(cd "$APP_ROOT" && "$GRADLE" --no-daemon testMobileDebugUnitTest)

echo "=== [5/5] Assembling 2 Universal Android APKs (Phone+Tablet & Universal TV 4.4-15) ==="
(cd "$APP_ROOT" && "$GRADLE" --no-daemon assembleMobileRelease \
  -PdragonflyAbis="arm64-v8a,armeabi-v7a" \
  -PdragonflyVersionName="$VER_NAME" -PdragonflyVersionCode="$VER_CODE")
MOBILE_APK="$REPO_ROOT/dist/Dragonfly-Mobile-${VER}-android.apk"
cp "$APP_ROOT/app/build/outputs/apk/mobile/release/app-mobile-release.apk" "$MOBILE_APK"

(cd "$APP_ROOT" && "$GRADLE" --no-daemon assembleTvRelease \
  -PdragonflyAbis="arm64-v8a,armeabi-v7a" \
  -PdragonflyVersionName="$VER_NAME" -PdragonflyVersionCode="$VER_CODE")
TV_APK="$REPO_ROOT/dist/Dragonfly-TV-${VER}-android-universal.apk"
cp "$APP_ROOT/app/build/outputs/apk/tv/release/app-tv-release.apk" "$TV_APK"

"$APKSIGNER" verify --min-sdk-version 21 --print-certs "$MOBILE_APK"
"$APKSIGNER" verify --min-sdk-version 19 --print-certs "$TV_APK"

echo "=== Badging Verification ==="
for apk in "$MOBILE_APK" "$TV_APK"; do
  echo "--- $apk ($(du -h "$apk" | cut -f1)) ---"
  BADGING="$("$AAPT2" dump badging "$apk")"
  echo "$BADGING" | grep -E "package:|sdkVersion:|targetSdkVersion:|native-code:|leanback|application-label"
  if ! echo "$BADGING" | grep -q "versionCode='${VER_CODE}'"; then
    echo "FAIL: $apk versionCode mismatch (expected ${VER_CODE})" >&2
    exit 1
  fi
  if ! echo "$BADGING" | grep -q "versionName='${VER_NAME}'"; then
    echo "FAIL: $apk versionName mismatch (expected ${VER_NAME})" >&2
    exit 1
  fi
done
echo "UNIVERSAL_ANDROID_APKS_READY"
