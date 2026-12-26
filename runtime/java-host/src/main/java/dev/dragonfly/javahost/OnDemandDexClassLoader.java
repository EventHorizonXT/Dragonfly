package dev.dragonfly.javahost;

import com.googlecode.d2j.Method;
import com.googlecode.d2j.dex.ClassVisitorFactory;
import com.googlecode.d2j.dex.DexExceptionHandler;
import com.googlecode.d2j.dex.ExDex2Asm;
import com.googlecode.d2j.node.DexClassNode;
import com.googlecode.d2j.node.DexMethodNode;
import com.googlecode.d2j.reader.DexFileReader;
import com.googlecode.d2j.reader.Op;
import com.googlecode.d2j.visitors.DexClassVisitor;
import com.googlecode.d2j.visitors.DexCodeVisitor;
import com.googlecode.d2j.visitors.DexFileVisitor;
import com.googlecode.d2j.visitors.DexMethodVisitor;

import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;

import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.nio.MappedByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

/**
 * Memory-mapped, on-demand per-class Android DEX -> JVM ClassLoader:
 * - Memory-maps `classes*.dex` (avoids copying multi-MB DEX arrays into limited iOS heap)
 * - Indexes class descriptors in milliseconds; translates ONLY the exact classes touched
 *   by a spider via `dex-translator` (`ExDex2Asm`)
 * - Atomically caches translated `.class` files on disk keyed by `jarSha256` + translator version
 * - Uses ASM bytecode rewriting to redirect `System.load` / `loadLibrary` / `Runtime.load*` AND
 *   any `ACC_NATIVE` methods on spider classes straight into `NativeGuardBridge` (`unidbg` + `Unicorn`)!
 */
public final class OnDemandDexClassLoader extends ClassLoader implements Closeable {
    private static final String CACHE_SCHEMA_VER = "v7";

    /**
     * Fixes `de.femtopedia.dex2jar:dex-translator:2.4.28`'s `IR2JConverter` bug where large
     * `fill-array-data` / `filled-new-array` (>500B) emits `System.arraycopy(dest, 0, decodedSrc, 0, len)`
     * with `src` and `dest` swapped — leaving obfuscated DEX string/lookup tables zeroed out.
     */
    public static void fixD2jArrayCopy(Object dest, int destPos, Object src, int srcPos, int length) {
        System.arraycopy(src, srcPos, dest, destPos, length);
    }

    /**
     * Android-compatible `Cipher.getInstance` bridge: normalizes `PKCS7Padding` -> `PKCS5Padding`
     * (SunJCE's AES PKCS5Padding implements full 16-byte PKCS#7 padding) and falls back gracefully
     * when unsigned fatJar cannot invoke `"BC"` as a JCE Cipher provider.
     */
    public static javax.crypto.Cipher getCipher(String transformation)
            throws java.security.NoSuchAlgorithmException, javax.crypto.NoSuchPaddingException {
        try {
            return javax.crypto.Cipher.getInstance(transformation);
        } catch (java.security.NoSuchAlgorithmException | javax.crypto.NoSuchPaddingException first) {
            String normalized = normalizeCipherTransformation(transformation);
            if (!normalized.equals(transformation)) {
                return javax.crypto.Cipher.getInstance(normalized);
            }
            throw first;
        }
    }

    public static javax.crypto.Cipher getCipher(String transformation, String provider)
            throws java.security.NoSuchAlgorithmException, java.security.NoSuchProviderException, javax.crypto.NoSuchPaddingException {
        try {
            return javax.crypto.Cipher.getInstance(transformation, provider);
        } catch (Throwable ignored) {
            return getCipher(transformation);
        }
    }

    public static javax.crypto.Cipher getCipher(String transformation, java.security.Provider provider)
            throws java.security.NoSuchAlgorithmException, javax.crypto.NoSuchPaddingException {
        try {
            return javax.crypto.Cipher.getInstance(transformation, provider);
        } catch (Throwable ignored) {
            return getCipher(transformation);
        }
    }

    static String normalizeCipherTransformation(String transformation) {
        if (transformation == null) return "";
        return transformation
                .replace("PKCS7Padding", "PKCS5Padding")
                .replace("pkcs7padding", "PKCS5Padding")
                .replace("PKCS7PADDING", "PKCS5Padding");
    }

    private static final class ElidedCtor {
        final String superInternal;
        final String desc;

        ElidedCtor(String superInternal, String desc) {
            this.superInternal = superInternal;
            this.desc = desc;
        }
    }

    private final Map<String, java.util.List<ElidedCtor>> elidedCtors = new ConcurrentHashMap<>();

    private static final class DexClassLoc {
        final int dexIdx;
        final int classIdx;

        DexClassLoc(int dexIdx, int classIdx) {
            this.dexIdx = dexIdx;
            this.classIdx = classIdx;
        }
    }

    private final String jarSha256;
    private final File archiveFile;
    private final File classCacheRoot;
    private final File nativeLibDir;
    private final ZipFile zipFile;
    private final List<DexFileReader> dexReaders = new ArrayList<>();
    private final List<RandomAccessFile> mappedFiles = new ArrayList<>();
    private final Map<String, DexClassLoc> dexIndex = new HashMap<>();
    private final Map<String, String> plainClassEntries = new HashMap<>();
    private final Map<String, File> extractedNativeLibs = new ConcurrentHashMap<>();
    private final Set<String> availableClassNames;

    /** Creates an on-demand ClassLoader directly from raw decrypted DEX byte arrays (InMemoryDexClassLoader). */
    public OnDemandDexClassLoader(byte[][] rawDexBuffers, ClassLoader parent) throws IOException {
        super(parent);
        java.security.MessageDigest md;
        try {
            md = java.security.MessageDigest.getInstance("SHA-256");
            for (byte[] b : rawDexBuffers) {
                if (b != null) md.update(b);
            }
            StringBuilder sb = new StringBuilder();
            for (byte b : md.digest()) sb.append(String.format("%02x", b & 0xFF));
            this.jarSha256 = sb.toString();
        } catch (Throwable t) {
            throw new IOException(t);
        }
        this.archiveFile = null;
        this.zipFile = null;
        this.classCacheRoot = new File(new File(HostRuntimeState.getCacheDir(), "classes_" + CACHE_SCHEMA_VER), jarSha256);
        this.classCacheRoot.mkdirs();
        loadPersistedElidedCtors();
        this.nativeLibDir = new File(new File(HostRuntimeState.getCacheDir(), "native"), jarSha256);
        this.nativeLibDir.mkdirs();

        File dexDir = new File(new File(HostRuntimeState.getCacheDir(), "dex"), jarSha256);
        dexDir.mkdirs();
        for (int i = 0; i < rawDexBuffers.length; i++) {
            byte[] raw = rawDexBuffers[i];
            if (raw == null || raw.length < 40) continue;
            File dexFile = new File(dexDir, i == 0 ? "classes.dex" : ("classes" + (i + 1) + ".dex"));
            if (!dexFile.isFile() || dexFile.length() != raw.length) {
                Files.write(dexFile.toPath(), raw);
            }
            mapAndIndexDexFile(dexFile);
        }
        Set<String> all = ConcurrentHashMap.newKeySet();
        all.addAll(dexIndex.keySet());
        this.availableClassNames = Collections.unmodifiableSet(all);
    }

    public OnDemandDexClassLoader(File jarFile, String jarSha256, ClassLoader parent) throws IOException {
        super(parent);
        this.jarSha256 = jarSha256;
        this.archiveFile = jarFile;
        this.classCacheRoot = new File(new File(HostRuntimeState.getCacheDir(), "classes_" + CACHE_SCHEMA_VER), jarSha256);
        this.classCacheRoot.mkdirs();
        loadPersistedElidedCtors();
        this.nativeLibDir = new File(new File(HostRuntimeState.getCacheDir(), "native"), jarSha256);
        this.nativeLibDir.mkdirs();

        File dexDir = new File(new File(HostRuntimeState.getCacheDir(), "dex"), jarSha256);
        dexDir.mkdirs();

        // Check whether input file is a raw `.dex` (`dex\n`) rather than a ZIP/JAR container!
        byte[] magic = new byte[4];
        try (java.io.FileInputStream fis = new java.io.FileInputStream(jarFile)) {
            fis.read(magic);
        }
        if (magic[0] == 'd' && magic[1] == 'e' && magic[2] == 'x' && magic[3] == '\n') {
            this.zipFile = null;
            mapAndIndexDexFile(jarFile);
            Set<String> all = ConcurrentHashMap.newKeySet();
            all.addAll(dexIndex.keySet());
            this.availableClassNames = Collections.unmodifiableSet(all);
            return;
        }

        this.zipFile = new ZipFile(jarFile);
        List<ZipEntry> dexEntries = new ArrayList<>();
        Enumeration<? extends ZipEntry> en = zipFile.entries();
        while (en.hasMoreElements()) {
            ZipEntry entry = en.nextElement();
            if (entry.isDirectory()) continue;
            String name = entry.getName();
            if (name.matches("classes\\d*\\.dex")) {
                dexEntries.add(entry);
            } else if (name.endsWith(".class") && !name.equals("module-info.class")) {
                String clsName = name.substring(0, name.length() - 6).replace('/', '.');
                plainClassEntries.put(clsName, name);
            } else if (name.endsWith(".so")) {
                extractNativeLib(entry);
            }
            if (name.startsWith("assets/")) {
                try (InputStream is = zipFile.getInputStream(entry)) {
                    byte[] bytes = is.readAllBytes();
                    HostRuntimeState.getApplication().getAssets()
                            .registerAsset(name.substring("assets/".length()), bytes);
                } catch (Throwable ignored) {
                }
            }
        }

        // Sort classes.dex, classes2.dex, classes3.dex...
        dexEntries.sort((a, b) -> a.getName().compareTo(b.getName()));

        for (ZipEntry dexEntry : dexEntries) {
            File dexFile = new File(dexDir, dexEntry.getName());
            if (!dexFile.isFile() || dexFile.length() != dexEntry.getSize()) {
                try (InputStream is = zipFile.getInputStream(dexEntry);
                     FileOutputStream fos = new FileOutputStream(dexFile)) {
                    is.transferTo(fos);
                }
            }
            mapAndIndexDexFile(dexFile);
        }
        Set<String> all = ConcurrentHashMap.newKeySet();
        all.addAll(dexIndex.keySet());
        all.addAll(plainClassEntries.keySet());
        this.availableClassNames = Collections.unmodifiableSet(all);
    }

    private void mapAndIndexDexFile(File dexFile) throws IOException {
        RandomAccessFile raf = new RandomAccessFile(dexFile, "r");
        mappedFiles.add(raf);
        MappedByteBuffer buf = raf.getChannel().map(FileChannel.MapMode.READ_ONLY, 0, raf.length());
        DexFileReader reader = new DexFileReader(buf);
        int dexIdx = dexReaders.size();
        dexReaders.add(reader);
        List<String> descriptors = reader.getClassNames();
        for (int cIdx = 0; cIdx < descriptors.size(); cIdx++) {
            String desc = descriptors.get(cIdx);
            String dotName = descriptorToDotName(desc);
            if (dotName != null && !dexIndex.containsKey(dotName)) {
                dexIndex.put(dotName, new DexClassLoc(dexIdx, cIdx));
            }
        }
    }

    private void extractNativeLib(ZipEntry entry) {
        try {
            String name = entry.getName().replace('\\', '/');
            String base = name.contains("/") ? name.substring(name.lastIndexOf('/') + 1) : name;
            if (base.isEmpty() || base.equals(".") || base.equals("..") || base.contains("..")) {
                return;
            }
            // Prefer arm64-v8a over armeabi-v7a when both exist in the archive
            boolean isArm64 = name.contains("arm64-v8a") || name.contains("arm64");
            String abiSub = isArm64 ? "arm64-v8a" : (name.contains("armeabi") ? "armeabi-v7a" : "misc");
            File outDir = new File(nativeLibDir, abiSub);
            outDir.mkdirs();
            File outFile = new File(outDir, base);
            String canonDir = outDir.getCanonicalPath();
            String dirPrefix = canonDir.endsWith(File.separator) ? canonDir : (canonDir + File.separator);
            if (!outFile.getCanonicalPath().startsWith(dirPrefix)) {
                return;
            }
            if (!outFile.isFile() || outFile.length() != entry.getSize()) {
                try (InputStream is = zipFile.getInputStream(entry);
                     FileOutputStream fos = new FileOutputStream(outFile)) {
                    is.transferTo(fos);
                }
            }
            if (isArm64 || !extractedNativeLibs.containsKey(base)) {
                extractedNativeLibs.put(base, outFile);
            }
            // Also register without leading "lib" and trailing ".so"
            if (base.startsWith("lib") && base.endsWith(".so")) {
                String shortName = base.substring(3, base.length() - 3);
                if (isArm64 || !extractedNativeLibs.containsKey(shortName)) {
                    extractedNativeLibs.put(shortName, outFile);
                }
            }
        } catch (Throwable ignored) {
        }
    }

    public String getJarSha256() { return jarSha256; }
    public File getArchiveFile() { return archiveFile; }
    public File getNativeLibDir() { return nativeLibDir; }
    public Map<String, File> getExtractedNativeLibs() { return Collections.unmodifiableMap(extractedNativeLibs); }
    public Set<String> getAvailableClassNames() { return availableClassNames; }
    public boolean hasClass(String dotName) { return availableClassNames.contains(dotName); }

    public File findNativeLib(String libNameOrPath) {
        if (libNameOrPath == null || libNameOrPath.isEmpty()) return null;
        File direct = new File(libNameOrPath);
        if (direct.isFile()) return direct;
        String base = libNameOrPath.contains("/")
                ? libNameOrPath.substring(libNameOrPath.lastIndexOf('/') + 1)
                : libNameOrPath;
        File found = extractedNativeLibs.get(base);
        if (found != null && found.isFile()) return found;
        found = extractedNativeLibs.get("lib" + base + ".so");
        if (found != null && found.isFile()) return found;
        return null;
    }

    private static String descriptorToDotName(String desc) {
        if (desc == null || desc.length() < 3 || desc.charAt(0) != 'L' || desc.charAt(desc.length() - 1) != ';') {
            return null;
        }
        return desc.substring(1, desc.length() - 1).replace('/', '.');
    }

    @Override
    protected Class<?> findClass(String name) throws ClassNotFoundException {
        try {
            byte[] bytecode = loadOrConvertClassBytes(name);
            if (bytecode == null) {
                throw new ClassNotFoundException(name);
            }
            return defineClass(name, bytecode, 0, bytecode.length);
        } catch (ClassNotFoundException e) {
            throw e;
        } catch (Throwable t) {
            throw new ClassNotFoundException("Failed translating DEX class " + name + ": " + t.getMessage(), t);
        }
    }

    @Override
    public InputStream getResourceAsStream(String name) {
        if (name != null && zipFile != null) {
            ZipEntry e = zipFile.getEntry(name.startsWith("/") ? name.substring(1) : name);
            if (e != null) {
                try {
                    return zipFile.getInputStream(e);
                } catch (IOException ignored) {
                }
            }
        }
        return super.getResourceAsStream(name);
    }

    private static File cacheFileForClass(File cacheRoot, String internalName) {
        // Case-safe & OS-safe filename (immune to macOS/iOS APFS & Windows NTFS case collisions like zm vs Zm,
        // Windows reserved names like CON/AUX/PRN, and Unicode obfuscated class names!)
        String h = JarSpecDownloader.sha256Hex(internalName.getBytes(java.nio.charset.StandardCharsets.UTF_8));
        return new File(new File(cacheRoot, h.substring(0, 2)), h + ".class");
    }

    private byte[] loadOrConvertClassBytes(String dotName) throws Exception {
        String internalName = dotName.replace('.', '/');
        File cacheFile = cacheFileForClass(classCacheRoot, internalName);
        if (cacheFile.isFile() && cacheFile.length() > 16) {
            return Files.readAllBytes(cacheFile.toPath());
        }

        byte[] raw = null;
        if (plainClassEntries.containsKey(dotName) && zipFile != null) {
            ZipEntry entry = zipFile.getEntry(plainClassEntries.get(dotName));
            if (entry != null) {
                try (InputStream is = zipFile.getInputStream(entry)) {
                    raw = rewriteClassBytes(is.readAllBytes(), jarSha256);
                }
            }
        } else {
            DexClassLoc loc = dexIndex.get(dotName);
            if (loc != null) {
                raw = translateSingleDexClass(loc, dotName);
            }
        }

        if (raw == null) return null;
        writeCacheAtomically(cacheFile, raw);
        return raw;
    }

    private byte[] translateSingleDexClass(DexClassLoc loc, String dotName) throws Exception {
        DexFileReader reader = dexReaders.get(loc.dexIdx);
        DexClassNode[] holder = new DexClassNode[1];
        synchronized (reader) {
            reader.accept(new DexFileVisitor() {
                @Override
                public DexClassVisitor visit(int accessFlags, String className, String superClass, String[] interfaceNames) {
                    DexClassNode node = new DexClassNode(accessFlags, className, superClass, interfaceNames);
                    holder[0] = node;
                    // Wrap DexClassVisitor to fix R8/D8 elided superclass <init> calls on newly allocated subclasses!
                    return new R8CtorFixingClassVisitor(node, OnDemandDexClassLoader.this);
                }
            }, loc.classIdx, DexFileReader.SKIP_DEBUG);
        }
        DexClassNode clsNode = holder[0];
        if (clsNode == null) return null;

        ByteArrayOutputStream outBytes = new ByteArrayOutputStream(4096);
        DexExceptionHandler exHandler = new DexExceptionHandler() {
            @Override
            public void handleFileException(Exception e) {
                System.err.println("[Dex2Jar] File exception in " + dotName + ": " + e.getMessage());
            }

            @Override
            public void handleMethodTranslateException(Method method, DexMethodNode methodNode, MethodVisitor mv, Exception e) {
                // Emit RuntimeException stub for single broken/obfuscated dead method instead of aborting the whole class
                mv.visitCode();
                mv.visitTypeInsn(Opcodes.NEW, "java/lang/RuntimeException");
                mv.visitInsn(Opcodes.DUP);
                mv.visitLdcInsn("DEX translate failed for " + method + ": " + e.getMessage());
                mv.visitMethodInsn(Opcodes.INVOKESPECIAL, "java/lang/RuntimeException", "<init>", "(Ljava/lang/String;)V", false);
                mv.visitInsn(Opcodes.ATHROW);
                mv.visitMaxs(3, 10);
                mv.visitEnd();
            }
        };

        ExDex2Asm d2a = new ExDex2Asm(exHandler);
        SafeClassWriter cw = new SafeClassWriter(ClassWriter.COMPUTE_MAXS);
        ClassVisitorFactory cvf = className -> new GuardRewritingClassVisitor(cw, jarSha256, elidedCtors);
        d2a.convertClass(clsNode, cvf);
        byte[] emitted = cw.toByteArray();
        // Always recompute StackMapTable frames from scratch (SKIP_FRAMES) for V1_6+ so obfuscated DEX
        // bytecode never triggers VerifyError on JDK 17/21 or iOS OpenJDK Zero VM!
        if (emitted.length >= 8) {
            int major = ((emitted[6] & 0xFF) << 8) | (emitted[7] & 0xFF);
            if (major >= Opcodes.V1_6) {
                try {
                    ClassReader cr = new ClassReader(emitted);
                    SafeClassWriter frameCw = new SafeClassWriter(ClassWriter.COMPUTE_FRAMES);
                    cr.accept(frameCw, ClassReader.SKIP_FRAMES);
                    emitted = frameCw.toByteArray();
                } catch (Throwable frameErr) {
                    // Fallback: downgrade to V1_6 with frames stripped if an obfuscated CFG baffles ASM frame calc
                    ClassReader cr = new ClassReader(emitted);
                    SafeClassWriter fallbackCw = new SafeClassWriter(ClassWriter.COMPUTE_MAXS);
                    cr.accept(new ClassVisitor(Opcodes.ASM9, fallbackCw) {
                        @Override
                        public void visit(int v, int acc, String n, String sig, String sup, String[] ifaces) {
                            super.visit(Math.min(v, Opcodes.V1_6), acc, n, sig, sup, ifaces);
                        }
                    }, ClassReader.SKIP_FRAMES);
                    emitted = fallbackCw.toByteArray();
                }
            }
        }
        return emitted;
    }

    private byte[] rewriteClassBytes(byte[] input, String jarSha256) {
        ClassReader cr = new ClassReader(input);
        SafeClassWriter cw = new SafeClassWriter(ClassWriter.COMPUTE_FRAMES);
        cr.accept(new GuardRewritingClassVisitor(cw, jarSha256, elidedCtors), 0);
        return cw.toByteArray();
    }

    private static void writeCacheAtomically(File target, byte[] data) {
        try {
            File parent = target.getParentFile();
            if (parent != null) parent.mkdirs();
            File tmp = new File(parent, target.getName() + ".tmp." + Thread.currentThread().getId());
            try (FileOutputStream fos = new FileOutputStream(tmp)) {
                fos.write(data);
                fos.flush();
            }
            if (!tmp.renameTo(target)) {
                Files.write(target.toPath(), data);
                tmp.delete();
            }
        } catch (Throwable ignored) {
        }
    }

    @Override
    public void close() throws IOException {
        if (zipFile != null) {
            try {
                zipFile.close();
            } catch (Throwable ignored) {
            }
        }
        for (RandomAccessFile raf : mappedFiles) {
            try {
                raf.close();
            } catch (Throwable ignored) {
            }
        }
        mappedFiles.clear();
    }

    private synchronized void loadPersistedElidedCtors() {
        File sidecar = new File(classCacheRoot, "elided_ctors.txt");
        if (!sidecar.isFile()) return;
        try {
            for (String line : Files.readAllLines(sidecar.toPath(), java.nio.charset.StandardCharsets.UTF_8)) {
                String[] parts = line.split("\t");
                if (parts.length == 3) {
                    java.util.List<ElidedCtor> list = elidedCtors.computeIfAbsent(
                            parts[0], k -> new java.util.concurrent.CopyOnWriteArrayList<>());
                    boolean dup = false;
                    for (ElidedCtor ec : list) {
                        if (ec.desc.equals(parts[2])) { dup = true; break; }
                    }
                    if (!dup) {
                        list.add(new ElidedCtor(parts[1], parts[2]));
                    }
                }
            }
        } catch (Throwable ignored) {
        }
    }

    private void recordElidedCtor(String subInternal, String supInternal, String desc) {
        java.util.List<ElidedCtor> list = elidedCtors.computeIfAbsent(
                subInternal, k -> new java.util.concurrent.CopyOnWriteArrayList<>());
        for (ElidedCtor ec : list) {
            if (ec.desc.equals(desc)) return;
        }
        list.add(new ElidedCtor(supInternal, desc));
        // Invalidate any stale cached `.class` for `subInternal` so next load synthesizes the elided ctor
        File stale = cacheFileForClass(classCacheRoot, subInternal);
        if (stale.isFile()) {
            stale.delete();
        }
        persistElidedCtors();
    }

    private synchronized void persistElidedCtors() {
        try {
            StringBuilder sb = new StringBuilder();
            for (Map.Entry<String, java.util.List<ElidedCtor>> e : elidedCtors.entrySet()) {
                for (ElidedCtor ec : e.getValue()) {
                    sb.append(e.getKey()).append('\t').append(ec.superInternal).append('\t').append(ec.desc).append('\n');
                }
            }
            writeCacheAtomically(new File(classCacheRoot, "elided_ctors.txt"),
                    sb.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8));
        } catch (Throwable ignored) {
        }
    }

    /**
     * Fixes Android R8/D8 constructor-elision bytecode:
     * On Dalvik/ART, R8 strips trivial `<init>` from subclasses and emits
     * `new-instance v0, LSub; invoke-direct {v0}, LSuper;-><init>(...)`.
     * Standard `dex2jar` `NewTransformer` mis-rewrites that into `new LSuper()` (breaking
     * interfaces/subtypes and triggering `VerifyError: Call to wrong <init>`).
     * Rewriting `invoke-direct LSuper.<init>(...)` -> `LSub.<init>(...)` before IR conversion +
     * synthesizing forwarding constructors restores 100% JVM legality!
     */
    private static final class R8CtorFixingClassVisitor extends DexClassVisitor {
        private final OnDemandDexClassLoader owner;

        R8CtorFixingClassVisitor(DexClassVisitor delegate, OnDemandDexClassLoader owner) {
            super(delegate);
            this.owner = owner;
        }

        @Override
        public DexMethodVisitor visitMethod(int accessFlags, Method method) {
            DexMethodVisitor mv = super.visitMethod(accessFlags, method);
            if (mv == null) return null;
            return new DexMethodVisitor(mv) {
                @Override
                public DexCodeVisitor visitCode() {
                    DexCodeVisitor cv = super.visitCode();
                    if (cv == null) return null;
                    return new DexCodeVisitor(cv) {
                        private final Map<Integer, String> pendingNew = new HashMap<>();

                        @Override
                        public void visitLabel(com.googlecode.d2j.DexLabel label) {
                            pendingNew.clear();
                            super.visitLabel(label);
                        }

                        @Override
                        public void visitJumpStmt(Op op, int a, int b, com.googlecode.d2j.DexLabel label) {
                            pendingNew.clear();
                            super.visitJumpStmt(op, a, b, label);
                        }

                        @Override
                        public void visitTryCatch(com.googlecode.d2j.DexLabel start, com.googlecode.d2j.DexLabel end,
                                com.googlecode.d2j.DexLabel[] handler, String[] type) {
                            pendingNew.clear();
                            super.visitTryCatch(start, end, handler, type);
                        }

                        @Override
                        public void visitPackedSwitchStmt(Op op, int aA, int firstCase, com.googlecode.d2j.DexLabel[] labels) {
                            pendingNew.clear();
                            super.visitPackedSwitchStmt(op, aA, firstCase, labels);
                        }

                        @Override
                        public void visitSparseSwitchStmt(Op op, int ra, int[] cases, com.googlecode.d2j.DexLabel[] labels) {
                            pendingNew.clear();
                            super.visitSparseSwitchStmt(op, ra, cases, labels);
                        }

                        @Override
                        public void visitStmt1R(Op op, int reg) {
                            if (op == Op.MOVE_RESULT || op == Op.MOVE_RESULT_WIDE
                                    || op == Op.MOVE_RESULT_OBJECT || op == Op.MOVE_EXCEPTION) {
                                pendingNew.remove(reg);
                            }
                            super.visitStmt1R(op, reg);
                        }

                        @Override
                        public void visitFieldStmt(Op op, int a, int b, com.googlecode.d2j.Field field) {
                            String n = op.name();
                            if (n.startsWith("IGET") || n.startsWith("SGET")) {
                                pendingNew.remove(a);
                            }
                            super.visitFieldStmt(op, a, b, field);
                        }

                        @Override
                        public void visitStmt3R(Op op, int a, int b, int c) {
                            if (!op.name().startsWith("APUT")) {
                                pendingNew.remove(a);
                            }
                            super.visitStmt3R(op, a, b, c);
                        }

                        @Override
                        public void visitStmt2R1N(Op op, int distReg, int srcReg, int content) {
                            pendingNew.remove(distReg);
                            super.visitStmt2R1N(op, distReg, srcReg, content);
                        }

                        @Override
                        public void visitFilledNewArrayStmt(Op op, int[] args, String type) {
                            pendingNew.clear();
                            super.visitFilledNewArrayStmt(op, args, type);
                        }

                        @Override
                        public void visitTypeStmt(Op op, int a, int b, String type) {
                            if (op == Op.NEW_INSTANCE) {
                                pendingNew.put(a, type);
                            } else {
                                pendingNew.remove(a);
                            }
                            super.visitTypeStmt(op, a, b, type);
                        }

                        @Override
                        public void visitStmt2R(Op op, int a, int b) {
                            if (op == Op.MOVE_OBJECT || op == Op.MOVE_OBJECT_FROM16 || op == Op.MOVE_OBJECT_16) {
                                String t = pendingNew.get(b);
                                if (t != null) pendingNew.put(a, t);
                                else pendingNew.remove(a);
                            } else {
                                pendingNew.remove(a);
                            }
                            super.visitStmt2R(op, a, b);
                        }

                        @Override
                        public void visitConstStmt(Op op, int ra, Object value) {
                            pendingNew.remove(ra);
                            super.visitConstStmt(op, ra, value);
                        }

                        @Override
                        public void visitMethodStmt(Op op, int[] args, Method m) {
                            if ((op == Op.INVOKE_DIRECT || op == Op.INVOKE_DIRECT_RANGE)
                                    && args != null && args.length >= 1
                                    && "<init>".equals(m.getName())) {
                                String allocType = pendingNew.remove(args[0]);
                                if (allocType != null && !allocType.equals(m.getOwner())
                                        && allocType.startsWith("L") && allocType.endsWith(";")
                                        && m.getOwner().startsWith("L") && m.getOwner().endsWith(";")) {
                                    String subInternal = allocType.substring(1, allocType.length() - 1);
                                    String supInternal = m.getOwner().substring(1, m.getOwner().length() - 1);
                                    owner.recordElidedCtor(subInternal, supInternal, m.getDesc());
                                    Method fixed = new Method(allocType, "<init>", m.getParameterTypes(), m.getReturnType());
                                    super.visitMethodStmt(op, args, fixed);
                                    return;
                                }
                            }
                            super.visitMethodStmt(op, args, m);
                        }
                    };
                }
            };
        }
    }

    /** ClassWriter that never throws ClassNotFoundException during frame computation. */
    private static final class SafeClassWriter extends ClassWriter {
        SafeClassWriter(int flags) {
            super(flags);
        }

        @Override
        protected String getCommonSuperClass(String type1, String type2) {
            try {
                return super.getCommonSuperClass(type1, type2);
            } catch (Throwable ignored) {
                return "java/lang/Object";
            }
        }
    }

    /**
     * ASM ClassVisitor applied during DEX -> JVM translation:
     * 1. Redirects `System.load` / `System.loadLibrary` / `Runtime.load*` -> `NativeGuardBridge`
     * 2. Rewrites `ACC_NATIVE` methods into concrete Java shims dispatching to `NativeGuardBridge.invokeNative(...)`
     *    so Android `.so` guards (`FishGuard`, `ftyguard`, etc.) execute transparently via `unidbg` + `Unicorn`!
     */
    static final class GuardRewritingClassVisitor extends ClassVisitor {
        private static final String BRIDGE = "dev/dragonfly/javahost/NativeGuardBridge";
        private static final String LOADER_HELPER = "dev/dragonfly/javahost/OnDemandDexClassLoader";
        private final String archiveSha;
        private final Map<String, java.util.List<ElidedCtor>> elidedCtors;
        private String currentInternalClass = "";
        private String currentSuperClass = "";
        private boolean isInterface = false;
        private final java.util.Set<String> seenInitDescs = new java.util.HashSet<>();

        GuardRewritingClassVisitor(ClassVisitor cv, String archiveSha, Map<String, java.util.List<ElidedCtor>> elidedCtors) {
            super(Opcodes.ASM9, cv);
            this.archiveSha = archiveSha;
            this.elidedCtors = elidedCtors;
        }

        @Override
        public void visit(int version, int access, String name, String signature, String superName, String[] interfaces) {
            this.currentInternalClass = name != null ? name : "";
            this.currentSuperClass = superName != null ? superName : "";
            this.isInterface = (access & Opcodes.ACC_INTERFACE) != 0;
            super.visit(version, access, name, signature, superName, interfaces);
        }

        @Override
        public MethodVisitor visitMethod(int access, String name, String descriptor, String signature, String[] exceptions) {
            if ("<init>".equals(name) && descriptor != null) {
                seenInitDescs.add(descriptor);
            }
            if ((access & Opcodes.ACC_NATIVE) != 0) {
                int nonNativeAccess = access & ~Opcodes.ACC_NATIVE;
                MethodVisitor mv = super.visitMethod(nonNativeAccess, name, descriptor, signature, exceptions);
                emitNativeBridgeBody(mv, (access & Opcodes.ACC_STATIC) != 0, name, descriptor);
                return null;
            }
            MethodVisitor mv = super.visitMethod(access, name, descriptor, signature, exceptions);
            return new MethodVisitor(Opcodes.ASM9, mv) {
                // Tracks dex-translator 2.4.28's IR2JConverter buggy emission sequence:
                //   stage 1: invokestatic *.$d2j$hex$*$decode_*
                //   stage 2: push 0 (destPos)
                //   stage 3: push length
                //   -> invokestatic java/lang/System.arraycopy (with src/dest swapped!)
                private int d2jHexCopyStage = 0;

                private void advanceIfIntPush() {
                    if (d2jHexCopyStage == 1) d2jHexCopyStage = 2;
                    else if (d2jHexCopyStage == 2) d2jHexCopyStage = 3;
                    else d2jHexCopyStage = 0;
                }

                @Override
                public void visitInsn(int opcode) {
                    if (opcode >= Opcodes.ICONST_M1 && opcode <= Opcodes.ICONST_5) {
                        advanceIfIntPush();
                    } else {
                        d2jHexCopyStage = 0;
                    }
                    super.visitInsn(opcode);
                }

                @Override
                public void visitIntInsn(int opcode, int operand) {
                    if (opcode == Opcodes.BIPUSH || opcode == Opcodes.SIPUSH) {
                        advanceIfIntPush();
                    } else {
                        d2jHexCopyStage = 0;
                    }
                    super.visitIntInsn(opcode, operand);
                }

                @Override
                public void visitLdcInsn(Object value) {
                    if (value instanceof Integer) {
                        advanceIfIntPush();
                    } else {
                        d2jHexCopyStage = 0;
                    }
                    super.visitLdcInsn(value);
                }

                @Override
                public void visitVarInsn(int opcode, int varIndex) {
                    d2jHexCopyStage = 0;
                    super.visitVarInsn(opcode, varIndex);
                }

                @Override
                public void visitTypeInsn(int opcode, String type) {
                    d2jHexCopyStage = 0;
                    super.visitTypeInsn(opcode, type);
                }

                @Override
                public void visitFieldInsn(int opcode, String owner, String fName, String fDesc) {
                    d2jHexCopyStage = 0;
                    super.visitFieldInsn(opcode, owner, fName, fDesc);
                }

                @Override
                public void visitJumpInsn(int opcode, org.objectweb.asm.Label label) {
                    d2jHexCopyStage = 0;
                    super.visitJumpInsn(opcode, label);
                }

                @Override
                public void visitLabel(org.objectweb.asm.Label label) {
                    d2jHexCopyStage = 0;
                    super.visitLabel(label);
                }

                @Override
                public void visitIincInsn(int varIndex, int increment) {
                    d2jHexCopyStage = 0;
                    super.visitIincInsn(varIndex, increment);
                }

                @Override
                public void visitInvokeDynamicInsn(String n, String d, org.objectweb.asm.Handle h, Object... args) {
                    d2jHexCopyStage = 0;
                    super.visitInvokeDynamicInsn(n, d, h, args);
                }

                @Override
                public void visitTableSwitchInsn(int min, int max, org.objectweb.asm.Label dflt, org.objectweb.asm.Label... labels) {
                    d2jHexCopyStage = 0;
                    super.visitTableSwitchInsn(min, max, dflt, labels);
                }

                @Override
                public void visitLookupSwitchInsn(org.objectweb.asm.Label dflt, int[] keys, org.objectweb.asm.Label[] labels) {
                    d2jHexCopyStage = 0;
                    super.visitLookupSwitchInsn(dflt, keys, labels);
                }

                @Override
                public void visitMultiANewArrayInsn(String desc, int numDimensions) {
                    d2jHexCopyStage = 0;
                    super.visitMultiANewArrayInsn(desc, numDimensions);
                }

                @Override
                public void visitMethodInsn(int opcode, String owner, String mName, String mDesc, boolean isInterface) {
                    int stage = d2jHexCopyStage;
                    d2jHexCopyStage = 0;
                    if (opcode == Opcodes.INVOKESTATIC
                            && mName != null
                            && mName.startsWith("$d2j$hex$")
                            && mName.contains("$decode_")) {
                        d2jHexCopyStage = 1;
                        super.visitMethodInsn(opcode, owner, mName, mDesc, isInterface);
                        return;
                    }
                    if (stage == 3
                            && opcode == Opcodes.INVOKESTATIC
                            && "java/lang/System".equals(owner)
                            && "arraycopy".equals(mName)
                            && "(Ljava/lang/Object;ILjava/lang/Object;II)V".equals(mDesc)) {
                        super.visitMethodInsn(Opcodes.INVOKESTATIC, LOADER_HELPER, "fixD2jArrayCopy", mDesc, false);
                        return;
                    }
                    if (opcode == Opcodes.INVOKESTATIC && "javax/crypto/Cipher".equals(owner) && "getInstance".equals(mName)) {
                        if ("(Ljava/lang/String;)Ljavax/crypto/Cipher;".equals(mDesc)
                                || "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/Cipher;".equals(mDesc)
                                || "(Ljava/lang/String;Ljava/security/Provider;)Ljavax/crypto/Cipher;".equals(mDesc)) {
                            super.visitMethodInsn(Opcodes.INVOKESTATIC, LOADER_HELPER, "getCipher", mDesc, false);
                            return;
                        }
                    }
                    if (opcode == Opcodes.INVOKESTATIC && "java/lang/System".equals(owner)
                            && ("load".equals(mName) || "loadLibrary".equals(mName))
                            && "(Ljava/lang/String;)V".equals(mDesc)) {
                        super.visitLdcInsn(archiveSha);
                        super.visitMethodInsn(Opcodes.INVOKESTATIC, BRIDGE,
                                "load".equals(mName) ? "systemLoad" : "systemLoadLibrary",
                                "(Ljava/lang/String;Ljava/lang/String;)V", false);
                        return;
                    }
                    if (opcode == Opcodes.INVOKEVIRTUAL && "java/lang/Runtime".equals(owner)
                            && ("load".equals(mName) || "loadLibrary".equals(mName))
                            && "(Ljava/lang/String;)V".equals(mDesc)) {
                        super.visitLdcInsn(archiveSha);
                        super.visitMethodInsn(Opcodes.INVOKESTATIC, BRIDGE,
                                "load".equals(mName) ? "runtimeLoad" : "runtimeLoadLibrary",
                                "(Ljava/lang/Runtime;Ljava/lang/String;Ljava/lang/String;)V", false);
                        return;
                    }
                    super.visitMethodInsn(opcode, owner, mName, mDesc, isInterface);
                }
            };
        }

        @Override
        public void visitEnd() {
            // Pair with R8CtorFixingClassVisitor: synthesize forwarding `<init>` constructors elided by R8!
            if (!isInterface) {
                if (!seenInitDescs.contains("()V") && "java/lang/Object".equals(currentSuperClass)) {
                    emitForwardingCtor("java/lang/Object", "()V");
                    seenInitDescs.add("()V");
                }
                java.util.List<ElidedCtor> recorded = elidedCtors != null ? elidedCtors.get(currentInternalClass) : null;
                if (recorded != null) {
                    for (ElidedCtor ec : recorded) {
                        if (seenInitDescs.add(ec.desc)) {
                            emitForwardingCtor(ec.superInternal, ec.desc);
                        }
                    }
                }
            }
            super.visitEnd();
        }

        private void emitForwardingCtor(String superInternal, String desc) {
            MethodVisitor mv = super.visitMethod(Opcodes.ACC_PUBLIC, "<init>", desc, null, null);
            if (mv == null) return;
            mv.visitCode();
            mv.visitVarInsn(Opcodes.ALOAD, 0);
            Type[] argTypes = Type.getArgumentTypes(desc);
            int slot = 1;
            for (Type t : argTypes) {
                mv.visitVarInsn(t.getOpcode(Opcodes.ILOAD), slot);
                slot += t.getSize();
            }
            mv.visitMethodInsn(Opcodes.INVOKESPECIAL, superInternal, "<init>", desc, false);
            mv.visitInsn(Opcodes.RETURN);
            mv.visitMaxs(slot + 1, slot + 1);
            mv.visitEnd();
        }

        private void emitNativeBridgeBody(MethodVisitor mv, boolean isStatic, String methodName, String descriptor) {
            Type[] argTypes = Type.getArgumentTypes(descriptor);
            Type retType = Type.getReturnType(descriptor);

            mv.visitCode();
            mv.visitLdcInsn(archiveSha);
            mv.visitLdcInsn(currentInternalClass);
            mv.visitLdcInsn(methodName);
            mv.visitLdcInsn(descriptor);
            if (isStatic) {
                mv.visitInsn(Opcodes.ACONST_NULL);
            } else {
                mv.visitVarInsn(Opcodes.ALOAD, 0);
            }
            // Build Object[argTypes.length]
            mv.visitIntInsn(Opcodes.SIPUSH, argTypes.length);
            mv.visitTypeInsn(Opcodes.ANEWARRAY, "java/lang/Object");

            int localSlot = isStatic ? 0 : 1;
            for (int i = 0; i < argTypes.length; i++) {
                Type t = argTypes[i];
                mv.visitInsn(Opcodes.DUP);
                mv.visitIntInsn(Opcodes.SIPUSH, i);
                loadAndBox(mv, t, localSlot);
                mv.visitInsn(Opcodes.AASTORE);
                localSlot += t.getSize();
            }

            mv.visitMethodInsn(Opcodes.INVOKESTATIC, BRIDGE, "invokeNative",
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
                    false);

            unboxAndReturn(mv, retType);
            mv.visitMaxs(0, 0);
            mv.visitEnd();
        }

        private static void loadAndBox(MethodVisitor mv, Type t, int slot) {
            switch (t.getSort()) {
                case Type.BOOLEAN -> {
                    mv.visitVarInsn(Opcodes.ILOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;", false);
                }
                case Type.BYTE -> {
                    mv.visitVarInsn(Opcodes.ILOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Byte", "valueOf", "(B)Ljava/lang/Byte;", false);
                }
                case Type.CHAR -> {
                    mv.visitVarInsn(Opcodes.ILOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Character", "valueOf", "(C)Ljava/lang/Character;", false);
                }
                case Type.SHORT -> {
                    mv.visitVarInsn(Opcodes.ILOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Short", "valueOf", "(S)Ljava/lang/Short;", false);
                }
                case Type.INT -> {
                    mv.visitVarInsn(Opcodes.ILOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;", false);
                }
                case Type.LONG -> {
                    mv.visitVarInsn(Opcodes.LLOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Long", "valueOf", "(J)Ljava/lang/Long;", false);
                }
                case Type.FLOAT -> {
                    mv.visitVarInsn(Opcodes.FLOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Float", "valueOf", "(F)Ljava/lang/Float;", false);
                }
                case Type.DOUBLE -> {
                    mv.visitVarInsn(Opcodes.DLOAD, slot);
                    mv.visitMethodInsn(Opcodes.INVOKESTATIC, "java/lang/Double", "valueOf", "(D)Ljava/lang/Double;", false);
                }
                default -> mv.visitVarInsn(Opcodes.ALOAD, slot);
            }
        }

        private static void unboxAndReturn(MethodVisitor mv, Type ret) {
            switch (ret.getSort()) {
                case Type.VOID -> {
                    mv.visitInsn(Opcodes.POP);
                    mv.visitInsn(Opcodes.RETURN);
                }
                case Type.BOOLEAN -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Boolean");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Boolean", "booleanValue", "()Z", false);
                    mv.visitInsn(Opcodes.IRETURN);
                }
                case Type.BYTE -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Number");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Number", "byteValue", "()B", false);
                    mv.visitInsn(Opcodes.IRETURN);
                }
                case Type.CHAR -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Character");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Character", "charValue", "()C", false);
                    mv.visitInsn(Opcodes.IRETURN);
                }
                case Type.SHORT -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Number");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Number", "shortValue", "()S", false);
                    mv.visitInsn(Opcodes.IRETURN);
                }
                case Type.INT -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Number");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Number", "intValue", "()I", false);
                    mv.visitInsn(Opcodes.IRETURN);
                }
                case Type.LONG -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Number");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Number", "longValue", "()J", false);
                    mv.visitInsn(Opcodes.LRETURN);
                }
                case Type.FLOAT -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Number");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Number", "floatValue", "()F", false);
                    mv.visitInsn(Opcodes.FRETURN);
                }
                case Type.DOUBLE -> {
                    mv.visitTypeInsn(Opcodes.CHECKCAST, "java/lang/Number");
                    mv.visitMethodInsn(Opcodes.INVOKEVIRTUAL, "java/lang/Number", "doubleValue", "()D", false);
                    mv.visitInsn(Opcodes.DRETURN);
                }
                default -> {
                    String internal = ret.getInternalName();
                    if (!"java/lang/Object".equals(internal)) {
                        mv.visitTypeInsn(Opcodes.CHECKCAST, internal);
                    }
                    mv.visitInsn(Opcodes.ARETURN);
                }
            }
        }
    }
}
