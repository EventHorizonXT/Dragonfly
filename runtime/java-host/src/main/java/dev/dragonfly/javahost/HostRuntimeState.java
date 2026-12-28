package dev.dragonfly.javahost;

import android.app.Activity;
import android.app.Application;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.Context;
import android.content.SharedPreferences;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.res.AssetManager;
import android.content.res.Resources;
import android.graphics.Bitmap;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.security.SecureRandom;
import java.util.Base64;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.Map;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Shared runtime state for Dragonfly JavaHost (runs identically on macOS/Windows Desktop
 * and iOS/iPadOS OpenJDK Zero VM):
 * - Cache & persistent data directories
 * - Persistent Android SharedPreferences (stores spider tokens/cookies across restarts)
 * - Virtual storage directory (`Environment.getExternalStorageDirectory()`) synced with
 *   Dragonfly's Quark / UC / Aliyun / 115 / Baidu credentials
 * - Captured QR login prompts from spider AlertDialogs
 */
public final class HostRuntimeState {
    public static final class QrPrompt {
        public final String id;
        public final String title;
        public final String message;
        public final String dataUri;
        public final String imageUrl;
        public final byte[] pngBytes;
        public final long createdAtMs;
        public final AtomicReference<String> claimedByReqId = new AtomicReference<>(null);

        public QrPrompt(String id, String title, String message, String dataUri, String imageUrl, byte[] pngBytes) {
            this.id = id;
            this.title = title;
            this.message = message;
            this.dataUri = dataUri;
            this.imageUrl = imageUrl;
            this.pngBytes = pngBytes;
            this.createdAtMs = System.currentTimeMillis();
        }
    }

    public static final class CloudCredentials {
        public volatile String quarkCookie = "";
        public volatile String ucCookie = "";
        public volatile String aliToken = "";
        public volatile String cookie115 = "";
        public volatile String baiduCookie = "";
        public volatile String biliCookie = "";
    }

    private static volatile File cacheDir = new File(System.getProperty("java.io.tmpdir"), "dragonfly-javahost/cache");
    private static volatile File dataDir = new File(System.getProperty("java.io.tmpdir"), "dragonfly-javahost/data");
    private static final CloudCredentials CLOUD = new CloudCredentials();
    private static final Map<String, FileSharedPreferences> PREFS = new ConcurrentHashMap<>();
    private static final AtomicReference<QrPrompt> PENDING_QR = new AtomicReference<>(null);
    private static final AtomicReference<QrPrompt> LAST_RENDERED_QR = new AtomicReference<>(null);
    // R2-HIG-05: Explicit non-inheriting ThreadLocal propagated manually by `android.os.Handler`
    // so pooled threads NEVER retain an earlier request's ID across unrelated spider calls!
    private static final ThreadLocal<String> ACTIVE_REQUEST_ID = new ThreadLocal<>();
    private static final Map<String, QrPrompt> REQUEST_QR = new ConcurrentHashMap<>();
    /** R2-HIG-05: Bounded TTL window (`reqId -> expiresAtMs`) so delayed Handler QR tasks posted
     *  after an RPC returns stay attributed ONLY to their originating `reqId` and are evicted on cancel/expiry. */
    private static final Map<String, Long> WATCHED_QR_REQUESTS = new ConcurrentHashMap<>();
    private static final long DELAYED_QR_WINDOW_MS = 60_000L;
    private static final int MAX_WATCHED_QR_REQUESTS = 32;
    private static final AtomicReference<String> LAST_TOAST = new AtomicReference<>("");
    private static volatile HostApplication application;
    private static volatile HostActivity activity;
    private static volatile String stableAndroidId;

    private HostRuntimeState() {}

    public static synchronized void configure(String cachePath, String dataPath, JSONObject cloudJson) {
        if (cachePath != null && !cachePath.trim().isEmpty()) {
            cacheDir = new File(cachePath.trim());
        }
        if (dataPath != null && !dataPath.trim().isEmpty()) {
            dataDir = new File(dataPath.trim());
        }
        cacheDir.mkdirs();
        dataDir.mkdirs();
        getVirtualStorageDir().mkdirs();
        if (cloudJson != null) {
            if (cloudJson.has("quark_cookie")) CLOUD.quarkCookie = sanitizeSecret(cloudJson.optString("quark_cookie", ""));
            if (cloudJson.has("uc_cookie")) CLOUD.ucCookie = sanitizeSecret(cloudJson.optString("uc_cookie", ""));
            if (cloudJson.has("ali_token")) CLOUD.aliToken = sanitizeSecret(cloudJson.optString("ali_token", ""));
            if (cloudJson.has("cookie_115")) CLOUD.cookie115 = sanitizeSecret(cloudJson.optString("cookie_115", ""));
            if (cloudJson.has("baidu_cookie")) CLOUD.baiduCookie = sanitizeSecret(cloudJson.optString("baidu_cookie", ""));
            if (cloudJson.has("bili_cookie")) CLOUD.biliCookie = sanitizeSecret(cloudJson.optString("bili_cookie", ""));
            syncVirtualCloudFiles();
        }
        ensureHostContext();
    }

    private static String sanitizeSecret(String raw) {
        if (raw == null) return "";
        String s = raw.replace("\r", " ").replace("\n", " ").trim();
        if (s.regionMatches(true, 0, "cookie:", 0, 7)) {
            s = s.substring(7).trim();
        }
        return s;
    }

    public static File getCacheDir() {
        cacheDir.mkdirs();
        return cacheDir;
    }

    public static File getDataDir() {
        dataDir.mkdirs();
        return dataDir;
    }

    public static File getVirtualStorageDir() {
        File dir = new File(getDataDir(), "ext_storage");
        dir.mkdirs();
        return dir;
    }

    public static CloudCredentials getCloudCredentials() {
        return CLOUD;
    }

    /** Writes configured Quark/UC/Ali/115/Baidu/Bili files into virtual storage (and removes stale files when cleared). */
    public static void syncVirtualCloudFiles() {
        try {
            File root = getVirtualStorageDir();
            syncVirtualFile(new File(root, "TV/quark_cookie.txt"), CLOUD.quarkCookie);
            syncVirtualFile(new File(root, "tvbox/quark_cookie.txt"), CLOUD.quarkCookie);
            syncVirtualFile(new File(root, "TV/uc_cookie.txt"), CLOUD.ucCookie);
            syncVirtualFile(new File(root, "tvbox/uc_cookie.txt"), CLOUD.ucCookie);
            syncVirtualFile(new File(root, "TV/token.txt"), CLOUD.aliToken);
            syncVirtualFile(new File(root, "TV/ali_token.txt"), CLOUD.aliToken);
            syncVirtualFile(new File(root, "tvbox/token.txt"), CLOUD.aliToken);
            syncVirtualFile(new File(root, "TV/115_cookie.txt"), CLOUD.cookie115);
            syncVirtualFile(new File(root, "TV/baidu_cookie.txt"), CLOUD.baiduCookie);
            syncVirtualFile(new File(root, "TV/bili_cookie.txt"), CLOUD.biliCookie);
            syncVirtualFile(new File(root, "tvbox/bili_cookie.txt"), CLOUD.biliCookie);

            String tokenm = buildTokenmJson();
            syncVirtualFile(new File(root, "TV/tokenm.json"), tokenm);
            syncVirtualFile(new File(root, "TV/lib/tokenm.json"), tokenm);
            syncVirtualFile(new File(root, "tvbox/tokenm.json"), tokenm);
            syncVirtualFile(new File(root, "tvbox/lib/tokenm.json"), tokenm);
        } catch (Throwable ignored) {
        }
    }

    private static void syncVirtualFile(File f, String content) {
        try {
            if (content == null || content.isEmpty()) {
                if (f.isFile()) {
                    f.delete();
                }
                return;
            }
            if (f.getParentFile() != null) f.getParentFile().mkdirs();
            Files.writeString(f.toPath(), content, StandardCharsets.UTF_8);
        } catch (Throwable ignored) {
        }
    }

    public static String buildTokenmJson() {
        try {
            JSONObject obj = new JSONObject();
            obj.put("token", CLOUD.aliToken);
            obj.put("open_token", "");
            obj.put("quark_cookie", CLOUD.quarkCookie);
            obj.put("uc_cookie", CLOUD.ucCookie);
            obj.put("115_cookie", CLOUD.cookie115);
            obj.put("baidu_cookie", CLOUD.baiduCookie);
            obj.put("bili_cookie", CLOUD.biliCookie);
            obj.put("thread_limit", 32);
            obj.put("is_vip", true);
            obj.put("vip_thread_limit", 32);
            return obj.toString(2);
        } catch (Throwable ignored) {
            return "{}";
        }
    }

    public static byte[] resolveVirtualFile(String relPath) {
        if (relPath == null) return null;
        String clean = relPath.replace('\\', '/').trim();
        while (clean.startsWith("/")) clean = clean.substring(1);
        if (clean.contains("..") || clean.isEmpty()) return null;
        String low = clean.toLowerCase();
        if (low.endsWith("quark_cookie.txt")) {
            return CLOUD.quarkCookie.isEmpty() ? null : CLOUD.quarkCookie.getBytes(StandardCharsets.UTF_8);
        }
        if (low.endsWith("uc_cookie.txt")) {
            return CLOUD.ucCookie.isEmpty() ? null : CLOUD.ucCookie.getBytes(StandardCharsets.UTF_8);
        }
        if (low.endsWith("ali_token.txt") || low.endsWith("/token.txt") || low.equals("token.txt")) {
            return CLOUD.aliToken.isEmpty() ? null : CLOUD.aliToken.getBytes(StandardCharsets.UTF_8);
        }
        if (low.endsWith("115_cookie.txt")) {
            return CLOUD.cookie115.isEmpty() ? null : CLOUD.cookie115.getBytes(StandardCharsets.UTF_8);
        }
        if (low.endsWith("baidu_cookie.txt")) {
            return CLOUD.baiduCookie.isEmpty() ? null : CLOUD.baiduCookie.getBytes(StandardCharsets.UTF_8);
        }
        if (low.endsWith("bili_cookie.txt")) {
            return CLOUD.biliCookie.isEmpty() ? null : CLOUD.biliCookie.getBytes(StandardCharsets.UTF_8);
        }
        if (low.endsWith("tokenm.json") || low.endsWith("tokentemplate.json")) {
            return buildTokenmJson().getBytes(StandardCharsets.UTF_8);
        }
        // Also check persisted files inside ext_storage (strict directory boundary check)
        File candidate = new File(getVirtualStorageDir(), clean);
        try {
            String canonRoot = getVirtualStorageDir().getCanonicalPath();
            String rootPrefix = canonRoot.endsWith(File.separator) ? canonRoot : (canonRoot + File.separator);
            String canonCand = candidate.getCanonicalPath();
            if (canonCand.startsWith(rootPrefix) && candidate.isFile()) {
                return Files.readAllBytes(candidate.toPath());
            }
        } catch (Throwable ignored) {
        }
        return null;
    }

    public static synchronized Application getApplication() {
        ensureHostContext();
        return application;
    }

    public static synchronized Activity getActivity() {
        ensureHostContext();
        return activity;
    }

    private static void ensureHostContext() {
        if (application == null) {
            HostBaseContext base = new HostBaseContext();
            application = new HostApplication(base);
            activity = new HostActivity(application);
        }
    }

    public static String getStableAndroidId() {
        if (stableAndroidId != null && !stableAndroidId.isEmpty()) return stableAndroidId;
        SharedPreferences sp = getSharedPreferences("dragonfly_host_meta");
        String existing = sp.getString("android_id", "");
        if (existing == null || existing.length() < 16) {
            byte[] buf = new byte[8];
            new SecureRandom().nextBytes(buf);
            StringBuilder sb = new StringBuilder(16);
            for (byte b : buf) sb.append(String.format("%02x", b & 0xFF));
            existing = sb.toString();
            sp.edit().putString("android_id", existing).apply();
        }
        stableAndroidId = existing;
        return existing;
    }

    public static SharedPreferences getSharedPreferences(String name) {
        String safe = (name == null || name.trim().isEmpty()) ? "default" : name.replaceAll("[^a-zA-Z0-9._-]", "_");
        return PREFS.computeIfAbsent(safe, k -> new FileSharedPreferences(new File(new File(getDataDir(), "prefs"), k + ".json")));
    }

    public static String currentRequestId() {
        return ACTIVE_REQUEST_ID.get();
    }

    public static String bindRequestId(String reqId) {
        String prev = ACTIVE_REQUEST_ID.get();
        if (reqId != null && !reqId.isEmpty()) {
            ACTIVE_REQUEST_ID.set(reqId);
        } else {
            ACTIVE_REQUEST_ID.remove();
        }
        return prev;
    }

    public static void restoreRequestId(String prev) {
        if (prev != null && !prev.isEmpty()) {
            ACTIVE_REQUEST_ID.set(prev);
        } else {
            ACTIVE_REQUEST_ID.remove();
        }
    }

    private static void pruneExpiredQrWindowsLocked(long nowMs) {
        Iterator<Map.Entry<String, Long>> it = WATCHED_QR_REQUESTS.entrySet().iterator();
        while (it.hasNext()) {
            Map.Entry<String, Long> e = it.next();
            if (e.getValue() == null || e.getValue() < nowMs) {
                it.remove();
                REQUEST_QR.remove(e.getKey());
            }
        }
        while (WATCHED_QR_REQUESTS.size() > MAX_WATCHED_QR_REQUESTS) {
            String oldestKey = null;
            long oldestExp = Long.MAX_VALUE;
            for (Map.Entry<String, Long> e : WATCHED_QR_REQUESTS.entrySet()) {
                long exp = e.getValue() != null ? e.getValue() : 0L;
                if (exp < oldestExp) {
                    oldestExp = exp;
                    oldestKey = e.getKey();
                }
            }
            if (oldestKey == null) break;
            WATCHED_QR_REQUESTS.remove(oldestKey);
            REQUEST_QR.remove(oldestKey);
        }
    }

    public static void beginRequestQrScope(String reqId) {
        if (reqId != null && !reqId.isEmpty()) {
            long now = System.currentTimeMillis();
            pruneExpiredQrWindowsLocked(now);
            ACTIVE_REQUEST_ID.set(reqId);
            WATCHED_QR_REQUESTS.put(reqId, now + DELAYED_QR_WINDOW_MS);
            REQUEST_QR.remove(reqId);
        } else {
            ACTIVE_REQUEST_ID.remove();
        }
    }

    /**
     * Ends synchronous RPC thread binding while keeping `reqId`'s bounded delayed-QR window open
     * so `Handler.postDelayed(...)` tasks posted during the RPC can still deliver to `poll_qr(reqId)`
     * until consumed, cancelled, or expired (R2-HIG-05).
     */
    public static void endRequestQrScope(String reqId) {
        ACTIVE_REQUEST_ID.remove();
        if (reqId != null && !reqId.isEmpty()) {
            long now = System.currentTimeMillis();
            pruneExpiredQrWindowsLocked(now);
            if (WATCHED_QR_REQUESTS.containsKey(reqId)) {
                WATCHED_QR_REQUESTS.put(reqId, now + DELAYED_QR_WINDOW_MS);
            }
        }
    }

    /** Explicitly cancels a request's delayed-QR window and discards any pending QR for `reqId`. */
    public static void cancelRequestQrScope(String reqId) {
        if (reqId != null && !reqId.isEmpty()) {
            WATCHED_QR_REQUESTS.remove(reqId);
            REQUEST_QR.remove(reqId);
        }
    }

    private static void recordCapturedQr(QrPrompt prompt) {
        String activeReq = ACTIVE_REQUEST_ID.get();
        if (activeReq != null && !activeReq.isEmpty()) {
            long now = System.currentTimeMillis();
            Long exp = WATCHED_QR_REQUESTS.get(activeReq);
            if (exp != null && exp >= now) {
                prompt.claimedByReqId.set(activeReq);
                REQUEST_QR.put(activeReq, prompt);
            }
            // Cancelled or expired delayed request -> drop silently without leaking into REQUEST_QR!
        }
        PENDING_QR.set(prompt);
        LAST_RENDERED_QR.set(prompt);
    }

    /**
     * R2-HIG-05: Returns ONLY a QR prompt explicitly attributed to `reqId` (either synchronously
     * on the spider thread or via a delayed Handler task that captured `reqId` at submission time).
     * Never falls back to claiming unattributed global QRs, preventing concurrent request hijacking!
     */
    public static QrPrompt consumeQrForRequest(String reqId) {
        if (reqId == null || reqId.isEmpty()) {
            return null;
        }
        long now = System.currentTimeMillis();
        pruneExpiredQrWindowsLocked(now);
        Long exp = WATCHED_QR_REQUESTS.get(reqId);
        if (exp == null || exp < now) {
            REQUEST_QR.remove(reqId);
            return null;
        }
        QrPrompt scoped = REQUEST_QR.remove(reqId);
        if (scoped != null && now - scoped.createdAtMs <= 180_000L) {
            return scoped;
        }
        return null;
    }

    public static void captureQrBitmap(String title, String message, Bitmap bitmap) {
        if (bitmap == null) return;
        byte[] png = bitmap.toPngBytes();
        if (png == null || png.length == 0) return;
        String id = UUID.randomUUID().toString().replace("-", "");
        String dataUri = "data:image/png;base64," + Base64.getEncoder().encodeToString(png);
        int port = LocalProxyHost.ensureStarted();
        String imgUrl = "http://127.0.0.1:" + port + "/qr/" + id + ".png";
        QrPrompt prompt = new QrPrompt(id, title, message, dataUri, imgUrl, png);
        recordCapturedQr(prompt);
    }

    public static void captureQrUrl(String title, String message, String url) {
        if (url == null || url.trim().isEmpty()) return;
        String id = UUID.randomUUID().toString().replace("-", "");
        QrPrompt prompt = new QrPrompt(id, title, message, url.startsWith("data:image/") ? url : "", url, new byte[0]);
        recordCapturedQr(prompt);
    }

    public static QrPrompt getPendingQr() {
        QrPrompt p = PENDING_QR.get();
        if (p != null && System.currentTimeMillis() - p.createdAtMs > 180_000L) {
            PENDING_QR.compareAndSet(p, null);
            return null;
        }
        return p;
    }

    public static QrPrompt findQrByIdOrPending(String reqId) {
        QrPrompt pending = getPendingQr();
        if (reqId == null || reqId.isEmpty()) {
            return pending;
        }
        if (pending != null && reqId.equals(pending.id)) {
            return pending;
        }
        QrPrompt last = LAST_RENDERED_QR.get();
        if (last != null && reqId.equals(last.id)
                && System.currentTimeMillis() - last.createdAtMs <= 180_000L) {
            return last;
        }
        return null;
    }

    public static void clearPendingQr() {
        PENDING_QR.set(null);
    }

    public static void recordToast(String msg) {
        if (msg != null) LAST_TOAST.set(msg);
    }

    public static String getLastToast() {
        return LAST_TOAST.get();
    }

    private static final class HostApplication extends Application {
        HostApplication(Context base) {
            super(base);
        }
    }

    private static final class HostActivity extends Activity {
        HostActivity(Context base) {
            super(base);
        }
    }

    private static final class HostBaseContext extends Context {
        private final ContentResolver contentResolver = new ContentResolver();
        private final ClipboardManager clipboardManager = new ClipboardManager();
        private final android.net.wifi.WifiManager wifiManager = new android.net.wifi.WifiManager();
        private final android.view.inputmethod.InputMethodManager imm = new android.view.inputmethod.InputMethodManager();
        private final android.view.WindowManager windowManager = new android.view.WindowManager() {
            private final android.view.Display display = new android.view.Display();
            @Override public android.view.Display getDefaultDisplay() { return display; }
            @Override public void addView(android.view.View view, android.view.ViewGroup.LayoutParams params) {}
            @Override public void updateViewLayout(android.view.View view, android.view.ViewGroup.LayoutParams params) {}
            @Override public void removeView(android.view.View view) {}
        };
        private final AssetManager assetManager = new AssetManager();
        private final Resources resources = new Resources(assetManager);
        private final ApplicationInfo appInfo = new ApplicationInfo();
        private final PackageManager packageManager = new PackageManager(appInfo);

        HostBaseContext() {
            appInfo.packageName = "dev.dragonfly.app";
            appInfo.dataDir = HostRuntimeState.getDataDir().getAbsolutePath();
        }

        @Override public Context getApplicationContext() { return application != null ? application : this; }
        @Override public String getPackageName() { return "dev.dragonfly.app"; }
        @Override public File getFilesDir() { File f = new File(HostRuntimeState.getDataDir(), "files"); f.mkdirs(); return f; }
        @Override public File getCacheDir() { return HostRuntimeState.getCacheDir(); }
        @Override public File getDataDir() { return HostRuntimeState.getDataDir(); }
        @Override public File getExternalFilesDir(String type) {
            File f = type == null ? getFilesDir() : new File(getFilesDir(), type);
            f.mkdirs();
            return f;
        }
        @Override public File getExternalCacheDir() { return getCacheDir(); }
        @Override public SharedPreferences getSharedPreferences(String name, int mode) {
            return HostRuntimeState.getSharedPreferences(name);
        }
        @Override public ContentResolver getContentResolver() { return contentResolver; }
        @Override public PackageManager getPackageManager() { return packageManager; }
        @Override public ApplicationInfo getApplicationInfo() {
            appInfo.dataDir = HostRuntimeState.getDataDir().getAbsolutePath();
            return appInfo;
        }
        @Override public AssetManager getAssets() { return assetManager; }
        @Override public Resources getResources() { return resources; }
        @Override public ClassLoader getClassLoader() {
            ClassLoader tccl = Thread.currentThread().getContextClassLoader();
            return tccl != null ? tccl : HostRuntimeState.class.getClassLoader();
        }
        @Override public Object getSystemService(String name) {
            if (CLIPBOARD_SERVICE.equals(name)) return clipboardManager;
            if (WIFI_SERVICE.equals(name)) return wifiManager;
            if (WINDOW_SERVICE.equals(name)) return windowManager;
            if (INPUT_METHOD_SERVICE.equals(name)) return imm;
            return null;
        }
    }

    /** Thread-safe JSON-backed SharedPreferences persisted on disk so spider auth cookies survive restarts. */
    private static final class FileSharedPreferences implements SharedPreferences {
        private final File file;
        private final Map<String, Object> data = new ConcurrentHashMap<>();

        FileSharedPreferences(File file) {
            this.file = file;
            load();
        }

        private synchronized void load() {
            if (!file.isFile()) return;
            try {
                String raw = Files.readString(file.toPath(), StandardCharsets.UTF_8);
                JSONObject obj = new JSONObject(raw);
                Iterator<String> it = obj.keys();
                while (it.hasNext()) {
                    String k = it.next();
                    Object v = obj.opt(k);
                    if (v instanceof JSONArray arr) {
                        Set<String> set = new HashSet<>();
                        for (int i = 0; i < arr.length(); i++) set.add(arr.optString(i, ""));
                        data.put(k, set);
                    } else if (v != null && v != JSONObject.NULL) {
                        data.put(k, v);
                    }
                }
            } catch (Throwable ignored) {
            }
        }

        private synchronized boolean persist() {
            try {
                if (file.getParentFile() != null) file.getParentFile().mkdirs();
                JSONObject obj = new JSONObject();
                for (Map.Entry<String, Object> e : data.entrySet()) {
                    if (e.getValue() instanceof Set<?> set) {
                        obj.put(e.getKey(), new JSONArray(set));
                    } else {
                        obj.put(e.getKey(), e.getValue());
                    }
                }
                File tmp = new File(file.getParentFile(), file.getName() + ".tmp");
                try (FileOutputStream fos = new FileOutputStream(tmp)) {
                    fos.write(obj.toString().getBytes(StandardCharsets.UTF_8));
                    fos.flush();
                }
                if (!tmp.renameTo(file)) {
                    Files.writeString(file.toPath(), obj.toString(), StandardCharsets.UTF_8);
                    tmp.delete();
                }
                return true;
            } catch (Throwable ignored) {
                return false;
            }
        }

        @Override public Map<String, ?> getAll() { return Collections.unmodifiableMap(new HashMap<>(data)); }
        @Override public String getString(String key, String defValue) {
            Object v = data.get(key);
            return v != null ? String.valueOf(v) : defValue;
        }
        @SuppressWarnings("unchecked")
        @Override public Set<String> getStringSet(String key, Set<String> defValues) {
            Object v = data.get(key);
            return (v instanceof Set<?>) ? new HashSet<>((Set<String>) v) : defValues;
        }
        @Override public int getInt(String key, int defValue) {
            Object v = data.get(key);
            return v instanceof Number n ? n.intValue() : defValue;
        }
        @Override public long getLong(String key, long defValue) {
            Object v = data.get(key);
            return v instanceof Number n ? n.longValue() : defValue;
        }
        @Override public float getFloat(String key, float defValue) {
            Object v = data.get(key);
            return v instanceof Number n ? n.floatValue() : defValue;
        }
        @Override public boolean getBoolean(String key, boolean defValue) {
            Object v = data.get(key);
            return v instanceof Boolean b ? b : defValue;
        }
        @Override public boolean contains(String key) { return data.containsKey(key); }
        @Override public void registerOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener listener) {}
        @Override public void unregisterOnSharedPreferenceChangeListener(OnSharedPreferenceChangeListener listener) {}

        @Override
        public Editor edit() {
            return new Editor() {
                private final Map<String, Object> pending = new HashMap<>();
                private final Set<String> removals = new HashSet<>();
                private boolean clearAll = false;

                @Override public Editor putString(String k, String v) { if (v == null) removals.add(k); else pending.put(k, v); return this; }
                @Override public Editor putStringSet(String k, Set<String> v) { if (v == null) removals.add(k); else pending.put(k, new HashSet<>(v)); return this; }
                @Override public Editor putInt(String k, int v) { pending.put(k, v); return this; }
                @Override public Editor putLong(String k, long v) { pending.put(k, v); return this; }
                @Override public Editor putFloat(String k, float v) { pending.put(k, v); return this; }
                @Override public Editor putBoolean(String k, boolean v) { pending.put(k, v); return this; }
                @Override public Editor remove(String k) { removals.add(k); pending.remove(k); return this; }
                @Override public Editor clear() { clearAll = true; pending.clear(); removals.clear(); return this; }
                @Override public boolean commit() {
                    if (clearAll) data.clear();
                    for (String r : removals) data.remove(r);
                    data.putAll(pending);
                    return persist();
                }
                @Override public void apply() { commit(); }
            };
        }
    }
}
