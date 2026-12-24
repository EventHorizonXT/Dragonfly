//! Build script for `core-spider`.
//!
//! When targeting iOS (`aarch64-apple-ios` or `aarch64-apple-ios-sim`) and the prebuilt
//! OpenJDK Mobile Zero VM + libffi + Unicorn TCI static libraries are present under
//! `third_party/ios-jvm/<target>/`, this script automatically emits `ios_embedded_jvm`
//! and links every required static archive directly into the iOS executable (zero JIT,
//! zero W^X, zero child processes).

use std::collections::BTreeSet;
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ios_embedded_jvm)");
    println!("cargo:rerun-if-env-changed=DRAGONFLY_IOS_JVM_DIR");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "ios" {
        return;
    }

    let target = env::var("TARGET").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let default_dir = manifest_dir.join("../../third_party/ios-jvm").join(&target);
    let jvm_dir = env::var("DRAGONFLY_IOS_JVM_DIR")
        .map(PathBuf::from)
        .unwrap_or(default_dir);

    let lib_dir = jvm_dir.join("lib");
    let libjvm = lib_dir.join("libjvm.a");
    if !libjvm.is_file() {
        return;
    }

    println!("cargo:rustc-cfg=ios_embedded_jvm");
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rerun-if-changed={}", lib_dir.display());

    // Link libjvm.a + all static OpenJDK JNI native libs + libunicorn_java.a using +whole-archive
    // so `JNI_OnLoad_*` and `Java_*` symbols stay exported for OpenJDK's JEP 178 static lookup!
    let whole_archive_libs = [
        "jvm",
        "java",
        "net",
        "nio",
        "zip",
        "jimage",
        "verify",
        "extnet",
        "osxsecurity",
        "syslookup",
        "prefs",
        "management",
        "management_ext",
        "jnidispatch",
        "keystone",
        "unicorn_java",
    ];
    println!("cargo:rustc-link-lib=static:+whole-archive=jvm");
    if let Ok(entries) = std::fs::read_dir(&lib_dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let fname = e.file_name().to_string_lossy().to_string();
                if fname.starts_with("lib") && fname.ends_with(".a") && fname != "libjvm.a" {
                    Some(fname[3..fname.len() - 2].to_string())
                } else {
                    None
                }
            })
            .collect();
        names.sort();
        for lib in names {
            if whole_archive_libs.contains(&lib.as_str()) {
                println!("cargo:rustc-link-lib=static:+whole-archive={lib}");
            } else {
                println!("cargo:rustc-link-lib=static={lib}");
            }
        }
    }
    println!("cargo:rustc-link-arg=-Wl,-export_dynamic");

    // Generate `OUT_DIR/ios_jni_anchors.rs` holding a `#[used]` reference to every exported
    // JNI / JIMAGE / ZIP / JNU / JDK / VerifyClass / Keystone symbol in our static archives.
    // This guarantees Apple ld64 `-dead_strip` (used in release `.ipa` builds) NEVER strips
    // dynamically-looked-up `dlsym(RTLD_DEFAULT, ...)` entrypoints!
    let mut exported_syms = BTreeSet::new();
    let keep_prefixes = [
        "Java_",
        "JNI_OnLoad_",
        "JNI_OnUnload_",
        "JIMAGE_",
        "ZIP_",
        "JNU_",
        "JDK_",
        "JVM_",
        "ks_",
    ];
    let keep_exact = [
        "GetStringPlatformChars",
        "VerifyClassForMajorVersion",
        "VerifyClass",
    ];
    if let Ok(entries) = std::fs::read_dir(&lib_dir) {
        let mut archives: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("a"))
            .collect();
        archives.sort();
        for archive in archives {
            if let Ok(out) = Command::new("nm").args(["-gU"]).arg(&archive).output() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    let mut parts = line.split_whitespace();
                    let _addr = parts.next();
                    let kind = parts.next().unwrap_or("");
                    let raw_sym = parts.next().unwrap_or("");
                    if kind != "T" || !raw_sym.starts_with('_') {
                        continue;
                    }
                    let sym = &raw_sym[1..];
                    // Only valid C identifiers (skip C++ mangled symbols)
                    if !sym.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                        continue;
                    }
                    if keep_prefixes.iter().any(|p| sym.starts_with(p)) || keep_exact.contains(&sym)
                    {
                        exported_syms.insert(sym.to_string());
                    }
                }
            }
        }
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut code = String::from("unsafe extern \"C\" {\n");
    for sym in &exported_syms {
        code.push_str(&format!("    fn {sym}();\n"));
    }
    code.push_str("}\n\n#[used]\nstatic IOS_JNI_EXPORTS_KEEPALIVE: [AnchorPtr; ");
    code.push_str(&exported_syms.len().to_string());
    code.push_str("] = [\n");
    for sym in &exported_syms {
        code.push_str(&format!("    AnchorPtr({sym} as *const c_void),\n"));
    }
    code.push_str("];\n");
    std::fs::write(out_dir.join("ios_jni_anchors.rs"), code)
        .expect("write OUT_DIR/ios_jni_anchors.rs");

    // Standard Apple iOS frameworks & C++ runtime needed by OpenJDK Mobile Zero & Unicorn TCI
    println!("cargo:rustc-link-lib=c++");
    println!("cargo:rustc-link-lib=z");
    println!("cargo:rustc-link-lib=iconv");
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=Security");
}
