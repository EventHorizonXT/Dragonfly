#!/usr/bin/env bash
set -euo pipefail

# Packages all 4 dedicated Android APKs for Dragonfly:
#   1. Android Mobile (arm64-v8a, NSH, Android 8.0+)
#   2. Android TV Modern 64-bit (arm64-v8a, NSH, Android 8.0+, forced TV layout + landscape)
#   3. Android TV Modern 32-bit (armeabi-v7a, NSH, Android 8.0+, forced TV layout + landscape)
#   4. Android TV Legacy 32-bit (armeabi-v7a, Native thin shell + Rust core-ffi, Android 4.4+ API 19)

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:-v26.12.22}"
SDK="${ANDROID_HOME:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/android-sdk}"
APKSIGNER="$SDK/build-tools/35.0.0/apksigner"
AAPT2="$SDK/build-tools/35.0.0/aapt2"

export ANDROID_HOME="$SDK"
export ANDROID_SDK_ROOT="$SDK"
export ANDROID_NDK_HOME="$SDK/ndk/27.2.12479018"
export LIBCLANG_PATH="${LIBCLANG_PATH:-/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib}"

cd "$REPO_ROOT"
mkdir -p dist

# Ensure nsh.json is always restored even on failure
BACKUP_NSH="$(mktemp)"
cp apps/nsh-app/nsh.json "$BACKUP_NSH"
cleanup() {
  cp "$BACKUP_NSH" apps/nsh-app/nsh.json
  rm -f "$BACKUP_NSH"
}
trap cleanup EXIT

echo "=== [1/4] Android Mobile (arm64-v8a, NSH, Android 8.0+) ==="
rm -rf dist/android-mobile
DRAGONFLY_DEFAULT_FORM_FACTOR=mobile \
  nsh package --target android --abi arm64-v8a --out dist/android-mobile apps/nsh-app
MOBILE_APK="$(find dist/android-mobile -maxdepth 3 -name '*.apk' -print -quit)"
"$APKSIGNER" verify --print-certs "$MOBILE_APK"
cp "$MOBILE_APK" "dist/Dragonfly-Mobile-${VER}-android-arm64.apk"

echo "=== [2/4] Android TV Modern 64-bit (arm64-v8a, NSH, Android 8.0+) ==="
cp apps/nsh-app/nsh.tv.json apps/nsh-app/nsh.json
rm -rf dist/android-tv-arm64
DRAGONFLY_DEFAULT_FORM_FACTOR=tv \
  nsh package --target android --abi arm64-v8a --out dist/android-tv-arm64 apps/nsh-app
TV64_APK="$(find dist/android-tv-arm64 -maxdepth 3 -name '*.apk' -print -quit)"
"$APKSIGNER" verify --print-certs "$TV64_APK"
cp "$TV64_APK" "dist/Dragonfly-TV-${VER}-android8plus-arm64.apk"

echo "=== [3/4] Android TV Modern 32-bit (armeabi-v7a, NSH, Android 8.0+) ==="
rm -rf dist/android-tv-armv7
DRAGONFLY_DEFAULT_FORM_FACTOR=tv \
  nsh package --target android --abi armeabi-v7a --out dist/android-tv-armv7 apps/nsh-app
TV32_APK="$(find dist/android-tv-armv7 -maxdepth 3 -name '*.apk' -print -quit)"
"$APKSIGNER" verify --print-certs "$TV32_APK"
cp "$TV32_APK" "dist/Dragonfly-TV-${VER}-android8plus-armv7.apk"

# Restore default mobile manifest before legacy build
cp "$BACKUP_NSH" apps/nsh-app/nsh.json

echo "=== [4/4] Android TV Legacy 32-bit (armeabi-v7a, Native + Rust core-ffi, Android 4.4+ API 19) ==="
bash "$REPO_ROOT/apps/android-tv-legacy/scripts/build_apk.sh" "$REPO_ROOT/dist/Dragonfly-TV-${VER}-android4.4-armv7.apk"

echo "=== Verifying all 4 Android APKs ==="
for apk in \
  "dist/Dragonfly-Mobile-${VER}-android-arm64.apk" \
  "dist/Dragonfly-TV-${VER}-android8plus-arm64.apk" \
  "dist/Dragonfly-TV-${VER}-android8plus-armv7.apk" \
  "dist/Dragonfly-TV-${VER}-android4.4-armv7.apk"; do
  echo "--- $apk ---"
  "$AAPT2" dump badging "$apk" | grep -E "package:|sdkVersion:|targetSdkVersion:|native-code:|application-label"
done
echo "ALL_ANDROID_VARIANTS_READY"
