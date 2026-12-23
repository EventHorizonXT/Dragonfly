#!/usr/bin/env bash
set -euo pipefail

# Packages Dragonfly's 2 streamlined universal Android APKs:
#   1. Dragonfly-Mobile-${VER}-android.apk        (Android Phone + Tablet, arm64-v8a + armeabi-v7a, Android 5.0+ API 21)
#   2. Dragonfly-TV-${VER}-android-universal.apk  (Android TV 4.4 ~ 15, arm64-v8a + armeabi-v7a, Android 4.4+ API 19)

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:-v26.12.24}"
VER_CODE="${2:-2612241}"

cd "$REPO_ROOT"
mkdir -p dist

bash "$REPO_ROOT/apps/android-app/scripts/build_native_apks.sh" "$VER" "$VER_CODE"
echo "ALL_ANDROID_VARIANTS_READY"
