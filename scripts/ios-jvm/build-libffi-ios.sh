#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
SRC_DIR="${IOS_JVM_SRC_DIR:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/ios-jvm-src}/libffi"
OUT_BASE="${ROOT_DIR}/third_party/ios-jvm"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"

if [ ! -d "${SRC_DIR}" ]; then
  echo "ERROR: libffi source not found at ${SRC_DIR}" >&2
  exit 1
fi

cd "${SRC_DIR}"
if [ ! -f configure ]; then
  ./autogen.sh
fi

build_target() {
  local rust_target="$1"
  local sdk_name="$2"
  local min_flag="$3"
  local host_triple="$4"

  local sdk_path
  sdk_path="$(xcrun --sdk "${sdk_name}" --show-sdk-path)"
  local cc
  cc="$(xcrun --sdk "${sdk_name}" --find clang)"
  local ar
  ar="$(xcrun --sdk "${sdk_name}" --find ar)"
  local ranlib
  ranlib="$(xcrun --sdk "${sdk_name}" --find ranlib)"

  local build_dir="/tmp/df-build-libffi-${rust_target}"
  local prefix="${OUT_BASE}/${rust_target}/libffi"
  rm -rf "${build_dir}" "${prefix}"
  mkdir -p "${build_dir}" "${prefix}" "${OUT_BASE}/${rust_target}/lib"

  local cflags="-arch arm64 -isysroot ${sdk_path} ${min_flag} -O2 -fPIC"
  echo "=== Building libffi for ${rust_target} (${sdk_name}) ==="
  (
    cd "${build_dir}"
    CC="${cc}" \
    CXX="$(xcrun --sdk "${sdk_name}" --find clang++)" \
    AR="${ar}" \
    RANLIB="${ranlib}" \
    CFLAGS="${cflags}" \
    LDFLAGS="${cflags}" \
    gcc_cv_as_cfi_pseudo_op=no \
    "${SRC_DIR}/configure" \
      --host="${host_triple}" \
      --prefix="${prefix}" \
      --enable-static \
      --disable-shared \
      --disable-docs \
      --disable-multi-os-directory
    make -j"$(sysctl -n hw.ncpu)"
    make install
  )

  cp "${prefix}/lib/libffi.a" "${OUT_BASE}/${rust_target}/lib/libffi.a"
  echo "OK: ${OUT_BASE}/${rust_target}/lib/libffi.a ($(du -h "${OUT_BASE}/${rust_target}/lib/libffi.a" | awk '{print $1}'))"
}

build_target "aarch64-apple-ios" "iphoneos" "-miphoneos-version-min=15.0" "aarch64-apple-darwin"
build_target "aarch64-apple-ios-sim" "iphonesimulator" "-mios-simulator-version-min=15.0" "aarch64-apple-darwin"
