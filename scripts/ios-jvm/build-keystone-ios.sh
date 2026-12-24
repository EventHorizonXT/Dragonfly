#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
SRC_DIR="${IOS_JVM_SRC_DIR:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/ios-jvm-src}/keystone"
OUT_BASE="${ROOT_DIR}/third_party/ios-jvm"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"

if [ ! -d "${SRC_DIR}" ]; then
  echo "ERROR: keystone source not found at ${SRC_DIR}" >&2
  exit 1
fi

# Ensure ks_* symbols keep default visibility even in static library mode so JNA
# NativeLibrary.getProcess() resolves them via dlsym(RTLD_DEFAULT, ...) on iOS.
python3 - "${SRC_DIR}/include/keystone/keystone.h" <<'PY'
import sys
p = sys.argv[1]
t = open(p).read()
old = """#ifndef KEYSTONE_STATIC
#define KEYSTONE_EXPORT __attribute__((visibility("default")))
#else
#define KEYSTONE_EXPORT
#endif"""
new = '#define KEYSTONE_EXPORT __attribute__((visibility("default")))'
if old in t:
    open(p, "w").write(t.replace(old, new, 1))
    print("Patched keystone.h for default visibility on static iOS builds")
PY

build_target() {
  local rust_target="$1"
  local sdk_name="$2"
  local min_ver="$3"
  local min_flag="$4"

  local sdk_path
  sdk_path="$(xcrun --sdk "${sdk_name}" --show-sdk-path)"
  local build_dir="/tmp/df-build-keystone-${rust_target}"
  local out_lib="${OUT_BASE}/${rust_target}/lib/libkeystone.a"
  rm -rf "${build_dir}"
  mkdir -p "${build_dir}" "$(dirname "${out_lib}")"

  echo "=== Building static libkeystone.a (ARM + AArch64 only) for ${rust_target} ==="
  cmake -S "${SRC_DIR}" -B "${build_dir}" -G Ninja \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DCMAKE_SYSTEM_NAME=iOS \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET="${min_ver}" \
    -DCMAKE_OSX_SYSROOT="${sdk_path}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SHARED_LIBS=OFF \
    -DBUILD_LIBS_ONLY=ON \
    -DLLVM_TARGETS_TO_BUILD="ARM;AArch64" \
    -DCMAKE_C_FLAGS="${min_flag} -O2" \
    -DCMAKE_CXX_FLAGS="${min_flag} -O2 -std=c++14"

  cmake --build "${build_dir}" --target keystone -j"$(sysctl -n hw.ncpu)"
  cp "${build_dir}/llvm/lib/libkeystone.a" "${out_lib}"
  echo "OK: ${out_lib} ($(du -h "${out_lib}" | awk '{print $1}'))"
}

build_target "aarch64-apple-ios" "iphoneos" "15.0" "-miphoneos-version-min=15.0"
build_target "aarch64-apple-ios-sim" "iphonesimulator" "15.0" "-mios-simulator-version-min=15.0"
