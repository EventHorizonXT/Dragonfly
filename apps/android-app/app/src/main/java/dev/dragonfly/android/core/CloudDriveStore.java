package dev.dragonfly.android.core;

import android.content.Context;
import android.os.Build;
import android.util.Log;

import org.json.JSONObject;

import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;

/**
 * Unified TVBox / FongMi / PG / OK-Cat Cloud-Drive Credential Store.
 *
 * Pre-configures Quark (夸克), UC, Aliyun (阿里云盘), 115, Baidu (百度), TianYi (天翼),
 * 123 Cloud, and Bilibili cookies/tokens in SQLite KV, materializes all standard
 * TVBox files (`quark_cookie.txt`, `uc_cookie.txt`, `token.txt`, `tokenm.json`, etc.)
 * into app storage & `TV/`/`TVBox/` subdirectories, serves `http://127.0.0.1:9978/file/...`,
 * and enriches JSON spider `ext` payloads automatically.
 */
public final class CloudDriveStore {
    private static final String TAG = "CloudDriveStore";
    private static final CloudDriveStore INSTANCE = new CloudDriveStore();

    public static final String KV_QUARK = "cloud_quark_cookie";
    public static final String KV_UC = "cloud_uc_cookie";
    public static final String KV_ALI_TOKEN = "cloud_ali_token";
    public static final String KV_ALI_OPEN = "cloud_ali_open_token";
    public static final String KV_115 = "cloud_115_cookie";
    public static final String KV_BAIDU = "cloud_baidu_cookie";
    public static final String KV_TIANYI = "cloud_tianyi_cookie";
    public static final String KV_123 = "cloud_123_cookie";
    public static final String KV_BILI = "cloud_bili_cookie";

    public static final class Config {
        public String quarkCookie = "";
        public String ucCookie = "";
        public String aliToken = "";
        public String aliOpenToken = "";
        public String cookie115 = "";
        public String baiduCookie = "";
        public String tianyiCookie = "";
        public String cookie123 = "";
        public String biliCookie = "";

        public int configuredCount() {
            int n = 0;
            if (!quarkCookie.isEmpty()) n++;
            if (!ucCookie.isEmpty()) n++;
            if (!aliToken.isEmpty() || !aliOpenToken.isEmpty()) n++;
            if (!cookie115.isEmpty()) n++;
            if (!baiduCookie.isEmpty()) n++;
            if (!tianyiCookie.isEmpty()) n++;
            if (!cookie123.isEmpty()) n++;
            if (!biliCookie.isEmpty()) n++;
            return n;
        }
    }

    @FunctionalInterface
    public interface KvBatchWriter {
        boolean writeBatch(Map<String, String> entries);
    }

    private volatile Config cached = new Config();
    private volatile Context appContext;
    private volatile KvBatchWriter kvBatchWriter = CoreBridge::setKvBatchSync;

    private CloudDriveStore() {
    }

    public static CloudDriveStore get() {
        return INSTANCE;
    }

    /** Test seam for unit-testing atomic multi-key SQLite batch writes without loading JNI native libs. */
    public synchronized void setKvBatchWriterForTesting(KvBatchWriter writer, Config initialCache) {
        this.kvBatchWriter = writer != null ? writer : CoreBridge::setKvBatchSync;
        if (initialCache != null) {
            this.cached = initialCache;
        }
    }

    public Config getCached() {
        return cached;
    }

    public synchronized Config loadFromStorage(Context ctx) {
        if (ctx != null) appContext = ctx.getApplicationContext();
        Config c = new Config();
        c.quarkCookie = safeKv(KV_QUARK);
        c.ucCookie = safeKv(KV_UC);
        c.aliToken = safeKv(KV_ALI_TOKEN);
        c.aliOpenToken = safeKv(KV_ALI_OPEN);
        c.cookie115 = safeKv(KV_115);
        c.baiduCookie = safeKv(KV_BAIDU);
        c.tianyiCookie = safeKv(KV_TIANYI);
        c.cookie123 = safeKv(KV_123);
        c.biliCookie = safeKv(KV_BILI);
        cached = c;
        if (appContext != null) {
            syncFilesToDisk(appContext, c);
        }
        return c;
    }

    public synchronized boolean mergeAndSave(Context ctx, Config incoming, boolean replaceAll) {
        if (ctx != null) appContext = ctx.getApplicationContext();
        Config cur = cached != null ? cached : new Config();
        Config next = new Config();
        next.quarkCookie = replaceAll ? trimOrEmpty(incoming.quarkCookie) : pickOrKeep(incoming.quarkCookie, cur.quarkCookie);
        next.ucCookie = replaceAll ? trimOrEmpty(incoming.ucCookie) : pickOrKeep(incoming.ucCookie, cur.ucCookie);
        next.aliToken = replaceAll ? trimOrEmpty(incoming.aliToken) : pickOrKeep(incoming.aliToken, cur.aliToken);
        next.aliOpenToken = replaceAll ? trimOrEmpty(incoming.aliOpenToken) : pickOrKeep(incoming.aliOpenToken, cur.aliOpenToken);
        next.cookie115 = replaceAll ? trimOrEmpty(incoming.cookie115) : pickOrKeep(incoming.cookie115, cur.cookie115);
        next.baiduCookie = replaceAll ? trimOrEmpty(incoming.baiduCookie) : pickOrKeep(incoming.baiduCookie, cur.baiduCookie);
        next.tianyiCookie = replaceAll ? trimOrEmpty(incoming.tianyiCookie) : pickOrKeep(incoming.tianyiCookie, cur.tianyiCookie);
        next.cookie123 = replaceAll ? trimOrEmpty(incoming.cookie123) : pickOrKeep(incoming.cookie123, cur.cookie123);
        next.biliCookie = replaceAll ? trimOrEmpty(incoming.biliCookie) : pickOrKeep(incoming.biliCookie, cur.biliCookie);
        return save(ctx, next);
    }

    private static String pickOrKeep(String incoming, String existing) {
        String t = trimOrEmpty(incoming);
        return t.isEmpty() ? trimOrEmpty(existing) : t;
    }

    public synchronized boolean save(Context ctx, Config c) {
        if (ctx != null) appContext = ctx.getApplicationContext();
        Config clean = new Config();
        clean.quarkCookie = trimOrEmpty(c.quarkCookie);
        clean.ucCookie = trimOrEmpty(c.ucCookie);
        clean.aliToken = trimOrEmpty(c.aliToken);
        clean.aliOpenToken = trimOrEmpty(c.aliOpenToken);
        clean.cookie115 = trimOrEmpty(c.cookie115);
        clean.baiduCookie = trimOrEmpty(c.baiduCookie);
        clean.tianyiCookie = trimOrEmpty(c.tianyiCookie);
        clean.cookie123 = trimOrEmpty(c.cookie123);
        clean.biliCookie = trimOrEmpty(c.biliCookie);

        Map<String, String> batch = new LinkedHashMap<>();
        batch.put(KV_QUARK, clean.quarkCookie);
        batch.put(KV_UC, clean.ucCookie);
        batch.put(KV_ALI_TOKEN, clean.aliToken);
        batch.put(KV_ALI_OPEN, clean.aliOpenToken);
        batch.put(KV_115, clean.cookie115);
        batch.put(KV_BAIDU, clean.baiduCookie);
        batch.put(KV_TIANYI, clean.tianyiCookie);
        batch.put(KV_123, clean.cookie123);
        batch.put(KV_BILI, clean.biliCookie);
        if (!kvBatchWriter.writeBatch(batch)) {
            return false;
        }

        cached = clean;
        if (appContext != null) {
            syncFilesToDisk(appContext, clean);
        }
        return true;
    }

    /**
     * Atomically persists a single QR-logged-in provider credential on top of the committed store
     * state in a single SQLite transaction under the store lock. For Aliyun Drive, commits the
     * new Refresh Token and clears any stale Open Token inside the exact same transaction.
     */
    public synchronized boolean updateProviderCredential(
            Context ctx, CloudQrLogin.Provider provider, String rawCredential) {
        if (ctx != null) appContext = ctx.getApplicationContext();
        String val = trimOrEmpty(rawCredential);
        Config cur = cached != null ? cached : new Config();
        Config next = new Config();
        next.quarkCookie = cur.quarkCookie;
        next.ucCookie = cur.ucCookie;
        next.aliToken = cur.aliToken;
        next.aliOpenToken = cur.aliOpenToken;
        next.cookie115 = cur.cookie115;
        next.baiduCookie = cur.baiduCookie;
        next.tianyiCookie = cur.tianyiCookie;
        next.cookie123 = cur.cookie123;
        next.biliCookie = cur.biliCookie;

        Map<String, String> batch = new LinkedHashMap<>();
        switch (provider) {
            case QUARK:
                next.quarkCookie = val;
                batch.put(KV_QUARK, val);
                break;
            case UC:
                next.ucCookie = val;
                batch.put(KV_UC, val);
                break;
            case ALI:
                next.aliToken = val;
                next.aliOpenToken = "";
                batch.put(KV_ALI_TOKEN, val);
                batch.put(KV_ALI_OPEN, "");
                break;
            case PAN115:
                next.cookie115 = val;
                batch.put(KV_115, val);
                break;
            case BILI:
                next.biliCookie = val;
                batch.put(KV_BILI, val);
                break;
            default:
                return false;
        }
        if (!kvBatchWriter.writeBatch(batch)) {
            return false;
        }
        cached = next;
        if (appContext != null) {
            syncFilesToDisk(appContext, next);
        }
        return true;
    }

    /**
     * Builds the PG / OK-Cat / FongMi compatible `tokenm.json` / `tokentm.json` payload.
     */
    public static String buildTokenmJson(Config c) {
        try {
            JSONObject obj = new JSONObject();
            obj.put("token", c.aliToken);
            obj.put("open_token", c.aliOpenToken);
            obj.put("quark_cookie", c.quarkCookie);
            obj.put("uc_cookie", c.ucCookie);
            obj.put("115_cookie", c.cookie115);
            obj.put("baidu_cookie", c.baiduCookie);
            obj.put("tianyi_cookie", c.tianyiCookie);
            obj.put("pan123_cookie", c.cookie123);
            obj.put("bili_cookie", c.biliCookie);
            obj.put("thread_limit", 32);
            obj.put("vip_thread_limit", 32);
            obj.put("quark_thread_limit", 32);
            obj.put("uc_thread_limit", 32);
            obj.put("chunk_size", 2048);
            obj.put("is_vip", true);
            obj.put("quark_is_vip", !c.quarkCookie.isEmpty());
            obj.put("uc_is_vip", !c.ucCookie.isEmpty());
            obj.put("danmu", true);
            return obj.toString(2);
        } catch (Throwable ignored) {
            return "{}";
        }
    }

    /**
     * Resolves a virtual `/file/<relPath>` request from TVBox JAR spiders (`http://127.0.0.1:9978/file/...`).
     * Supports all well-known Quark/UC/Ali/115/Baidu/TianYi/123/Bili filenames & `tokenm.json`,
     * plus safe fallback to materialized files under app storage.
     */
    public static byte[] resolveVirtualFile(Config c, String relPath) {
        if (relPath == null || relPath.trim().isEmpty()) return null;
        String norm = relPath.replace('\\', '/').trim();
        while (norm.startsWith("/")) norm = norm.substring(1);
        if (norm.contains("..")) return null;

        int slash = norm.lastIndexOf('/');
        String base = (slash >= 0 ? norm.substring(slash + 1) : norm).toLowerCase(Locale.ROOT);

        if ("tokenm.json".equals(base) || "tokentm.json".equals(base)) {
            return buildTokenmJson(c).getBytes(StandardCharsets.UTF_8);
        }
        String textVal = matchCredentialByFilename(c, base);
        if (textVal != null && !textVal.isEmpty()) {
            return textVal.getBytes(StandardCharsets.UTF_8);
        }
        return null;
    }

    public byte[] resolveFileRequest(String relPath) {
        byte[] virtual = resolveVirtualFile(cached, relPath);
        if (virtual != null) return virtual;

        Context ctx = appContext;
        if (ctx == null || relPath == null) return null;
        String norm = relPath.replace('\\', '/').trim();
        while (norm.startsWith("/")) norm = norm.substring(1);
        if (norm.isEmpty() || norm.contains("..")) return null;

        File privateBase = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP && ctx.getNoBackupFilesDir() != null)
                ? ctx.getNoBackupFilesDir()
                : ctx.getFilesDir();
        File[] roots = new File[]{
                privateBase,
                new File(privateBase, "TV"),
                new File(privateBase, "TVBox"),
                ctx.getFilesDir(),
                new File(ctx.getFilesDir(), "TV"),
                new File(ctx.getFilesDir(), "TVBox")
        };
        for (File root : roots) {
            if (root == null) continue;
            File candidate = new File(root, norm);
            if (candidate.isFile() && candidate.length() <= 4 * 1024 * 1024) {
                try (FileInputStream fis = new FileInputStream(candidate)) {
                    byte[] data = new byte[(int) candidate.length()];
                    int read = 0;
                    while (read < data.length) {
                        int n = fis.read(data, read, data.length - read);
                        if (n <= 0) break;
                        read += n;
                    }
                    return data;
                } catch (Throwable ignored) {
                }
            }
        }
        return null;
    }

    private static String matchCredentialByFilename(Config c, String base) {
        switch (base) {
            case "quark_cookie.txt":
            case "quark_cookie":
            case "quark.txt":
            case "quarkcookie.txt":
                return c.quarkCookie;
            case "uc_cookie.txt":
            case "uc_cookie":
            case "uc.txt":
            case "uc_token_cookie.txt":
            case "uccookie.txt":
                return c.ucCookie;
            case "token.txt":
            case "ali_token.txt":
            case "alitoken.txt":
            case "aliyuntoken.txt":
                return c.aliToken;
            case "open_token.txt":
            case "ali_open_token.txt":
            case "opentoken.txt":
                return c.aliOpenToken;
            case "115_cookie.txt":
            case "115_cookie":
            case "115.txt":
            case "ali2115.txt":
                return c.cookie115;
            case "baidu_cookie.txt":
            case "baidu_cookie":
            case "baidu.txt":
                return c.baiduCookie;
            case "tianyi_cookie.txt":
            case "tianyi_cookie":
            case "tianyi.txt":
                return c.tianyiCookie;
            case "123_cookie.txt":
            case "123_cookie":
            case "123.txt":
            case "pan123.txt":
                return c.cookie123;
            case "bili_cookie.txt":
            case "bili_cookie":
            case "bili.txt":
                return c.biliCookie;
            default:
                return null;
        }
    }

    /**
     * Enriches JSON `ext` parameters passed to JAR spiders (`sp.init(ctx, ext)`) so any
     * empty or `file://` cloud-drive cookie/token keys automatically receive pre-configured values.
     */
    public static String enrichSpiderExt(Config c, String rawExt) {
        if (rawExt == null) return "";
        String trimmed = rawExt.trim();
        if (trimmed.isEmpty() || c.configuredCount() == 0) return rawExt;
        if (trimmed.startsWith("file://")) {
            String path = trimmed.substring("file://".length());
            byte[] resolved = resolveVirtualFile(c, path);
            if (resolved != null && resolved.length > 0) {
                return new String(resolved, StandardCharsets.UTF_8);
            }
            return rawExt;
        }
        if (!trimmed.startsWith("{")) return rawExt;
        try {
            JSONObject obj = new JSONObject(trimmed);
            boolean changed = false;
            changed |= injectIfBlankOrFile(obj, "quark_cookie", c.quarkCookie);
            changed |= injectIfBlankOrFile(obj, "quarkCookie", c.quarkCookie);
            changed |= injectIfBlankOrFile(obj, "uc_cookie", c.ucCookie);
            changed |= injectIfBlankOrFile(obj, "ucCookie", c.ucCookie);
            changed |= injectIfBlankOrFile(obj, "token", c.aliToken);
            changed |= injectIfBlankOrFile(obj, "ali_token", c.aliToken);
            changed |= injectIfBlankOrFile(obj, "open_token", c.aliOpenToken);
            changed |= injectIfBlankOrFile(obj, "115_cookie", c.cookie115);
            changed |= injectIfBlankOrFile(obj, "baidu_cookie", c.baiduCookie);
            changed |= injectIfBlankOrFile(obj, "tianyi_cookie", c.tianyiCookie);
            changed |= injectIfBlankOrFile(obj, "pan123_cookie", c.cookie123);
            changed |= injectIfBlankOrFile(obj, "bili_cookie", c.biliCookie);
            return changed ? obj.toString() : rawExt;
        } catch (Throwable ignored) {
            return rawExt;
        }
    }

    public String enrichSpiderExt(String rawExt) {
        return enrichSpiderExt(cached, rawExt);
    }

    private static boolean injectIfBlankOrFile(JSONObject obj, String key, String value) {
        if (value == null || value.isEmpty() || !obj.has(key)) return false;
        String cur = obj.optString(key, "").trim();
        if (cur.isEmpty() || cur.startsWith("file://") || cur.contains("127.0.0.1:9978/file/")) {
            try {
                obj.put(key, value);
                return true;
            } catch (Throwable ignored) {
            }
        }
        return false;
    }

    private void syncFilesToDisk(Context ctx, Config c) {
        try {
            Map<String, String> files = new HashMap<>();
            files.put("quark_cookie.txt", c.quarkCookie);
            files.put("quark_cookie", c.quarkCookie);
            files.put("quark.txt", c.quarkCookie);
            files.put("uc_cookie.txt", c.ucCookie);
            files.put("uc_cookie", c.ucCookie);
            files.put("uc.txt", c.ucCookie);
            files.put("uc_token_cookie.txt", c.ucCookie);
            files.put("token.txt", c.aliToken);
            files.put("ali_token.txt", c.aliToken);
            files.put("open_token.txt", c.aliOpenToken);
            files.put("115_cookie.txt", c.cookie115);
            files.put("115.txt", c.cookie115);
            files.put("baidu_cookie.txt", c.baiduCookie);
            files.put("tianyi_cookie.txt", c.tianyiCookie);
            files.put("123_cookie.txt", c.cookie123);
            files.put("bili_cookie.txt", c.biliCookie);
            String tokenm = buildTokenmJson(c);
            files.put("tokenm.json", tokenm);
            files.put("tokentm.json", tokenm);

            // Restrict compatibility files strictly to private no-backup storage; never write
            // plaintext credentials to shared external storage and purge any legacy external copies.
            File privateBase = (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP
                    && ctx.getNoBackupFilesDir() != null)
                    ? ctx.getNoBackupFilesDir()
                    : ctx.getFilesDir();
            File[] dirs = new File[]{
                    privateBase,
                    new File(privateBase, "TV"),
                    new File(privateBase, "TVBox"),
                    new File(privateBase, "tvbox"),
                    new File(privateBase, "tvbox/lib")
            };
            for (File dir : dirs) {
                if (dir == null) continue;
                if (!dir.exists()) //noinspection ResultOfMethodCallIgnored
                    dir.mkdirs();
                for (Map.Entry<String, String> e : files.entrySet()) {
                    File f = new File(dir, e.getKey());
                    boolean isJson = e.getKey().endsWith(".json");
                    if (!isJson && (e.getValue() == null || e.getValue().isEmpty())) {
                        if (f.exists()) //noinspection ResultOfMethodCallIgnored
                            f.delete();
                        continue;
                    }
                    try (FileOutputStream fos = new FileOutputStream(f)) {
                        fos.write(e.getValue().getBytes(StandardCharsets.UTF_8));
                    } catch (Throwable ignored) {
                    }
                }
            }
            // Actively purge legacy external & backup-eligible plaintext copies from older builds.
            File[] legacyDirs = new File[]{
                    ctx.getExternalFilesDir("TV"),
                    ctx.getExternalFilesDir("TVBox"),
                    ctx.getFilesDir(),
                    new File(ctx.getFilesDir(), "TV"),
                    new File(ctx.getFilesDir(), "TVBox"),
                    new File(ctx.getFilesDir(), "tvbox"),
                    new File(ctx.getFilesDir(), "tvbox/lib")
            };
            for (File ldir : legacyDirs) {
                if (ldir == null || ldir.equals(privateBase)) continue;
                if (ldir.getAbsolutePath().startsWith(privateBase.getAbsolutePath())) continue;
                for (String name : files.keySet()) {
                    File stale = new File(ldir, name);
                    if (stale.isFile()) {
                        //noinspection ResultOfMethodCallIgnored
                        stale.delete();
                    }
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "syncFilesToDisk failed: " + t.getMessage());
        }
    }

    private static String safeKv(String key) {
        try {
            String v = CoreBridge.getKvSync(key);
            return v != null ? v.trim() : "";
        } catch (Throwable ignored) {
            return "";
        }
    }

    /**
     * Strips accidental `Cookie:` prefix, CR/LF line breaks, and full-width spaces so
     * pasted values never throw OkHttp `IllegalArgumentException: Unexpected char 0x0a`.
     */
    public static String sanitizeSecret(String raw) {
        if (raw == null) return "";
        String s = raw.replace('\r', ' ').replace('\n', ' ').replace('\u3000', ' ')
                .replaceAll("\\s+", " ").trim();
        String low = s.toLowerCase(Locale.ROOT);
        if (low.startsWith("cookie:")) {
            s = s.substring("cookie:".length()).trim();
        }
        return s;
    }

    private static String trimOrEmpty(String s) {
        return sanitizeSecret(s);
    }
}
