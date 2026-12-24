#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
SRC_DIR="${IOS_JVM_SRC_DIR:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/ios-jvm-src}/unicorn-tci"
OUT_BASE="${ROOT_DIR}/third_party/ios-jvm"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"

if [ ! -d "${SRC_DIR}" ]; then
  echo "ERROR: unicorn-tci source not found at ${SRC_DIR}" >&2
  exit 1
fi

# Patch 1: Cap iOS TCI translation buffer size to 32 MiB (instead of 1 GiB) so 3 GB iPads never OOM!
python3 - "${SRC_DIR}/qemu/accel/tcg/translate-all.c" <<'PY'
import sys
p = sys.argv[1]
txt = open(p).read()
old = "#define DEFAULT_CODE_GEN_BUFFER_SIZE_1 (1 * GiB)"
new = """#if defined(__APPLE__) && (defined(__ENVIRONMENT_IPHONE_OS_VERSION_MIN_REQUIRED__) || defined(__ENVIRONMENT_IPHONE_SIMULATOR_VERSION_MIN_REQUIRED__))
#define DEFAULT_CODE_GEN_BUFFER_SIZE_1 (32 * MiB)
#else
#define DEFAULT_CODE_GEN_BUFFER_SIZE_1 (1 * GiB)
#endif"""
if "32 * MiB" not in txt.split("TCG_TARGET_REG_BITS == 64")[1][:400] and old in txt:
    txt = txt.replace(old, new, 1)
    open(p, "w").write(txt)
    print("Patched translate-all.c: iOS TB buffer capped to 32 MiB")
else:
    print("translate-all.c already patched")
PY

build_target() {
  local rust_target="$1"
  local sdk_name="$2"
  local min_ver="$3"
  local min_flag="$4"

  local sdk_path
  sdk_path="$(xcrun --sdk "${sdk_name}" --show-sdk-path)"
  local build_dir="/tmp/df-build-unicorn-tci-${rust_target}"
  local out_lib_dir="${OUT_BASE}/${rust_target}/lib"
  local out_inc_dir="${OUT_BASE}/${rust_target}/unicorn/include"
  rm -rf "${build_dir}"
  mkdir -p "${build_dir}" "${out_lib_dir}" "${out_inc_dir}"

  echo "=== Building Unicorn TCI (pure interpreter, ZERO JIT) for ${rust_target} (${sdk_name}) ==="
  cmake -S "${SRC_DIR}" -B "${build_dir}" -G Ninja \
    -DCMAKE_SYSTEM_NAME=iOS \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET="${min_ver}" \
    -DCMAKE_OSX_SYSROOT="${sdk_path}" \
    -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SHARED_LIBS=OFF \
    -DUNICORN_BUILD_TESTS=OFF \
    -DUNICORN_INSTALL=OFF \
    -DUNICORN_ARCH="aarch64;arm" \
    -DUNICORN_INTERPRETER=ON \
    -DCMAKE_C_FLAGS="${min_flag} -O2 -Wno-implicit-function-declaration"

  cmake --build "${build_dir}" --target unicorn -j"$(sysctl -n hw.ncpu)"

  xcrun --sdk "${sdk_name}" libtool -static -o "${out_lib_dir}/libunicorn.a" \
    "${build_dir}/libunicorn-static.a" \
    "${build_dir}/libaarch64-softmmu.a" \
    "${build_dir}/libarm-softmmu.a" \
    "${build_dir}/libunicorn-common.a"
  cp -R "${SRC_DIR}/include/"* "${out_inc_dir}/"
  echo "OK: ${out_lib_dir}/libunicorn.a ($(du -h "${out_lib_dir}/libunicorn.a" | awk '{print $1}'))"

  # Compile static JNI bridge `libunicorn_java.a` exporting `JNI_OnLoad_unicorn_java` (JEP 178)
  # JEP 178 requires static JNI_OnLoad_<lib> to return at least JNI_VERSION_1_8.
  local jni_src="${IOS_JVM_SRC_DIR:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/ios-jvm-src}/unicorn-jni"
  local jni_inc="${BOOT_JDK:-/opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home}/include"
  if [ -f "${jni_src}/unicorn_Unicorn.c" ]; then
    python3 -c '
import sys
p = sys.argv[1]
t = open(p).read().replace("return JNI_VERSION_1_6;", "return JNI_VERSION_1_8;")
open(p, "w").write(t)
' "${jni_src}/unicorn_Unicorn.c"
    local cc
    cc="$(xcrun --sdk "${sdk_name}" --find clang)"
    "${cc}" -arch arm64 -isysroot "${sdk_path}" "${min_flag}" -O2 -fPIC \
      -I"${jni_inc}" -I"${jni_inc}/darwin" -I"${out_inc_dir}" -I"${jni_src}" \
      -DJNI_OnLoad=JNI_OnLoad_unicorn_java \
      -DJNI_OnUnload=JNI_OnUnload_unicorn_java \
      -c "${jni_src}/unicorn_Unicorn.c" -o "${build_dir}/unicorn_Unicorn.o"
    rm -f "${out_lib_dir}/libunicorn_java.a"
    xcrun --sdk "${sdk_name}" ar rcs "${out_lib_dir}/libunicorn_java.a" "${build_dir}/unicorn_Unicorn.o"
    echo "OK: ${out_lib_dir}/libunicorn_java.a ($(du -h "${out_lib_dir}/libunicorn_java.a" | awk '{print $1}'))"
  fi
}

build_target "aarch64-apple-ios" "iphoneos" "15.0" "-miphoneos-version-min=15.0"
build_target "aarch64-apple-ios-sim" "iphonesimulator" "15.0" "-mios-simulator-version-min=15.0"
