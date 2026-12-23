#!/usr/bin/env bash
set -euo pipefail

# Packages all 4 dedicated Android APKs for Dragonfly:
#   1. Android Mobile (arm64-v8a, Native FongMi-arch: Media3 ExoPlayer + TVBox JAR DexClassLoader + Rust core-ffi, Android 5.0+ API 21)
#   2. Android TV Modern 64-bit (arm64-v8a, Native FongMi TV: Media3 ExoPlayer + TVBox JAR DexClassLoader + Rust core-ffi, Android 5.0+ API 21)
#   3. Android TV Modern 32-bit (armeabi-v7a, Native FongMi TV: Media3 ExoPlayer + TVBox JAR DexClassLoader + Rust core-ffi, Android 5.0+ API 21)
#   4. Android TV Legacy 32-bit (armeabi-v7a, Native thin shell + Rust core-ffi, Android 4.4+ API 19)

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:-v26.12.23_fix3}"
VER_CODE="${2:-2612233}"
SDK="${ANDROID_HOME:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/android-sdk}"
AAPT2="$SDK/build-tools/35.0.0/aapt2"

export ANDROID_HOME="$SDK"
export ANDROID_SDK_ROOT="$SDK"
export ANDROID_NDK_HOME="$SDK/ndk/27.2.12479018"
export LIBCLANG_PATH="${LIBCLANG_PATH:-/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib}"

cd "$REPO_ROOT"
mkdir -p dist

echo "=== [1-3/4] Building Native Android Mobile + TV 64/32 APKs (Media3 ExoPlayer + TVBox JAR DexClassLoader + Rust core-ffi) ==="
bash "$REPO_ROOT/apps/android-app/scripts/build_native_apks.sh" "$VER" "$VER_CODE"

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
