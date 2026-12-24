package keystone.natives;

import com.sun.jna.Native;
import com.sun.jna.NativeLibrary;
import com.sun.jna.Pointer;
import com.sun.jna.ptr.IntByReference;
import com.sun.jna.ptr.PointerByReference;
import java.io.File;
import java.io.IOException;
import java.util.HashMap;
import java.util.Map;
import keystone.KeystoneArchitecture;
import keystone.KeystoneError;
import keystone.KeystoneMode;
import keystone.KeystoneOptionType;
import keystone.SymbolResolverCallback;
import keystone.jna.KeystoneTypeMapper;

/**
 * Shadows keystone-java's DirectMappingKeystoneNative so iOS static builds
 * (`-Ddragonfly.ios.static=true`) bind directly to statically linked `libkeystone.a`
 * symbols via `NativeLibrary.getProcess(options)` (zero .dylib extraction on iOS),
 * while Desktop platforms keep upstream resource-path extraction intact.
 */
public final class DirectMappingKeystoneNative {
    private DirectMappingKeystoneNative() {}

    public static native boolean ks_arch_supported(KeystoneArchitecture arch);

    public static native int ks_asm(
            Pointer ks,
            String assembly,
            long address,
            PointerByReference encoding,
            IntByReference encodingSize,
            IntByReference statementCount);

    public static native KeystoneError ks_close(Pointer ks);

    public static native KeystoneError ks_errno(Pointer ks);

    public static native void ks_free(Pointer p);

    public static native KeystoneError ks_open(
            KeystoneArchitecture arch, KeystoneMode mode, PointerByReference ks);

    public static native KeystoneError ks_option(
            Pointer ks, KeystoneOptionType type, int value);

    public static native KeystoneError ks_option(
            Pointer ks, KeystoneOptionType type, SymbolResolverCallback value);

    public static native String ks_strerror(KeystoneError error);

    public static native int ks_version(IntByReference major, IntByReference minor);

    static {
        Map<String, Object> options = new HashMap<>();
        options.put("type-mapper", new KeystoneTypeMapper());
        if (Boolean.getBoolean("dragonfly.ios.static")) {
            Native.register(NativeLibrary.getProcess(options));
        } else {
            try {
                File embedded = Native.extractFromResourcePath(
                        "keystone", DirectMappingKeystoneNative.class.getClassLoader());
                Native.register(NativeLibrary.getInstance(embedded.getAbsolutePath(), options));
            } catch (IOException e) {
                throw new IllegalStateException("load keystone library failed.", e);
            }
        }
    }
}
