#!/usr/bin/env bash
set -euo pipefail

# Packages Dragonfly's 6 streamlined, zero-setup ("点击即用") cross-platform installable bundles:
#   1. Dragonfly-${VER}-ios-universal.ipa        (iPhone + iPad, statically linked OpenJDK Zero + Unicorn TCI + Keystone + JNA + compact jimage + lean JavaHost JAR)
#   2. Dragonfly-${VER}-macos-arm64.dmg          (Apple Silicon macOS, bundled compact Zulu 21 jlink JRE + JavaHost JAR)
#   3. Dragonfly-Portable-${VER}-windows-x64.zip (Windows x64 portable, bundled Adoptium Temurin 21 JRE + JavaHost JAR)
#   4. Dragonfly-Setup-${VER}-windows-x64.exe    (Windows x64 NSIS LZMA installer, bundled Adoptium Temurin 21 JRE + JavaHost JAR)
#   5. Dragonfly-Mobile-${VER}-android.apk       (Android Phone + Tablet API 21+, arm64-v8a + armeabi-v7a)
#   6. Dragonfly-TV-${VER}-android-universal.apk (Android TV 4.4-15 API 19+, arm64-v8a + armeabi-v7a)

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VER="${1:-v26.12.25}"
VER_CODE="${2:-2612251}"
TARGET="${3:-all}"
OUT_DIR="${OUT_DIR:-${REPO_ROOT}/dist/native-jar}"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"

JAVAHOST_FAT_JAR="${REPO_ROOT}/runtime/java-host/build/libs/dragonfly-javahost.jar"
IOS_RUNTIME_DIR="${REPO_ROOT}/third_party/ios-jvm/runtime"
MAC_JRE_DIR="${REPO_ROOT}/third_party/desktop-jre/macos-arm64/jre"
WIN_JRE_DIR="${REPO_ROOT}/third_party/desktop-jre/windows-x64/jre"

mkdir -p "${OUT_DIR}"

if [ ! -f "${JAVAHOST_FAT_JAR}" ]; then
  echo "ERROR: Missing ${JAVAHOST_FAT_JAR}; run gradle fatJar first." >&2
  exit 1
fi

package_ios() {
  echo "=== [1/4] Packaging iOS / iPadOS universal IPA (in-process OpenJDK Zero + Unicorn TCI) ==="
  if [ ! -f "${IOS_RUNTIME_DIR}/jre/lib/modules" ]; then
    echo "ERROR: Missing ${IOS_RUNTIME_DIR}/jre/lib/modules" >&2
    exit 1
  fi

  # Produce lean iOS JavaHost JAR (strips unused desktop .dylib/.dll/.so native binaries)
  python3 - "${JAVAHOST_FAT_JAR}" "${IOS_RUNTIME_DIR}/dragonfly-javahost.jar" <<'PY'
import zipfile, sys, os
src, dst = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(src, "r") as zin, zipfile.ZipFile(dst, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zout:
    for info in zin.infolist():
        name = info.filename
        low = name.lower()
        if (
            name.startswith("natives/")
            or (name.startswith("com/sun/jna/") and low.endswith((".dylib", ".jnilib", ".dll", ".so", ".a")))
            or (name.startswith(("darwin", "win32-", "linux-", "freebsd-", "openbsd-", "sunos-", "aix-"))
                and low.endswith((".dylib", ".jnilib", ".dll", ".so")))
        ):
            continue
        zout.writestr(info, zin.read(name))
print(f"Prepared iOS lean JAR: {os.path.getsize(dst)/1048576:.1f} MB")
PY

  local stage="/tmp/df-stage-ios"
  rm -rf "${stage}"
  mkdir -p "${stage}/out" "${stage}/ipa/Payload"

  nsh package --target ios -o "${stage}/out" "${REPO_ROOT}/apps/nsh-app"
  cp -R "${stage}/out/Dragonfly.app" "${stage}/ipa/Payload/Dragonfly.app"

  local app="${stage}/ipa/Payload/Dragonfly.app"
  local bin="${app}/Dragonfly"

  # Verify ZERO non-system dynamic libraries and ALL critical exported JNI + Keystone symbols
  echo "--- Verifying iOS Mach-O dynamic dependencies & LC_DYLD_EXPORTS_TRIE ---"
  otool -L "${bin}"
  local non_sys
  non_sys="$(otool -L "${bin}" | tail -n +2 | grep -vE '^\s*(/System/Library/|/usr/lib/)' || true)"
  if [ -n "${non_sys}" ]; then
    echo "ERROR: Unexpected non-system dylib dependency in iOS binary: ${non_sys}" >&2
    exit 1
  fi
  local java_exports jni_onload_exports ks_exports
  java_exports="$(dyld_info -exports "${bin}" | grep -c '_Java_' || true)"
  jni_onload_exports="$(dyld_info -exports "${bin}" | grep -c '_JNI_OnLoad_' || true)"
  ks_exports="$(dyld_info -exports "${bin}" | grep -c '_ks_' || true)"
  echo "Exports verified: Java_*=${java_exports}, JNI_OnLoad_*=${jni_onload_exports}, ks_*=${ks_exports}"
  if [ "${java_exports}" -lt 600 ] || [ "${jni_onload_exports}" -lt 12 ] || [ "${ks_exports}" -lt 8 ]; then
    echo "ERROR: Dead-stripping removed required JNI/Keystone exports!" >&2
    exit 1
  fi

  # Embed compact iOS Zero VM runtime (`nsh/runtime/{dragonfly-javahost.jar, jre/}`)
  mkdir -p "${app}/nsh/runtime"
  cp "${IOS_RUNTIME_DIR}/dragonfly-javahost.jar" "${app}/nsh/runtime/dragonfly-javahost.jar"
  cp -R "${IOS_RUNTIME_DIR}/jre" "${app}/nsh/runtime/jre"

  # Ensure ATS allows HTTP TVBox sources & localhost 127.0.0.1:9978 proxy + binary plist format
  python3 - "${app}/Info.plist" <<'PY'
import plistlib, sys
p = sys.argv[1]
with open(p, "rb") as f:
    d = plistlib.load(f)
d["NSAppTransportSecurity"] = {
    "NSAllowsArbitraryLoads": True,
    "NSAllowsLocalNetworking": True,
}
d["UIDeviceFamily"] = [1, 2]
with open(p, "wb") as f:
    plistlib.dump(d, f, fmt=plistlib.FMT_BINARY)
PY
  plutil -lint "${app}/Info.plist"

  # Pack IPA with standard macOS zip, storing already-compressed media/jar files (`-n`)
  # so zero entries ever have csize > usize (SideStore/LiveContainer/TrollStore safe)
  local ipa_out="${OUT_DIR}/Dragonfly-${VER}-ios-universal.ipa"
  rm -f "${ipa_out}"
  (cd "${stage}/ipa" && /usr/bin/zip -r -y -q -n .png:.jpg:.jpeg:.gif:.webp:.jar:.car:.zip "${ipa_out}" Payload)

  # Strict archive verification (SideStore / LiveContainer / TrollStore check)
  unzip -tq "${ipa_out}"
  bsdtar -tf "${ipa_out}" >/dev/null
  python3 - "${ipa_out}" <<'PY'
import zipfile, sys
p = sys.argv[1]
with zipfile.ZipFile(p) as z:
    bad = [i.filename for i in z.infolist() if i.compress_size > i.file_size]
    assert not bad, f"Entries with csize > usize: {bad[:5]}"
    plist = z.read("Payload/Dragonfly.app/Info.plist")
    assert plist.startswith(b"bplist00"), "Info.plist is not binary plist"
    assert "Payload/Dragonfly.app/nsh/runtime/dragonfly-javahost.jar" in z.namelist()
    assert "Payload/Dragonfly.app/nsh/runtime/jre/lib/modules" in z.namelist()
    print(f"IPA audit PASS: {len(z.infolist())} entries, binary Info.plist, 0 bad zip entries")
PY
  ls -lh "${ipa_out}"
}

package_macos() {
  echo "=== [2/4] Packaging macOS arm64 DMG (bundled 39MB Zulu 21 jlink JRE + JavaHost) ==="
  if [ ! -x "${MAC_JRE_DIR}/bin/java" ]; then
    echo "ERROR: Missing macOS jlink JRE at ${MAC_JRE_DIR}" >&2
    exit 1
  fi

  local stage="/tmp/df-stage-macos"
  rm -rf "${stage}"
  mkdir -p "${stage}/out" "${stage}/dmg"

  nsh package --target macos --arch arm64 --sign - -o "${stage}/out" "${REPO_ROOT}/apps/nsh-app"
  cp -R "${stage}/out/Dragonfly.app" "${stage}/dmg/Dragonfly.app"

  local rt="${stage}/dmg/Dragonfly.app/Contents/Resources/runtime"
  mkdir -p "${rt}"
  cp "${JAVAHOST_FAT_JAR}" "${rt}/dragonfly-javahost.jar"
  cp -R "${MAC_JRE_DIR}" "${rt}/jre"

  # Re-sign embedded JRE Mach-O binaries + app bundle ad-hoc so macOS executes cleanly
  find "${rt}/jre" -type f \( -name "*.dylib" -o -perm +111 \) -exec codesign --force --sign - {} \; 2>/dev/null || true
  codesign --force --sign - "${stage}/dmg/Dragonfly.app"

  ln -s /Applications "${stage}/dmg/Applications"
  local dmg_out="${OUT_DIR}/Dragonfly-${VER}-macos-arm64.dmg"
  rm -f "${dmg_out}"
  hdiutil create -volname "Dragonfly" -srcfolder "${stage}/dmg" -ov -format UDZO "${dmg_out}"
  ls -lh "${dmg_out}"
}

package_windows() {
  echo "=== [3/4] Packaging Windows x64 Portable ZIP + NSIS Setup EXE (bundled Temurin 21 JRE + JavaHost) ==="
  if [ ! -f "${WIN_JRE_DIR}/bin/java.exe" ]; then
    echo "ERROR: Missing Windows Temurin 21 JRE at ${WIN_JRE_DIR}" >&2
    exit 1
  fi

  local stage="/tmp/df-stage-windows"
  rm -rf "${stage}"
  mkdir -p "${stage}/out" "${stage}/pkg/Dragonfly"

  nsh package --target windows -o "${stage}/out" "${REPO_ROOT}/apps/nsh-app"
  local src_win_dir="${stage}/out/Dragonfly"
  if [ ! -d "${src_win_dir}" ]; then
    src_win_dir="$(find "${stage}/out" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
  fi
  cp -R "${src_win_dir}/"* "${stage}/pkg/Dragonfly/"

  local rt="${stage}/pkg/Dragonfly/runtime"
  mkdir -p "${rt}"
  cp "${JAVAHOST_FAT_JAR}" "${rt}/dragonfly-javahost.jar"
  cp -R "${WIN_JRE_DIR}" "${rt}/jre"

  local zip_out="${OUT_DIR}/Dragonfly-Portable-${VER}-windows-x64.zip"
  rm -f "${zip_out}"
  (cd "${stage}/pkg" && /usr/bin/zip -r -q "${zip_out}" Dragonfly)
  unzip -tq "${zip_out}"

  local exe_out="${OUT_DIR}/Dragonfly-Setup-${VER}-windows-x64.exe"
  rm -f "${exe_out}"
  cat > "${stage}/installer.nsi" <<EOF
Unicode True
!include "MUI2.nsh"
Name "Dragonfly ${VER}"
OutFile "${exe_out}"
InstallDir "\$LOCALAPPDATA\\Dragonfly"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "\$INSTDIR\\Dragonfly.exe"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"
Section "Install"
  SetOutPath "\$INSTDIR"
  File /r "${stage}/pkg/Dragonfly\\*.*"
  CreateDirectory "\$SMPROGRAMS\\Dragonfly"
  CreateShortcut "\$SMPROGRAMS\\Dragonfly\\Dragonfly.lnk" "\$INSTDIR\\Dragonfly.exe" "" "\$INSTDIR\\nsh\\icon.ico"
  CreateShortcut "\$DESKTOP\\Dragonfly.lnk" "\$INSTDIR\\Dragonfly.exe" "" "\$INSTDIR\\nsh\\icon.ico"
  WriteUninstaller "\$INSTDIR\\Uninstall.exe"
SectionEnd
Section "Uninstall"
  Delete "\$DESKTOP\\Dragonfly.lnk"
  RMDir /r "\$SMPROGRAMS\\Dragonfly"
  RMDir /r "\$INSTDIR"
SectionEnd
EOF
  makensis -V2 "${stage}/installer.nsi"
  ls -lh "${zip_out}" "${exe_out}"
}

package_android() {
  echo "=== [4/4] Packaging Android Mobile/Tablet & Universal TV APKs ==="
  bash "${REPO_ROOT}/scripts/package-android-variants.sh" "${VER}" "${VER_CODE}"
  cp "${REPO_ROOT}/dist/Dragonfly-Mobile-${VER}-android.apk" "${OUT_DIR}/"
  cp "${REPO_ROOT}/dist/Dragonfly-TV-${VER}-android-universal.apk" "${OUT_DIR}/"
  ls -lh "${OUT_DIR}/Dragonfly-Mobile-${VER}-android.apk" "${OUT_DIR}/Dragonfly-TV-${VER}-android-universal.apk"
}

case "${TARGET}" in
  ios) package_ios ;;
  macos) package_macos ;;
  windows) package_windows ;;
  android) package_android ;;
  all)
    package_ios
    package_macos
    package_windows
    package_android
    ;;
  *)
    echo "Usage: $0 [ver] [ver_code] [all|ios|macos|windows|android]" >&2
    exit 1
    ;;
esac

echo "=== SHA-256 Checksums ==="
(cd "${OUT_DIR}" && shasum -a 256 Dragonfly-* | tee SHA256SUMS.txt)
