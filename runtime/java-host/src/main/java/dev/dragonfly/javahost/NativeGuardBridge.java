package dev.dragonfly.javahost;

import com.github.unidbg.AndroidEmulator;
import com.github.unidbg.linux.android.AndroidEmulatorBuilder;
import com.github.unidbg.linux.android.AndroidResolver;
import com.github.unidbg.linux.android.dvm.AbstractJni;
import com.github.unidbg.linux.android.dvm.BaseVM;
import com.github.unidbg.linux.android.dvm.DalvikModule;
import com.github.unidbg.linux.android.dvm.DvmClass;
import com.github.unidbg.linux.android.dvm.DvmClassFactory;
import com.github.unidbg.linux.android.dvm.DvmMethod;
import com.github.unidbg.linux.android.dvm.DvmObject;
import com.github.unidbg.linux.android.dvm.StringObject;
import com.github.unidbg.linux.android.dvm.VM;
import com.github.unidbg.linux.android.dvm.VaList;
import com.github.unidbg.linux.android.dvm.VarArg;
import com.github.unidbg.linux.android.dvm.array.ArrayObject;
import com.github.unidbg.linux.android.dvm.array.ByteArray;
import com.github.unidbg.linux.android.dvm.array.IntArray;
import com.github.unidbg.linux.android.dvm.wrapper.DvmBoolean;
import com.github.unidbg.linux.android.dvm.wrapper.DvmInteger;
import com.github.unidbg.linux.android.dvm.wrapper.DvmLong;
import com.github.unidbg.memory.Memory;
import com.github.unidbg.virtualmodule.android.AndroidModule;
import com.github.unidbg.virtualmodule.android.JniGraphics;
import com.github.unidbg.virtualmodule.android.SystemProperties;

import org.objectweb.asm.Type;

import java.io.File;
import java.io.FileInputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Emulates Android ARM64 / ARM32 native `.so` libraries (`FishGuard`, `ftyguard`, etc.)
 * embedded inside TVBox / FongMi / YingshiCang spider JARs using `unidbg` + `Unicorn`!
 *
 * Works across macOS, Windows, AND iOS/iPadOS (where Unicorn runs with QEMU's TCI pure
 * bytecode interpreter and 32MB TB cap — ZERO JIT, ZERO Android ELF dlopen!).
 */
public final class NativeGuardBridge {
    private static final Map<String, OnDemandDexClassLoader> LOADERS = new ConcurrentHashMap<>();
    private static final Map<String, GuardSession> SESSIONS = new ConcurrentHashMap<>();
    private static final Map<String, String> ARCHIVE_ALIASES = new ConcurrentHashMap<>();

    private NativeGuardBridge() {}

    public static void registerClassLoader(String archiveSha, OnDemandDexClassLoader loader) {
        if (archiveSha != null && loader != null) {
            LOADERS.put(archiveSha, loader);
        }
    }

    /** Aliases an inner DEX ClassLoader SHA to its parent archive's GuardSession so inner DEX native methods resolve. */
    public static void aliasArchive(String childSha, String parentSha) {
        if (childSha != null && parentSha != null && !childSha.equals(parentSha)) {
            ARCHIVE_ALIASES.put(childSha, resolveCanonicalArchive(parentSha));
        }
    }

    private static String resolveCanonicalArchive(String archiveSha) {
        String cur = archiveSha;
        for (int hops = 0; hops < 8 && cur != null; hops++) {
            String next = ARCHIVE_ALIASES.get(cur);
            if (next == null || next.equals(cur)) break;
            cur = next;
        }
        return cur;
    }

    public static void releaseArchive(String archiveSha) {
        if (archiveSha == null) return;
        LOADERS.remove(archiveSha);
        // Also release any child inner-DEX sessions parented to this archive
        java.util.List<String> children = new java.util.ArrayList<>();
        for (Map.Entry<String, String> e : ARCHIVE_ALIASES.entrySet()) {
            if (archiveSha.equals(e.getValue())) {
                children.add(e.getKey());
            }
        }
        for (String childSha : children) {
            ARCHIVE_ALIASES.remove(childSha);
            LOADERS.remove(childSha);
            GuardSession childSession = SESSIONS.remove(childSha);
            if (childSession != null) {
                childSession.close();
            }
        }
        ARCHIVE_ALIASES.remove(archiveSha);
        GuardSession session = SESSIONS.remove(archiveSha);
        if (session != null) {
            session.close();
        }
    }

    /** Called by ASM-rewritten `System.load(path)` inside spider DEX classes. */
    public static void systemLoad(String path, String archiveSha) {
        loadNativeForArchive(archiveSha, path);
    }

    /** Called by ASM-rewritten `System.loadLibrary(libName)` inside spider DEX classes. */
    public static void systemLoadLibrary(String libName, String archiveSha) {
        loadNativeForArchive(archiveSha, libName);
    }

    /** Called by ASM-rewritten `Runtime.getRuntime().load(path)`. */
    public static void runtimeLoad(Runtime ignored, String path, String archiveSha) {
        loadNativeForArchive(archiveSha, path);
    }

    /** Called by ASM-rewritten `Runtime.getRuntime().loadLibrary(libName)`. */
    public static void runtimeLoadLibrary(Runtime ignored, String libName, String archiveSha) {
        loadNativeForArchive(archiveSha, libName);
    }

    private static void loadNativeForArchive(String archiveSha, String libNameOrPath) {
        // Each inner DEX that explicitly calls System.load(...) for its own .so gets its own
        // GuardSession so JNI upcalls from an active outer emulator never re-enter a running Unicorn!
        OnDemandDexClassLoader loader = LOADERS.get(archiveSha);
        String canonicalSha = resolveCanonicalArchive(archiveSha);
        OnDemandDexClassLoader parentLoader = canonicalSha != null ? LOADERS.get(canonicalSha) : null;
        if (loader == null) loader = parentLoader;
        if (loader == null) return;
        File soFile = loader.findNativeLib(libNameOrPath);
        if ((soFile == null || !soFile.isFile()) && parentLoader != null && parentLoader != loader) {
            soFile = parentLoader.findNativeLib(libNameOrPath);
        }
        if (soFile == null || !soFile.isFile()) {
            // Some spiders extract a .so into filesDir/cacheDir dynamically before calling System.load
            File direct = new File(libNameOrPath != null ? libNameOrPath : "");
            if (direct.isFile()) soFile = direct;
        }
        if (soFile == null || !soFile.isFile()) {
            System.err.println("[NativeGuardBridge] Native library not found in archive: " + libNameOrPath);
            return;
        }
        try {
            boolean is64Bit = isElf64(soFile);
            GuardSession existing = SESSIONS.get(archiveSha);
            if (existing != null && existing.is64Bit != is64Bit) {
                // Skip mismatched-bitness duplicate (e.g. ftyguard_v7.so when arm64 session is active)
                return;
            }
            OnDemandDexClassLoader sessionLoader = loader;
            GuardSession session = SESSIONS.computeIfAbsent(archiveSha,
                    sha -> new GuardSession(sessionLoader, is64Bit));
            session.loadLibrary(soFile);
        } catch (Throwable t) {
            System.err.println("[NativeGuardBridge] Failed to emulate .so " + soFile.getName() + ": " + t);
            t.printStackTrace(System.err);
        }
    }

    /**
     * Called by ASM-rewritten `ACC_NATIVE` methods on any converted spider DEX class!
     * Routes directly into the archive's `unidbg` DalvikVM registered JNI function.
     */
    public static Object invokeNative(
            String archiveSha,
            String internalClassName,
            String methodName,
            String descriptor,
            Object receiver,
            Object[] args) {
        GuardSession session = SESSIONS.get(archiveSha);
        if (session == null) {
            // Prefer 64-bit .so first when lazily initializing this loader's bundled guard libraries
            OnDemandDexClassLoader loader = LOADERS.get(archiveSha);
            if (loader != null && !loader.getExtractedNativeLibs().isEmpty()) {
                for (File f : loader.getExtractedNativeLibs().values()) {
                    if (isElf64(f)) {
                        loadNativeForArchive(archiveSha, f.getAbsolutePath());
                    }
                }
                if (!SESSIONS.containsKey(archiveSha)) {
                    for (File f : loader.getExtractedNativeLibs().values()) {
                        loadNativeForArchive(archiveSha, f.getAbsolutePath());
                    }
                }
                session = SESSIONS.get(archiveSha);
            }
        }
        if (session == null) {
            // Fall back to parent archive's GuardSession when an inner DEX calls JNI methods registered by the outer .so
            String canonicalSha = resolveCanonicalArchive(archiveSha);
            if (canonicalSha != null && !canonicalSha.equals(archiveSha)) {
                session = SESSIONS.get(canonicalSha);
            }
        }
        if (session == null) {
            throw new UnsatisfiedLinkError("No emulated native guard loaded for "
                    + internalClassName + "." + methodName + descriptor);
        }
        return session.invoke(internalClassName, methodName, descriptor, receiver, args);
    }

    private static boolean isElf64(File soFile) {
        try (FileInputStream fis = new FileInputStream(soFile)) {
            byte[] hdr = new byte[5];
            if (fis.read(hdr) == 5 && hdr[0] == 0x7F && hdr[1] == 'E' && hdr[2] == 'L' && hdr[3] == 'F') {
                return hdr[4] == 2; // ELFCLASS64
            }
        } catch (Throwable ignored) {
        }
        return true;
    }

    /** Holds one serialized unidbg AndroidEmulator + DalvikVM per spider archive. */
    private static final class GuardSession {
        final boolean is64Bit;
        private final OnDemandDexClassLoader classLoader;
        private final java.util.List<ClassLoader> childLoaders = new java.util.concurrent.CopyOnWriteArrayList<>();
        private final AndroidEmulator emulator;
        private final VM vm;
        private final Set<String> loadedLibs = ConcurrentHashMap.newKeySet();

        GuardSession(OnDemandDexClassLoader classLoader, boolean is64Bit) {
            this.is64Bit = is64Bit;
            this.classLoader = classLoader;
            boolean verbose = Boolean.getBoolean("dragonfly.unidbg.verbose");
            this.emulator = (is64Bit ? AndroidEmulatorBuilder.for64Bit() : AndroidEmulatorBuilder.for32Bit())
                    .setProcessName("dev.dragonfly.app")
                    .build();
            Memory memory = emulator.getMemory();
            memory.setLibraryResolver(new AndroidResolver(23));
            File apkOrJar = classLoader.getArchiveFile();
            this.vm = (apkOrJar != null && apkOrJar.isFile())
                    ? emulator.createDalvikVM(apkOrJar)
                    : emulator.createDalvikVM();
            this.vm.setVerbose(verbose);
            this.vm.setDvmClassFactory(createHierarchyClassFactory(classLoader, childLoaders, verbose));
            this.vm.setJni(new ReflectiveHostJni(classLoader, childLoaders, verbose));
            new AndroidModule(emulator, vm).register(memory);
            try {
                new JniGraphics(emulator, vm).register(memory);
            } catch (Throwable ignored) {
                // Headless iOS compact jimage excludes java.desktop (BufferedImage); safe to skip
            }
            new SystemProperties(emulator, null).register(memory);
        }

        synchronized void loadLibrary(File soFile) {
            String key = soFile.getAbsolutePath();
            if (!loadedLibs.add(key)) return;
            DalvikModule dm = vm.loadLibrary(soFile, true);
            dm.callJNI_OnLoad(emulator);
        }

        synchronized Object invoke(
                String internalClass,
                String methodName,
                String descriptor,
                Object receiver,
                Object[] rawArgs) {
            DvmClass dvmClass = vm.resolveClass(internalClass);
            String sig = methodName + descriptor;
            Object[] dvmArgs = wrapArgs(rawArgs);
            Type retType = Type.getReturnType(descriptor);

            boolean isStatic = (receiver == null);
            DvmObject<?> selfObj = isStatic ? null : dvmClass.newObject(receiver);

            switch (retType.getSort()) {
                case Type.VOID -> {
                    if (isStatic) dvmClass.callStaticJniMethod(emulator, sig, dvmArgs);
                    else selfObj.callJniMethod(emulator, sig, dvmArgs);
                    return null;
                }
                case Type.BOOLEAN -> {
                    return isStatic
                            ? dvmClass.callStaticJniMethodBoolean(emulator, sig, dvmArgs)
                            : selfObj.callJniMethodBoolean(emulator, sig, dvmArgs);
                }
                case Type.CHAR -> {
                    int v = isStatic
                            ? dvmClass.callStaticJniMethodInt(emulator, sig, dvmArgs)
                            : selfObj.callJniMethodInt(emulator, sig, dvmArgs);
                    return (char) v;
                }
                case Type.BYTE, Type.SHORT, Type.INT -> {
                    return isStatic
                            ? dvmClass.callStaticJniMethodInt(emulator, sig, dvmArgs)
                            : selfObj.callJniMethodInt(emulator, sig, dvmArgs);
                }
                case Type.LONG -> {
                    return isStatic
                            ? dvmClass.callStaticJniMethodLong(emulator, sig, dvmArgs)
                            : selfObj.callJniMethodLong(emulator, sig, dvmArgs);
                }
                case Type.FLOAT -> {
                    if (is64Bit) {
                        if (isStatic) dvmClass.callStaticJniMethod(emulator, sig, dvmArgs);
                        else selfObj.callJniMethod(emulator, sig, dvmArgs);
                        Number d0 = emulator.getBackend().reg_read(unicorn.Arm64Const.UC_ARM64_REG_D0);
                        return Float.intBitsToFloat(d0 != null ? (int) d0.longValue() : 0);
                    } else {
                        int bits = isStatic
                                ? dvmClass.callStaticJniMethodInt(emulator, sig, dvmArgs)
                                : selfObj.callJniMethodInt(emulator, sig, dvmArgs);
                        return Float.intBitsToFloat(bits);
                    }
                }
                case Type.DOUBLE -> {
                    if (is64Bit) {
                        if (isStatic) dvmClass.callStaticJniMethod(emulator, sig, dvmArgs);
                        else selfObj.callJniMethod(emulator, sig, dvmArgs);
                        Number d0 = emulator.getBackend().reg_read(unicorn.Arm64Const.UC_ARM64_REG_D0);
                        return Double.longBitsToDouble(d0 != null ? d0.longValue() : 0L);
                    } else {
                        long bits = isStatic
                                ? dvmClass.callStaticJniMethodLong(emulator, sig, dvmArgs)
                                : selfObj.callJniMethodLong(emulator, sig, dvmArgs);
                        return Double.longBitsToDouble(bits);
                    }
                }
                default -> {
                    DvmObject<?> ret = isStatic
                            ? dvmClass.callStaticJniMethodObject(emulator, sig, dvmArgs)
                            : selfObj.callJniMethodObject(emulator, sig, dvmArgs);
                    return unwrapDvm(ret);
                }
            }
        }

        private Object[] wrapArgs(Object[] rawArgs) {
            if (rawArgs == null || rawArgs.length == 0) return new Object[0];
            Object[] out = new Object[rawArgs.length];
            for (int i = 0; i < rawArgs.length; i++) {
                out[i] = wrapSingle(rawArgs[i]);
            }
            return out;
        }

        private Object wrapSingle(Object arg) {
            if (arg == null) return null;
            if (arg instanceof Number || arg instanceof Boolean || arg instanceof Character) return arg;
            if (arg instanceof String s) return new StringObject(vm, s);
            if (arg instanceof byte[] b) return new ByteArray(vm, b);
            if (arg instanceof int[] ia) return new IntArray(vm, ia);
            if (arg instanceof String[] sa) return ArrayObject.newStringArray(vm, sa);
            if (arg instanceof DvmObject<?> d) return d;
            String internal = arg.getClass().getName().replace('.', '/');
            return vm.resolveClass(internal).newObject(arg);
        }

        private static Object unwrapDvm(DvmObject<?> obj) {
            if (obj == null) return null;
            Object val = obj.getValue();
            if (val instanceof DvmObject<?>[] arr) {
                Object[] res = new Object[arr.length];
                for (int i = 0; i < arr.length; i++) res[i] = unwrapDvm(arr[i]);
                return res;
            }
            return val;
        }

        synchronized void close() {
            try {
                emulator.close();
            } catch (Throwable ignored) {
            }
        }
    }

    private static final class HostDvmClass extends DvmClass {
        HostDvmClass(BaseVM vm, String className, DvmClass superClass, DvmClass[] interfaceClasses, Class<?> value) {
            super(vm, className, superClass, interfaceClasses, value);
        }
    }

    private static Class<?> resolveJavaClass(String dotName, boolean init, ClassLoader primary, java.util.List<ClassLoader> children) throws ClassNotFoundException {
        try {
            return Class.forName(dotName, init, primary);
        } catch (ClassNotFoundException firstErr) {
            for (ClassLoader child : children) {
                if (child == null) continue;
                try {
                    return Class.forName(dotName, init, child);
                } catch (Throwable ignored) {
                }
            }
            throw firstErr;
        }
    }

    private static DvmClassFactory createHierarchyClassFactory(ClassLoader classLoader, java.util.List<ClassLoader> childLoaders, boolean verbose) {
        final ThreadLocal<Set<String>> resolving = ThreadLocal.withInitial(java.util.HashSet::new);
        return (baseVm, name, superClass, interfaceClasses) -> {
            if (name == null || "java/lang/Object".equals(name) || name.startsWith("[")) {
                return null;
            }
            Set<String> active = resolving.get();
            if (!active.add(name)) {
                return null;
            }
            try {
                Class<?> realCls = null;
                try {
                    realCls = resolveJavaClass(name.replace('/', '.'), false, classLoader, childLoaders);
                } catch (Throwable ignored) {
                }
                DvmClass resolvedSuper = superClass;
                DvmClass[] resolvedIfaces = interfaceClasses;
                if (realCls != null) {
                    if (resolvedSuper == null) {
                        Class<?> sc = realCls.getSuperclass();
                        if (sc != null && !"java.lang.Object".equals(sc.getName())) {
                            resolvedSuper = baseVm.resolveClass(sc.getName().replace('.', '/'));
                        }
                    }
                    if (resolvedIfaces == null || resolvedIfaces.length == 0) {
                        Class<?>[] ifaces = realCls.getInterfaces();
                        if (ifaces.length > 0) {
                            resolvedIfaces = new DvmClass[ifaces.length];
                            for (int i = 0; i < ifaces.length; i++) {
                                resolvedIfaces[i] = baseVm.resolveClass(ifaces[i].getName().replace('.', '/'));
                            }
                        }
                    }
                }
                if (verbose) {
                    System.err.println("[DvmClass] " + name + " super=" + (resolvedSuper != null ? resolvedSuper.getClassName() : "Object")
                            + " ifaces=" + (resolvedIfaces != null ? resolvedIfaces.length : 0)
                            + " real=" + (realCls != null));
                }
                return new HostDvmClass(baseVm, name, resolvedSuper, resolvedIfaces, realCls);
            } finally {
                active.remove(name);
            }
        };
    }

    /**
     * Bridges JNI callbacks made FROM inside the emulated `.so` (e.g., `FindClass`, `CallObjectMethod`,
     * `GetStaticObjectField`, `NewObject`) directly back to our live host JVM + Android shims!
     */
    private static final class ReflectiveHostJni extends AbstractJni {
        private final ClassLoader classLoader;
        private final java.util.List<ClassLoader> childLoaders;
        private final boolean verbose;

        ReflectiveHostJni(ClassLoader classLoader, java.util.List<ClassLoader> childLoaders, boolean verbose) {
            this.classLoader = classLoader;
            this.childLoaders = childLoaders;
            this.verbose = verbose;
        }

        @Override
        public int getStaticIntField(BaseVM vm, DvmClass dvmClass, String signature) {
            try {
                int arrow = signature.indexOf("->");
                int colon = signature.indexOf(':');
                if (arrow > 0 && colon > arrow) {
                    String clsName = signature.substring(0, arrow).replace('/', '.');
                    String fieldName = signature.substring(arrow + 2, colon);
                    Class<?> cls = resolveJavaClass(clsName, true, classLoader, childLoaders);
                    Field f = findField(cls, fieldName);
                    if (f != null) {
                        f.setAccessible(true);
                        Object v = f.get(null);
                        if (v instanceof Number n) return n.intValue();
                    }
                }
            } catch (Throwable ignored) {
            }
            return super.getStaticIntField(vm, dvmClass, signature);
        }

        @Override
        public int getIntField(BaseVM vm, DvmObject<?> dvmObject, String signature) {
            try {
                Object target = dvmObject != null ? dvmObject.getValue() : null;
                int arrow = signature.indexOf("->");
                int colon = signature.indexOf(':');
                if (target != null && arrow > 0 && colon > arrow) {
                    String fieldName = signature.substring(arrow + 2, colon);
                    Field f = findField(target.getClass(), fieldName);
                    if (f != null) {
                        f.setAccessible(true);
                        Object v = f.get(target);
                        if (v instanceof Number n) return n.intValue();
                    }
                }
            } catch (Throwable ignored) {
            }
            return super.getIntField(vm, dvmObject, signature);
        }

        @Override
        public long callLongMethod(BaseVM vm, DvmObject<?> dvmObject, String signature, VarArg varArg) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, varArg);
                if (result instanceof Number n) return n.longValue();
            }
            return super.callLongMethod(vm, dvmObject, signature, varArg);
        }

        @Override
        public long callLongMethodV(BaseVM vm, DvmObject<?> dvmObject, String signature, VaList vaList) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, vaList);
                if (result instanceof Number n) return n.longValue();
            }
            return super.callLongMethodV(vm, dvmObject, signature, vaList);
        }

        @Override
        public long callStaticLongMethod(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            Object result = tryReflectCall(vm, dvmClass, null, signature, varArg);
            if (result instanceof Number n) return n.longValue();
            return super.callStaticLongMethod(vm, dvmClass, signature, varArg);
        }

        @Override
        public long callStaticLongMethodV(BaseVM vm, DvmClass dvmClass, String signature, VaList vaList) {
            Object result = tryReflectCall(vm, dvmClass, null, signature, vaList);
            if (result instanceof Number n) return n.longValue();
            return super.callStaticLongMethodV(vm, dvmClass, signature, vaList);
        }

        @Override
        public DvmObject<?> getStaticObjectField(BaseVM vm, DvmClass dvmClass, String signature) {
            try {
                int arrow = signature.indexOf("->");
                int colon = signature.indexOf(':');
                if (arrow > 0 && colon > arrow) {
                    String clsName = signature.substring(0, arrow).replace('/', '.');
                    String fieldName = signature.substring(arrow + 2, colon);
                    Class<?> cls = resolveJavaClass(clsName, true, classLoader, childLoaders);
                    Field f = findField(cls, fieldName);
                    if (f != null) {
                        f.setAccessible(true);
                        return wrapToDvm(vm, f.get(null));
                    }
                }
            } catch (Throwable ignored) {
            }
            return super.getStaticObjectField(vm, dvmClass, signature);
        }

        @Override
        public DvmObject<?> getObjectField(BaseVM vm, DvmObject<?> dvmObject, String signature) {
            try {
                Object target = dvmObject != null ? dvmObject.getValue() : null;
                int arrow = signature.indexOf("->");
                int colon = signature.indexOf(':');
                if (target != null && arrow > 0 && colon > arrow) {
                    String fieldName = signature.substring(arrow + 2, colon);
                    Field f = findField(target.getClass(), fieldName);
                    if (f != null) {
                        f.setAccessible(true);
                        return wrapToDvm(vm, f.get(target));
                    }
                }
            } catch (Throwable ignored) {
            }
            return super.getObjectField(vm, dvmObject, signature);
        }

        @Override
        public DvmObject<?> callStaticObjectMethod(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            if ("android/app/ActivityThread->currentApplication()Landroid/app/Application;".equals(signature)) {
                return vm.resolveClass("android/app/Application").newObject(HostRuntimeState.getApplication());
            }
            Object result = tryReflectCall(vm, dvmClass, null, signature, varArg);
            if (result != UNHANDLED) return wrapToDvm(vm, result);
            return super.callStaticObjectMethod(vm, dvmClass, signature, varArg);
        }

        @Override
        public DvmObject<?> callStaticObjectMethodV(BaseVM vm, DvmClass dvmClass, String signature, VaList vaList) {
            if ("android/app/ActivityThread->currentApplication()Landroid/app/Application;".equals(signature)) {
                return vm.resolveClass("android/app/Application").newObject(HostRuntimeState.getApplication());
            }
            Object result = tryReflectCall(vm, dvmClass, null, signature, vaList);
            if (result != UNHANDLED) return wrapToDvm(vm, result);
            return super.callStaticObjectMethodV(vm, dvmClass, signature, vaList);
        }

        @Override
        public DvmObject<?> callObjectMethod(BaseVM vm, DvmObject<?> dvmObject, String signature, VarArg varArg) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, varArg);
                if (result != UNHANDLED) return wrapToDvm(vm, result);
            }
            return super.callObjectMethod(vm, dvmObject, signature, varArg);
        }

        @Override
        public DvmObject<?> callObjectMethodV(BaseVM vm, DvmObject<?> dvmObject, String signature, VaList vaList) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, vaList);
                if (result != UNHANDLED) return wrapToDvm(vm, result);
            }
            return super.callObjectMethodV(vm, dvmObject, signature, vaList);
        }

        @Override
        public int callIntMethod(BaseVM vm, DvmObject<?> dvmObject, String signature, VarArg varArg) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, varArg);
                if (result instanceof Number n) return n.intValue();
            }
            return super.callIntMethod(vm, dvmObject, signature, varArg);
        }

        @Override
        public int callIntMethodV(BaseVM vm, DvmObject<?> dvmObject, String signature, VaList vaList) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, vaList);
                if (result instanceof Number n) return n.intValue();
            }
            return super.callIntMethodV(vm, dvmObject, signature, vaList);
        }

        @Override
        public int callStaticIntMethod(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            Object result = tryReflectCall(vm, dvmClass, null, signature, varArg);
            if (result instanceof Number n) return n.intValue();
            return super.callStaticIntMethod(vm, dvmClass, signature, varArg);
        }

        @Override
        public int callStaticIntMethodV(BaseVM vm, DvmClass dvmClass, String signature, VaList vaList) {
            Object result = tryReflectCall(vm, dvmClass, null, signature, vaList);
            if (result instanceof Number n) return n.intValue();
            return super.callStaticIntMethodV(vm, dvmClass, signature, vaList);
        }

        @Override
        public boolean callBooleanMethod(BaseVM vm, DvmObject<?> dvmObject, String signature, VarArg varArg) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, varArg);
                if (result instanceof Boolean b) return b;
            }
            return super.callBooleanMethod(vm, dvmObject, signature, varArg);
        }

        @Override
        public boolean callBooleanMethodV(BaseVM vm, DvmObject<?> dvmObject, String signature, VaList vaList) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null) {
                Object result = tryReflectCall(vm, null, target, signature, vaList);
                if (result instanceof Boolean b) return b;
            }
            return super.callBooleanMethodV(vm, dvmObject, signature, vaList);
        }

        @Override
        public boolean callStaticBooleanMethod(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            Object result = tryReflectCall(vm, dvmClass, null, signature, varArg);
            if (result instanceof Boolean b) return b;
            return super.callStaticBooleanMethod(vm, dvmClass, signature, varArg);
        }

        @Override
        public boolean callStaticBooleanMethodV(BaseVM vm, DvmClass dvmClass, String signature, VaList vaList) {
            Object result = tryReflectCall(vm, dvmClass, null, signature, vaList);
            if (result instanceof Boolean b) return b;
            return super.callStaticBooleanMethodV(vm, dvmClass, signature, vaList);
        }

        @Override
        public void callVoidMethod(BaseVM vm, DvmObject<?> dvmObject, String signature, VarArg varArg) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null && tryReflectCall(vm, null, target, signature, varArg) != UNHANDLED) return;
            super.callVoidMethod(vm, dvmObject, signature, varArg);
        }

        @Override
        public void callVoidMethodV(BaseVM vm, DvmObject<?> dvmObject, String signature, VaList vaList) {
            Object target = dvmObject != null ? dvmObject.getValue() : null;
            if (target != null && tryReflectCall(vm, null, target, signature, vaList) != UNHANDLED) return;
            super.callVoidMethodV(vm, dvmObject, signature, vaList);
        }

        @Override
        public void callStaticVoidMethod(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            if (tryReflectCall(vm, dvmClass, null, signature, varArg) != UNHANDLED) return;
            super.callStaticVoidMethod(vm, dvmClass, signature, varArg);
        }

        @Override
        public void callStaticVoidMethodV(BaseVM vm, DvmClass dvmClass, String signature, VaList vaList) {
            if (tryReflectCall(vm, dvmClass, null, signature, vaList) != UNHANDLED) return;
            super.callStaticVoidMethodV(vm, dvmClass, signature, vaList);
        }

        @Override
        public DvmObject<?> newObject(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            DvmObject<?> obj = tryReflectNewObject(vm, dvmClass, signature, varArg);
            if (obj != null) return obj;
            return super.newObject(vm, dvmClass, signature, varArg);
        }

        @Override
        public DvmObject<?> newObjectV(BaseVM vm, DvmClass dvmClass, String signature, VaList vaList) {
            DvmObject<?> obj = tryReflectNewObject(vm, dvmClass, signature, vaList);
            if (obj != null) return obj;
            return super.newObjectV(vm, dvmClass, signature, vaList);
        }

        private DvmObject<?> tryReflectNewObject(BaseVM vm, DvmClass dvmClass, String signature, VarArg varArg) {
            try {
                int arrow = signature.indexOf("->");
                int lp = signature.indexOf('(');
                if (arrow > 0 && lp > arrow) {
                    String clsName = signature.substring(0, arrow).replace('/', '.');
                    String desc = signature.substring(lp);
                    Class<?> cls = (dvmClass != null && dvmClass.getValue() != null)
                            ? dvmClass.getValue()
                            : resolveJavaClass(clsName, true, classLoader, childLoaders);
                    Type[] paramTypes = Type.getArgumentTypes(desc);
                    Class<?>[] javaTypes = toJavaClasses(paramTypes);
                    Object[] args = readVaArgs(paramTypes, varArg);
                    // Handle Android SAFER_DEX read-only target overwrite cleanly
                    if ("java.io.FileOutputStream".equals(clsName) && args.length >= 1) {
                        File targetFile = null;
                        if (args[0] instanceof String s) targetFile = new File(s);
                        else if (args[0] instanceof File f) targetFile = f;
                        if (targetFile != null && targetFile.exists() && !targetFile.canWrite()) {
                            targetFile.setWritable(true);
                            if (!targetFile.canWrite()) targetFile.delete();
                        }
                    }
                    Constructor<?> ctor = cls.getDeclaredConstructor(javaTypes);
                    ctor.setAccessible(true);
                    Object instance = ctor.newInstance(args);
                    if (instance instanceof ClassLoader cl && !childLoaders.contains(cl)) {
                        childLoaders.add(cl);
                    }
                    return wrapToDvm(vm, instance);
                }
            } catch (Throwable t) {
                System.err.println("[ReflectiveHostJni] newObject failed for " + signature + ": " + t);
            }
            return null;
        }

        private static final Object UNHANDLED = new Object();

        private Object tryReflectCall(BaseVM vm, DvmClass dvmClass, Object receiver, String signature, VarArg vaList) {
            if (verbose) {
                System.err.println("[JNI-CALL] recv=" + (receiver != null ? receiver.getClass().getName() : "static") + " sig=" + signature);
            }
            try {
                int arrow = signature.indexOf("->");
                int lp = signature.indexOf('(');
                if (arrow <= 0 || lp <= arrow) return UNHANDLED;
                String clsName = signature.substring(0, arrow).replace('/', '.');
                String methodName = signature.substring(arrow + 2, lp);
                String desc = signature.substring(lp);
                Class<?> declaredCls = (dvmClass != null && dvmClass.getValue() != null) ? dvmClass.getValue() : null;
                if (declaredCls == null) {
                    try {
                        declaredCls = resolveJavaClass(clsName, true, classLoader, childLoaders);
                    } catch (Throwable ignored) {
                    }
                }
                Class<?> cls = receiver != null ? receiver.getClass() : declaredCls;
                if (cls == null) {
                    if (verbose) System.err.println("[ReflectiveHostJni] Class unresolved for " + signature);
                    return UNHANDLED;
                }
                Type[] paramTypes = Type.getArgumentTypes(desc);
                Class<?>[] javaTypes = toJavaClasses(paramTypes);
                Object[] args = readVaArgs(paramTypes, vaList);
                Method m = findAccessibleMethod(declaredCls, cls, methodName, javaTypes);
                if (m == null) {
                    if (verbose) System.err.println("[ReflectiveHostJni] Method not found for " + signature + " on " + cls);
                    return UNHANDLED;
                }
                return m.invoke(receiver, args);
            } catch (Throwable t) {
                if (verbose) {
                    System.err.println("[ReflectiveHostJni] tryReflectCall failed for " + signature + ": " + t);
                    t.printStackTrace(System.err);
                }
                return UNHANDLED;
            }
        }

        private Class<?>[] toJavaClasses(Type[] types) throws ClassNotFoundException {
            Class<?>[] out = new Class<?>[types.length];
            for (int i = 0; i < types.length; i++) {
                out[i] = switch (types[i].getSort()) {
                    case Type.BOOLEAN -> boolean.class;
                    case Type.BYTE -> byte.class;
                    case Type.CHAR -> char.class;
                    case Type.SHORT -> short.class;
                    case Type.INT -> int.class;
                    case Type.LONG -> long.class;
                    case Type.FLOAT -> float.class;
                    case Type.DOUBLE -> double.class;
                    case Type.ARRAY -> resolveJavaClass(types[i].getDescriptor().replace('/', '.'), false, classLoader, childLoaders);
                    default -> resolveJavaClass(types[i].getClassName(), false, classLoader, childLoaders);
                };
            }
            return out;
        }

        private static Object[] readVaArgs(Type[] paramTypes, VarArg vaList) {
            Object[] args = new Object[paramTypes.length];
            for (int i = 0; i < paramTypes.length; i++) {
                args[i] = switch (paramTypes[i].getSort()) {
                    case Type.BOOLEAN -> vaList.getIntArg(i) != 0;
                    case Type.BYTE -> (byte) vaList.getIntArg(i);
                    case Type.CHAR -> (char) vaList.getIntArg(i);
                    case Type.SHORT -> (short) vaList.getIntArg(i);
                    case Type.INT -> vaList.getIntArg(i);
                    case Type.LONG -> vaList.getLongArg(i);
                    case Type.FLOAT -> vaList.getFloatArg(i);
                    case Type.DOUBLE -> vaList.getDoubleArg(i);
                    default -> {
                        DvmObject<?> obj = vaList.getObjectArg(i);
                        yield obj != null ? obj.getValue() : null;
                    }
                };
            }
            return args;
        }

        private DvmObject<?> wrapToDvm(BaseVM vm, Object val) {
            if (val == null) return null;
            if (val instanceof DvmObject<?> d) return d;
            if (val instanceof Class<?> c) {
                ClassLoader cl = c.getClassLoader();
                if (cl != null && !childLoaders.contains(cl)) {
                    childLoaders.add(cl);
                }
                return vm.resolveClass(c.getName().replace('.', '/'));
            }
            if (val instanceof ClassLoader cl && !childLoaders.contains(cl)) {
                childLoaders.add(cl);
            }
            if (val instanceof String s) return new StringObject(vm, s);
            if (val instanceof byte[] b) return new ByteArray(vm, b);
            if (val instanceof int[] ia) return new IntArray(vm, ia);
            if (val instanceof Integer i) return DvmInteger.valueOf(vm, i);
            if (val instanceof Long l) return DvmLong.valueOf(vm, l);
            if (val instanceof Boolean b) return DvmBoolean.valueOf(vm, b);
            String internal = val.getClass().getName().replace('.', '/');
            return vm.resolveClass(internal).newObject(val);
        }

        private static Field findField(Class<?> cls, String name) {
            for (Class<?> c = cls; c != null; c = c.getSuperclass()) {
                try {
                    return c.getDeclaredField(name);
                } catch (NoSuchFieldException ignored) {
                }
            }
            return null;
        }

        private static Method findAccessibleMethod(Class<?> declaredCls, Class<?> runtimeCls, String name, Class<?>[] params) {
            // 1. Prefer public method on the JNI-declared class (avoids JDK 17 InaccessibleObjectException on private subclasses!)
            if (declaredCls != null && java.lang.reflect.Modifier.isPublic(declaredCls.getModifiers())) {
                try {
                    return declaredCls.getMethod(name, params);
                } catch (NoSuchMethodException ignored) {
                }
            }
            // 2. Walk runtime class hierarchy for a public declaring class or interface
            for (Class<?> c = runtimeCls; c != null; c = c.getSuperclass()) {
                if (java.lang.reflect.Modifier.isPublic(c.getModifiers())) {
                    try {
                        return c.getMethod(name, params);
                    } catch (NoSuchMethodException ignored) {
                    }
                }
                for (Class<?> iface : c.getInterfaces()) {
                    if (java.lang.reflect.Modifier.isPublic(iface.getModifiers())) {
                        try {
                            return iface.getMethod(name, params);
                        } catch (NoSuchMethodException ignored) {
                        }
                    }
                }
            }
            // 3. Fallback to declared method + setAccessible(true) for non-public spider/host methods
            for (Class<?> c = runtimeCls; c != null; c = c.getSuperclass()) {
                try {
                    Method m = c.getDeclaredMethod(name, params);
                    m.setAccessible(true);
                    return m;
                } catch (Throwable ignored) {
                }
            }
            return null;
        }
    }
}
