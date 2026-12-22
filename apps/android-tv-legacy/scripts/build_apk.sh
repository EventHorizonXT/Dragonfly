#!/usr/bin/env bash
set -euo pipefail

# Builds Dragonfly TV Legacy APK (Android 4.4+ / API 19, 32-bit armeabi-v7a)
# using our 100% shared Rust `crates/core-ffi` + minimal native Java TV thin shell.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$APP_DIR/../.." && pwd)"

SDK="${ANDROID_HOME:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/android-sdk}"
NDK25="${ANDROID_NDK25_HOME:-$SDK/ndk/25.2.9519653}"
BUILD_TOOLS="${ANDROID_BUILD_TOOLS:-$SDK/build-tools/35.0.0}"
API19_JAR="$SDK/platforms/android-19/android.jar"
API35_JAR="$SDK/platforms/android-35/android.jar"
OUT_APK="${1:-$REPO_ROOT/dist/Dragonfly-TV-v26.12.22-android4.4-armv7.apk}"

HOST_TAG="darwin-x86_64"
if [[ ! -d "$NDK25/toolchains/llvm/prebuilt/$HOST_TAG" ]]; then
  HOST_TAG="linux-x86_64"
fi
LLVM_BIN="$NDK25/toolchains/llvm/prebuilt/$HOST_TAG/bin"
SYSROOT="$NDK25/toolchains/llvm/prebuilt/$HOST_TAG/sysroot"
CC19="$LLVM_BIN/armv7a-linux-androideabi19-clang"
CXX19="$LLVM_BIN/armv7a-linux-androideabi19-clang++"
AR_BIN="$LLVM_BIN/llvm-ar"
STRIP_BIN="$LLVM_BIN/llvm-strip"
READELF_BIN="$LLVM_BIN/llvm-readelf"

for req in "$CC19" "$API19_JAR" "$API35_JAR" "$BUILD_TOOLS/aapt2" "$BUILD_TOOLS/d8" "$BUILD_TOOLS/zipalign" "$BUILD_TOOLS/apksigner"; do
  if [[ ! -e "$req" ]]; then
    echo "ERROR: Required Android build tool missing: $req" >&2
    exit 1
  fi
done

WORK="$APP_DIR/.build"
rm -rf "$WORK"
mkdir -p "$WORK/obj" "$WORK/classes" "$WORK/dex" "$WORK/res-compiled" "$WORK/apk-stage/lib/armeabi-v7a" "$(dirname "$OUT_APK")"

echo "=== [1/6] Building Rust core-ffi staticlib (armv7-linux-androideabi, API 19) ==="
export CC_armv7_linux_androideabi="$CC19"
export CXX_armv7_linux_androideabi="$CXX19"
export AR_armv7_linux_androideabi="$AR_BIN"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$CC19"
export LIBCLANG_PATH="${LIBCLANG_PATH:-/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib}"
export BINDGEN_EXTRA_CLANG_ARGS_armv7_linux_androideabi="--sysroot=$SYSROOT -target armv7a-linux-androideabi19"

(cd "$REPO_ROOT" && cargo build --release -p core-ffi --target armv7-linux-androideabi --lib)

STATIC_LIB="$REPO_ROOT/target/armv7-linux-androideabi/release/libcore_ffi.a"
if [[ ! -f "$STATIC_LIB" ]]; then
  echo "ERROR: Expected staticlib not found at $STATIC_LIB" >&2
  exit 1
fi

echo "=== [2/6] Compiling JNI bridge + API 19 compat shim -> libdragonfly_core.so ==="
"$CC19" -O2 -fPIC -Wall -Wextra -c "$APP_DIR/jni/api19_compat.c" -o "$WORK/obj/api19_compat.o"
"$CC19" -O2 -fPIC -Wall -Wextra -c "$APP_DIR/jni/dragonfly_jni.c" -o "$WORK/obj/dragonfly_jni.o"

SO_OUT="$WORK/apk-stage/lib/armeabi-v7a/libdragonfly_core.so"
"$CC19" -shared -Wl,--gc-sections -Wl,-soname,libdragonfly_core.so \
  "$WORK/obj/dragonfly_jni.o" \
  "$STATIC_LIB" \
  "$WORK/obj/api19_compat.o" \
  -llog -ldl -lm -lc \
  -o "$SO_OUT"
"$STRIP_BIN" --strip-unneeded "$SO_OUT"
ls -lh "$SO_OUT"

echo "=== [3/6] Verifying 100% Android 4.4 (API 19) dynamic symbol compatibility ==="
python3 - "$READELF_BIN" "$SO_OUT" "$SYSROOT/usr/lib/arm-linux-androideabi/19" << 'PY'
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

echo "=== [4/6] Generating launcher icons & 320x180 Leanback TV banner ==="
GEN_RES="$WORK/res"
mkdir -p "$GEN_RES/values" "$GEN_RES/mipmap-xxhdpi" "$GEN_RES/mipmap-xhdpi" "$GEN_RES/mipmap-hdpi" "$GEN_RES/drawable-xhdpi"
cp "$APP_DIR/res/values/strings.xml" "$GEN_RES/values/strings.xml"

ICON_SRC="$REPO_ROOT/apps/nsh-app/assets/icon.png"
python3 - "$ICON_SRC" "$GEN_RES" << 'PY'
import sys
from PIL import Image, ImageDraw

icon_src, gen_res = sys.argv[1], sys.argv[2]
im = Image.open(icon_src).convert("RGBA")
im.resize((144, 144), Image.Resampling.LANCZOS).save(f"{gen_res}/mipmap-xxhdpi/ic_launcher.png")
im.resize((96, 96), Image.Resampling.LANCZOS).save(f"{gen_res}/mipmap-xhdpi/ic_launcher.png")
im.resize((72, 72), Image.Resampling.LANCZOS).save(f"{gen_res}/mipmap-hdpi/ic_launcher.png")

# 320x180 Android TV Leanback banner (Nocturne Cinema dark canvas + centered glowing dragonfly icon)
banner = Image.new("RGBA", (320, 180), (11, 14, 24, 255))
draw = ImageDraw.Draw(banner)
draw.rectangle([0, 0, 319, 179], outline=(42, 54, 84, 255), width=2)
badge = im.resize((120, 120), Image.Resampling.LANCZOS)
banner.paste(badge, (100, 30), badge)
banner.convert("RGB").save(f"{gen_res}/drawable-xhdpi/tv_banner.png")
PY

echo "=== [5/6] Compiling resources (aapt2) & Java strictly against Android 4.4 (API 19) ==="
"$BUILD_TOOLS/aapt2" compile --dir "$GEN_RES" -o "$WORK/res-compiled/res.zip"
"$BUILD_TOOLS/aapt2" link \
  -o "$WORK/base.apk" \
  -I "$API35_JAR" \
  --manifest "$APP_DIR/AndroidManifest.xml" \
  --java "$WORK/gen" \
  --min-sdk-version 19 \
  --target-sdk-version 35 \
  "$WORK/res-compiled/res.zip"

find "$APP_DIR/src" "$WORK/gen" -name '*.java' > "$WORK/sources.list"
javac -source 8 -target 8 -Xlint:-options -encoding UTF-8 -bootclasspath "$API19_JAR" -classpath "$API19_JAR" \
  -d "$WORK/classes" @"$WORK/sources.list"

CLASS_FILES="$(find "$WORK/classes" -name '*.class')"
"$BUILD_TOOLS/d8" --release --min-api 19 --lib "$API19_JAR" --output "$WORK/dex" $CLASS_FILES

echo "=== [6/6] Packaging, aligning, signing, and verifying APK ==="
cp "$WORK/base.apk" "$WORK/unaligned.apk"
cp "$WORK/dex/classes.dex" "$WORK/apk-stage/classes.dex"
(cd "$WORK/apk-stage" && zip -q -r "$WORK/unaligned.apk" classes.dex lib)

"$BUILD_TOOLS/zipalign" -f -p 4 "$WORK/unaligned.apk" "$WORK/aligned.apk"

KEYSTORE="$HOME/.android/debug.keystore"
if [[ ! -f "$KEYSTORE" ]]; then
  mkdir -p "$HOME/.android"
  keytool -genkeypair -v -keystore "$KEYSTORE" -storepass android -alias androiddebugkey \
    -keypass android -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Dragonfly TV,O=Dragonfly,C=CN" >/dev/null 2>&1
fi

"$BUILD_TOOLS/apksigner" sign \
  --ks "$KEYSTORE" \
  --ks-pass pass:android \
  --key-pass pass:android \
  --ks-key-alias androiddebugkey \
  --min-sdk-version 19 \
  --out "$OUT_APK" \
  "$WORK/aligned.apk"

"$BUILD_TOOLS/apksigner" verify --min-sdk-version 19 --print-certs "$OUT_APK"
"$BUILD_TOOLS/aapt2" dump badging "$OUT_APK" | grep -E "package:|sdkVersion:|targetSdkVersion:|native-code:|leanback|application-label"
rm -rf "$WORK"
echo "ANDROID_44_TV_APK_READY: $OUT_APK"
