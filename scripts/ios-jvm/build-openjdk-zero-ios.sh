#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
SRC_DIR="${IOS_JVM_SRC_DIR:-/Volumes/HarmonySSD/DevWorkspace/Toolchains/ios-jvm-src}/openjdk-mobile"
OUT_BASE="${ROOT_DIR}/third_party/ios-jvm"
BOOT_JDK="${BOOT_JDK:-/opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home}"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"

if [ ! -d "${SRC_DIR}" ]; then
  echo "ERROR: openjdk-mobile source not found at ${SRC_DIR}" >&2
  exit 1
fi

MACOS_SDK="$(xcrun --sdk macosx --show-sdk-path)"
NCPU="$(sysctl -n hw.ncpu)"

# Ensure OpenJDK Mobile's os_bsd.cpp honors JAVA_HOME on iOS static builds (and strips
# the extra /lib suffix) so os::set_boot_path finds `<jre_home>/lib/modules`.
python3 - "${SRC_DIR}/src/hotspot/os/bsd/os_bsd.cpp" <<'PY'
import sys
p = sys.argv[1]
txt = open(p, "r", encoding="utf-8").read()
needle = """#ifndef __IOS__
    if (pslash != nullptr) {
      pslash = strrchr(buf, '/');
      if (pslash != nullptr) {
        *pslash = '\\0';          // Get rid of /lib.
      }
    }
#endif"""
repl = """#ifdef __IOS__
    {
      const char *env_home = ::getenv("JAVA_HOME");
      if (env_home != nullptr && env_home[0] != '\\0') {
        os::snprintf_checked(buf, bufsize, "%s", env_home);
      } else if (is_vm_statically_linked()) {
        pslash = strrchr(buf, '/');
        if (pslash != nullptr) {
          *pslash = '\\0';        // Strip trailing /lib so set_boot_path finds <home>/lib/modules
        }
      }
    }
#else
    if (pslash != nullptr) {
      pslash = strrchr(buf, '/');
      if (pslash != nullptr) {
        *pslash = '\\0';          // Get rid of /lib.
      }
    }
#endif"""
if needle in txt:
    txt = txt.replace(needle, repl, 1)
    print("Patched os_bsd.cpp for iOS static JAVA_HOME boot path")

needle_wx = """bool os::pd_commit_memory(char* addr, size_t size, bool exec) {
  int prot = exec ? PROT_READ|PROT_WRITE|PROT_EXEC : PROT_READ|PROT_WRITE;"""
repl_wx = """bool os::pd_commit_memory(char* addr, size_t size, bool exec) {
#if defined(__IOS__) && defined(ZERO)
  exec = false;
#endif
  int prot = exec ? PROT_READ|PROT_WRITE|PROT_EXEC : PROT_READ|PROT_WRITE;"""
if needle_wx in txt:
    txt = txt.replace(needle_wx, repl_wx, 1)
    print("Patched os_bsd.cpp to disable PROT_EXEC commit on iOS Zero VM")

open(p, "w", encoding="utf-8").write(txt)
PY

build_ios_target() {
  local rust_target="$1"
  local sdk_name="$2"
  local min_flag="$3"
  local conf_name="ios-${rust_target}-zero-release"

  local sdk_path
  sdk_path="$(xcrun --sdk "${sdk_name}" --show-sdk-path)"
  local ffi_dir="${OUT_BASE}/${rust_target}/libffi"
  local out_lib_dir="${OUT_BASE}/${rust_target}/lib"

  if [ ! -f "${ffi_dir}/lib/libffi.a" ]; then
    echo "ERROR: Missing libffi for ${rust_target}; run build-libffi-ios.sh first" >&2
    exit 1
  fi

  local extra_flags="-arch arm64 ${min_flag} -Wno-implicit-function-declaration -Wno-unused-parameter"

  (
    cd "${SRC_DIR}"
    if [ ! -f "build/${conf_name}/spec.gmk" ]; then
      echo "=== Configuring OpenJDK Mobile Zero (${conf_name}, sdk=${sdk_name}) ==="
      bash configure \
        --with-conf-name="${conf_name}" \
        --openjdk-target=aarch64-macos-ios \
        --with-boot-jdk="${BOOT_JDK}" \
        --with-jvm-variants=zero \
        --enable-headless-only \
        --disable-jsound \
        --disable-warnings-as-errors \
        --with-debug-level=release \
        --with-native-debug-symbols=none \
        --with-libffi-include="${ffi_dir}/include" \
        --with-libffi-lib="${ffi_dir}/lib" \
        --with-cups-include="${MACOS_SDK}/usr/include" \
        --with-sysroot="${sdk_path}" \
        --with-extra-cflags="${extra_flags}" \
        --with-extra-cxxflags="${extra_flags}" \
        --with-extra-ldflags="-arch arm64 ${min_flag} -L${sdk_path}/usr/lib"
    fi

    echo "=== Building OpenJDK Mobile Zero static-libs-image (${conf_name}) ==="
    make CONF="${conf_name}" JOBS="${NCPU}" static-libs-image
  )

  local build_out="${SRC_DIR}/build/${conf_name}"
  mkdir -p "${out_lib_dir}" "${OUT_BASE}/${rust_target}/include"

  # Copy libjvm.a (Zero pure interpreter!) and ONLY the core headless static JDK native libs
  # needed by Dragonfly JavaHost (excludes AWT/Swing/Sound/Desktop bloat!)
  cp "${build_out}/images/static-libs/lib/zero/libjvm.a" "${out_lib_dir}/libjvm.a"
  for lib in \
    libjava.a libnet.a libnio.a libzip.a libjimage.a libverify.a \
    libfdlibm.a libsyslookup.a libextnet.a libosxsecurity.a \
    libprefs.a libmanagement.a libmanagement_ext.a; do
    if [ -f "${build_out}/images/static-libs/lib/${lib}" ]; then
      cp "${build_out}/images/static-libs/lib/${lib}" "${out_lib_dir}/${lib}"
    fi
  done

  # Copy JNI headers
  cp -R "${build_out}/jdk/include/"* "${OUT_BASE}/${rust_target}/include/"

  # OpenJDK Mobile defines MACOS_AARCH64 for ios-aarch64, referencing 4 W^X symbols from
  # os_bsd_aarch64.cpp that are omitted when building the pure-interpreter Zero variant
  # (Zero never allocates JIT/W^X pages). Emit a tiny no-op static shim archive for them.
  local shim_cpp="${build_out}/zero_wx_shim.cpp"
  local shim_o="${build_out}/zero_wx_shim.o"
  cat > "${shim_cpp}" <<'EOF'
enum WXMode {
  WXWrite = 0,
  WXExec = 1,
  WXArmedForWrite = 2,
};
WXMode DefaultWXWriteMode = WXWrite;
class os {
public:
  static __thread bool _jit_exec_enabled;
  static void thread_wx_enable_write_impl();
};
__thread bool os::_jit_exec_enabled = false;
void os::thread_wx_enable_write_impl() {}
EOF
  "$(xcrun --sdk "${sdk_name}" --find clang++)" \
    -arch arm64 ${min_flag} -isysroot "${sdk_path}" \
    -O2 -fno-rtti -fno-exceptions -c "${shim_cpp}" -o "${shim_o}"
  rm -f "${out_lib_dir}/libzero_wx_shim.a"
  ar rcs "${out_lib_dir}/libzero_wx_shim.a" "${shim_o}"

  echo "=== Done ${rust_target}: static libs ==="
  ls -lh "${out_lib_dir}"/*.a
}

build_host_jlink_and_jimage() {
  local ios_conf_dir="${SRC_DIR}/build/ios-aarch64-apple-ios-sim-zero-release"
  if [ ! -d "${ios_conf_dir}/jdk/modules/java.base" ]; then
    ios_conf_dir="${SRC_DIR}/build/ios-aarch64-apple-ios-zero-release"
  fi
  if [ ! -d "${ios_conf_dir}/jdk/modules/java.base" ]; then
    echo "ERROR: No built iOS exploded modules directory found" >&2
    exit 1
  fi

  local host_conf="macos-buildjdk"
  local host_jdk="${SRC_DIR}/build/${host_conf}/jdk"

  (
    cd "${SRC_DIR}"
    if [ ! -x "${host_jdk}/bin/jlink" ] || [ ! -x "${host_jdk}/bin/jmod" ]; then
      if [ ! -f "build/${host_conf}/spec.gmk" ]; then
        echo "=== Configuring native macOS host JDK 28 (for jmod/jlink) ==="
        bash configure \
          --with-conf-name="${host_conf}" \
          --with-boot-jdk="${BOOT_JDK}" \
          --with-jvm-variants=server \
          --disable-warnings-as-errors \
          --with-debug-level=release \
          --with-native-debug-symbols=none \
          METAL=/usr/bin/true \
          METALLIB=/usr/bin/true
      fi
      echo "=== Building native macOS host minimal jmod+jlink tools ==="
      make CONF="${host_conf}" JOBS="${NCPU}" hotspot java.base-libs java.base-copy java.base-gendata jdk.jlink-launchers java.base-java jdk.jlink-java jdk.internal.opt-java jdk.jdeps-java jdk.compiler-java java.compiler-java java.logging-java java.xml-java jdk.zipfs-java
    fi
  )

  local jmod_stage="${SRC_DIR}/build/ios-jmods-stage"
  local runtime_jre="${OUT_BASE}/runtime/jre"
  rm -rf "${jmod_stage}" "${runtime_jre}"
  mkdir -p "${jmod_stage}"

  local modules=(
    java.base
    java.logging
    java.management
    java.naming
    java.net.http
    java.prefs
    java.security.sasl
    java.sql
    java.transaction.xa
    java.xml
    jdk.charsets
    jdk.crypto.ec
    jdk.httpserver
    jdk.unsupported
  )

  echo "=== Packaging compact iOS .jmod archives (${#modules[@]} modules) ==="
  for m in "${modules[@]}"; do
    local mod_dir="${ios_conf_dir}/jdk/modules/${m}"
    if [ ! -d "${mod_dir}" ]; then
      echo "ERROR: Missing compiled module dir ${mod_dir}" >&2
      exit 1
    fi
    if [ "${m}" = "java.base" ]; then
      "${host_jdk}/bin/jmod" create \
        --class-path "${mod_dir}" \
        --target-platform "ios-aarch64" \
        "${jmod_stage}/${m}.jmod"
    else
      "${host_jdk}/bin/jmod" create \
        --class-path "${mod_dir}" \
        "${jmod_stage}/${m}.jmod"
    fi
  done

  local mod_csv
  mod_csv="$(IFS=,; echo "${modules[*]}")"
  echo "=== Running jlink to produce compact iOS modules jimage ==="
  "${host_jdk}/bin/jlink" \
    --module-path "${jmod_stage}" \
    --add-modules "${mod_csv}" \
    --strip-debug \
    --no-man-pages \
    --no-header-files \
    --compress=zip-6 \
    --output "${runtime_jre}"

  # Copy dereferenced conf/, lib/tzdb.dat, lib/security/, lib/jvm.cfg from the iOS build
  rm -rf "${runtime_jre}/bin" "${runtime_jre}/legal"
  mkdir -p "${runtime_jre}/conf" "${runtime_jre}/lib/security"
  cp -RL "${ios_conf_dir}/jdk/conf/"* "${runtime_jre}/conf/"
  cp -L "${ios_conf_dir}/jdk/lib/tzdb.dat" "${runtime_jre}/lib/tzdb.dat"
  cp -L "${ios_conf_dir}/jdk/lib/jvm.cfg" "${runtime_jre}/lib/jvm.cfg"
  cp -RL "${ios_conf_dir}/jdk/lib/security/"* "${runtime_jre}/lib/security/"

  echo "=== Compact iOS JRE runtime ready ==="
  du -sh "${runtime_jre}" "${runtime_jre}/lib/modules"
}

TARGET_FILTER="${1:-all}"
if [ "${TARGET_FILTER}" = "all" ] || [ "${TARGET_FILTER}" = "sim" ]; then
  build_ios_target "aarch64-apple-ios-sim" "iphonesimulator" "-mios-simulator-version-min=15.0"
fi
if [ "${TARGET_FILTER}" = "all" ] || [ "${TARGET_FILTER}" = "ios" ]; then
  build_ios_target "aarch64-apple-ios" "iphoneos" "-miphoneos-version-min=15.0"
fi
if [ "${TARGET_FILTER}" = "all" ] || [ "${TARGET_FILTER}" = "jimage" ]; then
  build_host_jlink_and_jimage
fi
