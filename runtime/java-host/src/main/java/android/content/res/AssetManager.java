package android.content.res;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public class AssetManager {
    private final Map<String, byte[]> virtualAssets = new ConcurrentHashMap<>();
    private File assetsDir;

    public AssetManager() {}

    public AssetManager(File assetsDir) {
        this.assetsDir = assetsDir;
    }

    public void registerAsset(String path, byte[] data) {
        if (path != null && data != null) {
            virtualAssets.put(path.replace('\\', '/'), data);
        }
    }

    public InputStream open(String fileName) throws IOException {
        String key = fileName != null ? fileName.replace('\\', '/') : "";
        byte[] v = virtualAssets.get(key);
        if (v != null) return new ByteArrayInputStream(v);
        if (assetsDir != null) {
            File f = new File(assetsDir, key);
            if (f.isFile()) return new FileInputStream(f);
        }
        throw new FileNotFoundException("Asset not found: " + fileName);
    }

    public String[] list(String path) throws IOException {
        if (assetsDir != null) {
            File dir = (path == null || path.isEmpty()) ? assetsDir : new File(assetsDir, path);
            String[] names = dir.list();
            if (names != null) return names;
        }
        return new String[0];
    }
}
