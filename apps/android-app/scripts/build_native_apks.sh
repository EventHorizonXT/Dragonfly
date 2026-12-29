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
if [[ ! "$VER" =~ ^v[0-9]{2}\.[0-9]{2}\.[0-9]{2}(_fix[1-9][0-9]*)?$ || ! "$VER_CODE" =~ ^[1-9][0-9]*$ ]]; then
  echo "FAIL: Expected vYY.MM.DD[_fixN] and a positive versionCode." >&2
  exit 2
fi
echo "Building Dragonfly Android APKs: versionName=${VER_NAME}, versionCode=${VER_CODE} (tag=${VER})"

# Release APKs must use an externally supplied production keystore. CI can still exercise
# compilation and packaging with DRAGONFLY_ALLOW_UNSIGNED=1, but never calls that output a release.
SIGNING_VARS=(DRAGONFLY_ANDROID_KEYSTORE DRAGONFLY_ANDROID_KEYSTORE_PASSWORD
              DRAGONFLY_ANDROID_KEY_ALIAS DRAGONFLY_ANDROID_KEY_PASSWORD)
if [[ "${DRAGONFLY_ALLOW_UNSIGNED:-0}" == "1" ]]; then
  unset "${SIGNING_VARS[@]}"
  APK_SUFFIX="-unsigned"
  OUTPUT_DIR="$APP_ROOT/app/build/outputs/unsigned-check/$VER"
else
  for var in "${SIGNING_VARS[@]}"; do
    if [[ -z "${!var:-}" ]]; then
      echo "FAIL: Release signing requires $var. Use DRAGONFLY_ALLOW_UNSIGNED=1 for validation only." >&2
      exit 2
    fi
  done
  APK_SUFFIX=""
  OUTPUT_DIR="$REPO_ROOT/dist"
fi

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
import io, os, sys
from pathlib import Path
from PIL import Image, ImageDraw

def save_if_changed(image, path):
    output = io.BytesIO()
    image.save(output, format="PNG")
    path = Path(path)
    if not path.is_file() or path.read_bytes() != output.getvalue():
        path.write_bytes(output.getvalue())

src_icon, res_dir = sys.argv[1], sys.argv[2]
im = Image.open(src_icon).convert("RGBA")
for name, size in [("mipmap-mdpi", 48), ("mipmap-hdpi", 72), ("mipmap-xhdpi", 96), ("mipmap-xxhdpi", 144), ("mipmap-xxxhdpi", 192)]:
    d = os.path.join(res_dir, name)
    os.makedirs(d, exist_ok=True)
    save_if_changed(im.resize((size, size), Image.Resampling.LANCZOS), os.path.join(d, "ic_launcher.png"))

banner_dir = os.path.join(res_dir, "drawable")
os.makedirs(banner_dir, exist_ok=True)
banner = Image.new("RGBA", (320, 180), (8, 10, 15, 255))
icon_small = im.resize((112, 112), Image.Resampling.LANCZOS)
banner.alpha_composite(icon_small, (32, 34))
draw = ImageDraw.Draw(banner)
# Titanium Sapphire accent bars matching Dragonfly 3D icon
draw.rectangle([162, 74, 286, 80], fill=(74, 158, 255, 255))
draw.rectangle([162, 92, 248, 97], fill=(124, 192, 255, 210))
save_if_changed(banner, os.path.join(banner_dir, "tv_banner.png"))
PY

echo "=== [2/5] Building arm64-v8a libdragonfly_core.so (NDK 27, API 21) ==="
(
  export CC_aarch64_linux_android="$LLVM27_BIN/aarch64-linux-android21-clang"
  export CXX_aarch64_linux_android="$LLVM27_BIN/aarch64-linux-android21-clang++"
  export AR_aarch64_linux_android="$LLVM27_BIN/llvm-ar"
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$LLVM27_BIN/aarch64-linux-android21-clang"
  export BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$SYSROOT27 -target aarch64-linux-android21"
  cd "$REPO_ROOT" && cargo build --locked --release -p core-ffi --target aarch64-linux-android --lib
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
  cd "$REPO_ROOT" && cargo build --locked --release -p core-ffi --target armv7-linux-androideabi --lib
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
(cd "$APP_ROOT" && "$GRADLE" --no-daemon testMobileDebugUnitTest testTvDebugUnitTest)

echo "=== [5/5] Assembling Mobile and TV APKs ==="
(cd "$APP_ROOT" && "$GRADLE" --no-daemon assembleMobileRelease assembleTvRelease \
  -PdragonflyAbis="arm64-v8a,armeabi-v7a" \
  -PdragonflyVersionName="$VER_NAME" -PdragonflyVersionCode="$VER_CODE")
APK_ROOT="$APP_ROOT/app/build/outputs/apk"
MOBILE_APK="$APK_ROOT/mobile/release/app-mobile-release${APK_SUFFIX}.apk"
TV_APK="$APK_ROOT/tv/release/app-tv-release${APK_SUFFIX}.apk"

# Inspect the actual APK manifests and packaged JNI libraries. An ABI reported
# by a third-party dependency does not guarantee our own library is present.
python3 - "$AAPT2" "$MOBILE_APK" "$TV_APK" "$VER_NAME" "$VER_CODE" <<'PY'
import re, subprocess, sys, zipfile

aapt2, mobile, tv, version_name, version_code = sys.argv[1:]
machines = {"arm64-v8a": 183, "armeabi-v7a": 40}  # ELF EM_AARCH64 / EM_ARM
for apk, app_id, min_sdk in [(mobile, "dev.dragonfly.app", "21"), (tv, "dev.dragonfly.tv", "19")]:
    badging = subprocess.check_output([aapt2, "dump", "badging", apk], text=True)
    def require(pattern, expected, label):
        match = re.search(pattern, badging, re.MULTILINE)
        if not match or match.group(1) != expected:
            raise SystemExit(f"FAIL: {apk} expected {label}={expected}, saw {match and match.group(1)}")

    require(r"^package: name='([^']+)'", app_id, "applicationId")
    require(r"^package: .* versionName='([^']+)'", version_name, "versionName")
    require(r"^package: .* versionCode='([^']+)'", version_code, "versionCode")
    require(r"^(?:minSdkVersion|sdkVersion):'([0-9]+)'", min_sdk, "minSdk")
    require(r"^targetSdkVersion:'([0-9]+)'", "35", "targetSdk")
    native = re.search(r"^native-code: (.+)$", badging, re.MULTILINE)
    if not native or set(re.findall(r"'([^']+)'", native.group(1))) != set(machines):
        raise SystemExit(f"FAIL: {apk} must include exactly arm64-v8a and armeabi-v7a")
    with zipfile.ZipFile(apk) as archive:
        for abi, machine in machines.items():
            name = f"lib/{abi}/libdragonfly_core.so"
            if archive.namelist().count(name) != 1:
                raise SystemExit(f"FAIL: {apk} missing or duplicate {name}")
            with archive.open(name) as stream:
                header = stream.read(20)
            if header[:4] != b"\x7fELF" or int.from_bytes(header[18:20], "little") != machine:
                raise SystemExit(f"FAIL: {apk} invalid ELF architecture in {name}")
    print(f"PASS: {app_id} {version_name} ({version_code}) minSdk={min_sdk} targetSdk=35 arm64-v8a + armeabi-v7a")
PY

if [[ -z "$APK_SUFFIX" ]]; then
  "$APKSIGNER" verify --min-sdk-version 21 "$MOBILE_APK"
  "$APKSIGNER" verify --min-sdk-version 19 "$TV_APK"
fi

# Only copy after *both* variants have passed all applicable checks.
mkdir -p "$OUTPUT_DIR"
cp "$MOBILE_APK" "$OUTPUT_DIR/Dragonfly-Mobile-${VER}-android${APK_SUFFIX}.apk"
cp "$TV_APK" "$OUTPUT_DIR/Dragonfly-TV-${VER}-android-universal${APK_SUFFIX}.apk"
if [[ -n "$APK_SUFFIX" ]]; then
  echo "UNSIGNED_BUILD_MATRIX_ONLY: $OUTPUT_DIR (not for release)"
else
  echo "UNIVERSAL_ANDROID_APKS_READY: $OUTPUT_DIR"
fi
