package dev.dragonfly.android.core;

import android.os.Handler;
import android.os.Looper;

import org.json.JSONObject;

import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Thin JNI facade to the 100% shared Rust core (`libdragonfly_core.so`, compiled from
 * `crates/core-ffi` for arm64-v8a & armeabi-v7a).
 */
public final class CoreBridge {
    private static final ExecutorService IO_POOL = Executors.newFixedThreadPool(4);
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static volatile boolean sLoaded = false;
    private static volatile String sLoadError = null;

    static {
        try {
            System.loadLibrary("dragonfly_core");
            sLoaded = true;
        } catch (Throwable t) {
            sLoadError = t.getClass().getSimpleName() + ": " + t.getMessage();
        }
    }

    public interface JsonCallback {
        void onResult(boolean ok, JSONObject envelope, String error);
    }

    public static boolean isLoaded() {
        return sLoaded;
    }

    public static String getLoadError() {
        return sLoadError;
    }

    private static native String nativeInitApp(String dataDir);
    private static native String nativeGetState();
    private static native String nativeSyncRepoNamed(String url, String customName);
    private static native String nativeActivateRepo(String repoId);
    private static native String nativeRenameRepo(String repoId, String newName);
    private static native String nativeDeleteRepo(String repoId);
    private static native String nativeSetHomeSite(String repoId, String siteKey);
    private static native String nativeGetKv(String key);
    private static native String nativeSetKv(String key, String value);
    private static native String nativeSetKvBatch(String entriesJson);
    private static native String nativeProxyStream(String url, String headersJson, boolean isLive);
    private static native String nativeGetHome(String siteKey);
    private static native String nativeGetCategory(String siteKey, String tid, int page);
    private static native String nativeGetCategoryFiltered(String siteKey, String tid, int page, String filtersJson);
    private static native String nativeSearchJson(String keyword, int page);
    private static native String nativeGetDetail(String siteKey, String vodId);
    private static native String nativeResolvePlay(String siteKey, String flag, String url);
    private static native String nativeSaveHistory(String historyJson);
    private static native String nativeListHistory(int limit, int offset);
    private static native String nativeDeleteHistory(String siteKey, String vodId);
    private static native String nativeClearHistory();
    private static native String nativeListFavorites(int limit, int offset);
    private static native String nativeToggleFavorite(String favJson);
    private static native String nativeLoadLive(String url);
    private static native String nativeSyncWebdav(String configJson, String deviceId);

    // Synchronous helpers for background worker threads
    public static JSONObject callSync(NativeCall call) throws Exception {
        if (!sLoaded) {
            throw new IllegalStateException("原生 Rust 核心未加载: " + sLoadError);
        }
        String raw = call.run();
        return new JSONObject(raw);
    }

    public interface NativeCall {
        String run();
    }

    public static JSONObject initAppSync(String dataDir) throws Exception {
        return callSync(() -> nativeInitApp(dataDir));
    }

    public static JSONObject getStateSync() throws Exception {
        return callSync(CoreBridge::nativeGetState);
    }

    public static JSONObject syncRepoNamedSync(String url, String customName) throws Exception {
        return callSync(() -> nativeSyncRepoNamed(url, customName));
    }

    public static JSONObject activateRepoSync(String repoId) throws Exception {
        return callSync(() -> nativeActivateRepo(repoId));
    }

    public static JSONObject renameRepoSync(String repoId, String newName) throws Exception {
        return callSync(() -> nativeRenameRepo(repoId, newName));
    }

    public static JSONObject deleteRepoSync(String repoId) throws Exception {
        return callSync(() -> nativeDeleteRepo(repoId));
    }

    public static JSONObject setHomeSiteSync(String repoId, String siteKey) throws Exception {
        return callSync(() -> nativeSetHomeSite(repoId, siteKey));
    }

    public static String getKvSync(String key) {
        try {
            JSONObject env = callSync(() -> nativeGetKv(key));
            if (env.optBoolean("ok", false) && !env.isNull("data")) {
                return env.optString("data", null);
            }
        } catch (Throwable ignored) {
        }
        return null;
    }

    public static boolean setKvSync(String key, String value) {
        try {
            JSONObject env = callSync(() -> nativeSetKv(key, value));
            return env.optBoolean("ok", false);
        } catch (Throwable ignored) {
            return false;
        }
    }

    /** Atomically commits multiple KV settings in a single Rust SQLite transaction. */
    public static boolean setKvBatchSync(Map<String, String> entries) {
        if (entries == null || entries.isEmpty()) return true;
        try {
            JSONObject payload = new JSONObject();
            for (Map.Entry<String, String> e : entries.entrySet()) {
                if (e.getKey() != null) {
                    payload.put(e.getKey(), e.getValue() != null ? e.getValue() : "");
                }
            }
            String json = payload.toString();
            JSONObject env = callSync(() -> nativeSetKvBatch(json));
            return env.optBoolean("ok", false);
        } catch (Throwable ignored) {
            return false;
        }
    }

    public static JSONObject getHomeSync(String siteKey) throws Exception {
        return callSync(() -> nativeGetHome(siteKey));
    }

    public static JSONObject getCategorySync(String siteKey, String tid, int page) throws Exception {
        return callSync(() -> nativeGetCategory(siteKey, tid, page));
    }

    public static JSONObject getCategoryFilteredSync(String siteKey, String tid, int page, String filtersJson) throws Exception {
        return callSync(() -> nativeGetCategoryFiltered(siteKey, tid, page, filtersJson));
    }

    public static JSONObject searchJsonSync(String keyword, int page) throws Exception {
        return callSync(() -> nativeSearchJson(keyword, page));
    }

    public static JSONObject getDetailSync(String siteKey, String vodId) throws Exception {
        return callSync(() -> nativeGetDetail(siteKey, vodId));
    }

    public static JSONObject resolvePlaySync(String siteKey, String flag, String url) throws Exception {
        return callSync(() -> nativeResolvePlay(siteKey, flag, url));
    }

    public static JSONObject loadLiveSync(String url) throws Exception {
        return callSync(() -> nativeLoadLive(url));
    }

    public static JSONObject saveHistorySync(String historyJson) throws Exception {
        return callSync(() -> nativeSaveHistory(historyJson));
    }

    public static JSONObject listHistorySync(int limit, int offset) throws Exception {
        return callSync(() -> nativeListHistory(limit, offset));
    }

    public static JSONObject listFavoritesSync(int limit, int offset) throws Exception {
        return callSync(() -> nativeListFavorites(limit, offset));
    }

    public static JSONObject toggleFavoriteSync(String favJson) throws Exception {
        return callSync(() -> nativeToggleFavorite(favJson));
    }

    private static void dispatch(NativeCall call, JsonCallback cb) {
        IO_POOL.execute(() -> {
            if (!sLoaded) {
                postResult(cb, false, null, "原生核心未加载: " + sLoadError);
                return;
            }
            try {
                String raw = call.run();
                JSONObject obj = new JSONObject(raw);
                boolean ok = obj.optBoolean("ok", false);
                String err = ok ? null : obj.optString("error", "未知错误");
                postResult(cb, ok, obj, err);
            } catch (Throwable t) {
                postResult(cb, false, null, t.getMessage() != null ? t.getMessage() : t.toString());
            }
        });
    }

    private static void postResult(JsonCallback cb, boolean ok, JSONObject env, String err) {
        if (cb == null) return;
        MAIN.post(() -> cb.onResult(ok, env, err));
    }

    public static void initApp(String dataDir, JsonCallback cb) {
        dispatch(() -> nativeInitApp(dataDir), cb);
    }

    public static void getState(JsonCallback cb) {
        dispatch(CoreBridge::nativeGetState, cb);
    }

    public static void syncRepoNamed(String url, String customName, JsonCallback cb) {
        dispatch(() -> nativeSyncRepoNamed(url, customName), cb);
    }

    public static void activateRepo(String repoId, JsonCallback cb) {
        dispatch(() -> nativeActivateRepo(repoId), cb);
    }

    public static void renameRepo(String repoId, String newName, JsonCallback cb) {
        dispatch(() -> nativeRenameRepo(repoId, newName), cb);
    }

    public static void deleteRepo(String repoId, JsonCallback cb) {
        dispatch(() -> nativeDeleteRepo(repoId), cb);
    }

    public static void setHomeSite(String repoId, String siteKey, JsonCallback cb) {
        dispatch(() -> nativeSetHomeSite(repoId, siteKey), cb);
    }

    public static void saveHistory(String historyJson, JsonCallback cb) {
        dispatch(() -> nativeSaveHistory(historyJson), cb);
    }

    public static void listHistory(int limit, int offset, JsonCallback cb) {
        dispatch(() -> nativeListHistory(limit, offset), cb);
    }

    public static void deleteHistory(String siteKey, String vodId, JsonCallback cb) {
        dispatch(() -> nativeDeleteHistory(siteKey, vodId), cb);
    }

    public static void clearHistory(JsonCallback cb) {
        dispatch(CoreBridge::nativeClearHistory, cb);
    }

    public static void listFavorites(int limit, int offset, JsonCallback cb) {
        dispatch(() -> nativeListFavorites(limit, offset), cb);
    }

    public static void toggleFavorite(String favJson, JsonCallback cb) {
        dispatch(() -> nativeToggleFavorite(favJson), cb);
    }

    public static void loadLive(String url, JsonCallback cb) {
        dispatch(() -> nativeLoadLive(url), cb);
    }

    public static void getKv(String key, JsonCallback cb) {
        dispatch(() -> nativeGetKv(key), cb);
    }

    public static void setKv(String key, String value, JsonCallback cb) {
        dispatch(() -> nativeSetKv(key, value), cb);
    }
}
