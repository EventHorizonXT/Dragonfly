#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
JNA_ROOT="${IOS_JVM_SRC_DIR:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/ios-jvm-src}/jna-5.10.0"
SRC_DIR="${JNA_ROOT}/native"
OUT_BASE="${ROOT_DIR}/third_party/ios-jvm"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"

if [ ! -f "${SRC_DIR}/dispatch.c" ]; then
  echo "ERROR: JNA 5.10.0 native sources not found at ${SRC_DIR}" >&2
  exit 1
fi

# Generate com_sun_jna_Native.h and com_sun_jna_Function.h via javac -h
GEN_HDR_DIR="/tmp/df-jna-headers"
GEN_CLS_DIR="/tmp/df-jna-classes"
rm -rf "${GEN_HDR_DIR}" "${GEN_CLS_DIR}"
mkdir -p "${GEN_HDR_DIR}" "${GEN_CLS_DIR}"
JAVAC_BIN="$(/usr/libexec/java_home -v 21 2>/dev/null || echo /opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home)/bin/javac"
find "${JNA_ROOT}/src/com/sun/jna" -name "*.java" > /tmp/df-jna-srcs.txt
"${JAVAC_BIN}" -h "${GEN_HDR_DIR}" -d "${GEN_CLS_DIR}" -Xlint:none @/tmp/df-jna-srcs.txt 2>/dev/null || true
ls -la "${GEN_HDR_DIR}"/com_sun_jna_*.h

# JEP 178 requires statically linked JNI_OnLoad_<lib> to return JNI_VERSION_1_8 or newer
python3 - "${SRC_DIR}/dispatch.c" <<'PY'
import sys
p = sys.argv[1]
t = open(p).read()
old = "int result = JNI_VERSION_1_4;"
new = "int result = JNI_VERSION_1_8;"
if old in t:
    open(p, "w").write(t.replace(old, new, 1))
    print("Patched dispatch.c JNI_OnLoad to return JNI_VERSION_1_8 (JEP 178)")
PY

build_target() {
  local rust_target="$1"
  local sdk_name="$2"
  local min_flag="$3"

  local sdk_path
  sdk_path="$(xcrun --sdk "${sdk_name}" --show-sdk-path)"
  local cc
  cc="$(xcrun --sdk "${sdk_name}" --find clang)"
  local ffi_inc="${OUT_BASE}/${rust_target}/libffi/include"
  local jni_inc="${OUT_BASE}/${rust_target}/include"
  local out_lib="${OUT_BASE}/${rust_target}/lib/libjnidispatch.a"
  local build_dir="/tmp/df-build-jnidispatch-${rust_target}"
  rm -rf "${build_dir}"
  mkdir -p "${build_dir}"

  local common_flags=(
    -arch arm64
    -isysroot "${sdk_path}"
    "${min_flag}"
    -O2 -fPIC
    -DNO_JAWT
    -D_REENTRANT
    -DHAVE_PROTECTION
    -DTARGET_RT_MAC_CFM=0
    '-DJNA_JNI_VERSION="6.1.2"'
    '-DCHECKSUM="dragonfly-ios-static"'
    -DJNI_OnLoad=JNI_OnLoad_jnidispatch
    -DJNI_OnUnload=JNI_OnUnload_jnidispatch
    -Wno-deprecated-declarations
    -Wno-implicit-function-declaration
    -I"${jni_inc}"
    -I"${jni_inc}/ios"
    -I"${ffi_inc}"
    -I"${GEN_HDR_DIR}"
    -I"${SRC_DIR}"
  )

  "${cc}" "${common_flags[@]}" -c "${SRC_DIR}/dispatch.c" -o "${build_dir}/dispatch.o"
  "${cc}" "${common_flags[@]}" -c "${SRC_DIR}/callback.c" -o "${build_dir}/callback.o"
  rm -f "${out_lib}"
  xcrun --sdk "${sdk_name}" ar rcs "${out_lib}" "${build_dir}/dispatch.o" "${build_dir}/callback.o"
  echo "OK: ${out_lib} ($(du -h "${out_lib}" | awk '{print $1}'))"
}

build_target "aarch64-apple-ios" "iphoneos" "-miphoneos-version-min=15.0"
build_target "aarch64-apple-ios-sim" "iphonesimulator" "-mios-simulator-version-min=15.0"
