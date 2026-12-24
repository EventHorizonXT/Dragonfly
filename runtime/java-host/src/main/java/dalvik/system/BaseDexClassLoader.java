package dalvik.system;

import java.io.File;
import java.io.IOException;
import java.nio.ByteBuffer;

import dev.dragonfly.javahost.JarSpecDownloader;
import dev.dragonfly.javahost.NativeGuardBridge;
import dev.dragonfly.javahost.OnDemandDexClassLoader;

/**
 * Android `dalvik.system.BaseDexClassLoader` shim backed directly by Dragonfly's
 * memory-mapped `OnDemandDexClassLoader` so multi-stage encrypted spider loaders
 * (e.g. `ftyshinidie.guard`, `FishGuard`, `pg`, `ok`) load their decrypted inner DEX
 * seamlessly on macOS, Windows, AND iOS/iPadOS!
 */
public class BaseDexClassLoader extends ClassLoader {
    private final OnDemandDexClassLoader delegate;

    public BaseDexClassLoader(String dexPath, File optimizedDirectory, String librarySearchPath, ClassLoader parent) {
        super(parent);
        this.delegate = createFromPath(dexPath, parent);
        registerChildBridge(this.delegate, parent);
    }

    protected BaseDexClassLoader(ByteBuffer[] dexBuffers, ClassLoader parent) {
        super(parent);
        this.delegate = createFromBuffers(dexBuffers, parent);
        registerChildBridge(this.delegate, parent);
    }

    private static void registerChildBridge(OnDemandDexClassLoader child, ClassLoader parent) {
        if (child == null) return;
        NativeGuardBridge.registerClassLoader(child.getJarSha256(), child);
        ClassLoader cur = parent;
        while (cur != null) {
            if (cur instanceof OnDemandDexClassLoader parentLoader) {
                NativeGuardBridge.aliasArchive(child.getJarSha256(), parentLoader.getJarSha256());
                break;
            }
            if (cur instanceof BaseDexClassLoader b && b.delegate != null) {
                NativeGuardBridge.aliasArchive(child.getJarSha256(), b.delegate.getJarSha256());
                break;
            }
            cur = cur.getParent();
        }
    }

    private static OnDemandDexClassLoader createFromPath(String dexPath, ClassLoader parent) {
        if (dexPath == null || dexPath.trim().isEmpty()) return null;
        String first = dexPath.split(File.pathSeparator)[0].trim();
        File f = new File(first);
        if (!f.isFile()) return null;
        try {
            byte[] bytes = java.nio.file.Files.readAllBytes(f.toPath());
            String sha = JarSpecDownloader.sha256Hex(bytes);
            return new OnDemandDexClassLoader(f, sha, parent != null ? parent : BaseDexClassLoader.class.getClassLoader());
        } catch (Throwable t) {
            System.err.println("[BaseDexClassLoader] Failed opening " + dexPath + ": " + t);
            return null;
        }
    }

    private static OnDemandDexClassLoader createFromBuffers(ByteBuffer[] dexBuffers, ClassLoader parent) {
        if (dexBuffers == null || dexBuffers.length == 0) return null;
        try {
            byte[][] raw = new byte[dexBuffers.length][];
            for (int i = 0; i < dexBuffers.length; i++) {
                ByteBuffer dup = dexBuffers[i].duplicate();
                byte[] b = new byte[dup.remaining()];
                dup.get(b);
                raw[i] = b;
            }
            return new OnDemandDexClassLoader(raw, parent != null ? parent : BaseDexClassLoader.class.getClassLoader());
        } catch (IOException t) {
            System.err.println("[BaseDexClassLoader] Failed opening in-memory DEX: " + t);
            return null;
        }
    }

    @Override
    protected Class<?> findClass(String name) throws ClassNotFoundException {
        String normalized = name != null ? name.replace('/', '.') : null;
        if (delegate != null && normalized != null) {
            return delegate.loadClass(normalized);
        }
        throw new ClassNotFoundException(name);
    }

    @Override
    public Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        String normalized = name != null ? name.replace('/', '.') : null;
        if (delegate != null && normalized != null) {
            return delegate.loadClass(normalized);
        }
        return super.loadClass(normalized != null ? normalized : name, resolve);
    }

    public String findLibrary(String name) {
        if (delegate != null) {
            File f = delegate.findNativeLib(name);
            if (f != null) return f.getAbsolutePath();
        }
        return null;
    }
}
