package dev.dragonfly.tv.legacy;

import android.os.Handler;
import android.os.Looper;

import org.json.JSONObject;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Thin JNI facade to the 100% shared Rust core (`libdragonfly_core.so`, compiled for
 * 32-bit armeabi-v7a targeting Android 4.4 / API 19+).
 */
public final class CoreBridge {
    private static final ExecutorService HISTORY_POOL = Executors.newSingleThreadExecutor();
    private static final ExecutorService IO_POOL = Executors.newFixedThreadPool(3);
    private static final ExecutorService UPDATE_PREFS_POOL = Executors.newSingleThreadExecutor();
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
    private static native String nativeSyncRepo(String url);
    private static native String nativeSyncRepoNamed(String url, String customName);
    private static native String nativeActivateRepo(String repoId);
    private static native String nativeRenameRepo(String repoId, String newName);
    private static native String nativeDeleteRepo(String repoId);
    private static native String nativeSetHomeSite(String repoId, String siteKey);
    private static native String nativeProxyStream(String url, String headersJson, boolean isLive);
    private static native String nativeProxyImage(String url);
    private static native String nativeGetHome(String siteKey);
    private static native String nativeGetCategory(String siteKey, String tid, int page);
    private static native String nativeSearchJson(String keyword, int page);
    private static native String nativeGetDetail(String siteKey, String vodId);
    private static native String nativeResolvePlay(String siteKey, String flag, String url);
    private static native String nativeSaveHistory(String historyJson);
    private static native String nativeListHistory(int limit, int offset);
    private static native String nativeListFavorites(int limit, int offset);
    private static native String nativeToggleFavorite(String favJson);
    private static native String nativeLoadLive(String url);
    private static native String nativeUpdateGetPrefs();
    private static native String nativeUpdateSetPrefs(String prefsJson);
    private static native String nativeUpdateCheck(String currentVersion, long buildCode, String platform, String routeOverride);
    private static native String nativeUpdateStartDownload(String assetJson, String destDir, String routeOverride);
    private static native String nativeUpdatePollDownload(long taskId);
    private static native String nativeUpdateCancelDownload(long taskId);

    private interface NativeCall {
        String run();
    }

    private static void dispatch(final NativeCall call, final JsonCallback cb) {
        dispatchOn(IO_POOL, call, cb);
    }

    private static void dispatchOn(ExecutorService executor, final NativeCall call, final JsonCallback cb) {
        executor.execute(new Runnable() {
            @Override
            public void run() {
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
            }
        });
    }

    private static void postResult(final JsonCallback cb, final boolean ok, final JSONObject env, final String err) {
        if (cb == null) {
            return;
        }
        MAIN.post(new Runnable() {
            @Override
            public void run() {
                cb.onResult(ok, env, err);
            }
        });
    }

    public static void initApp(final String dataDir, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeInitApp(dataDir);
            }
        }, cb);
    }

    public static void getState(JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeGetState();
            }
        }, cb);
    }

    public static void syncRepo(final String url, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeSyncRepo(url);
            }
        }, cb);
    }

    public static void syncRepoNamed(final String url, final String customName, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeSyncRepoNamed(url, customName);
            }
        }, cb);
    }

    public static void activateRepo(final String repoId, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeActivateRepo(repoId);
            }
        }, cb);
    }

    public static void renameRepo(final String repoId, final String newName, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeRenameRepo(repoId, newName);
            }
        }, cb);
    }

    public static void deleteRepo(final String repoId, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeDeleteRepo(repoId);
            }
        }, cb);
    }

    public static void setHomeSite(final String repoId, final String siteKey, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeSetHomeSite(repoId, siteKey);
            }
        }, cb);
    }

    public static void getHome(final String siteKey, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeGetHome(siteKey);
            }
        }, cb);
    }

    public static void getCategory(final String siteKey, final String tid, final int page, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeGetCategory(siteKey, tid, page);
            }
        }, cb);
    }

    public static void searchJson(final String keyword, final int page, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeSearchJson(keyword, page);
            }
        }, cb);
    }

    public static void getDetail(final String siteKey, final String vodId, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeGetDetail(siteKey, vodId);
            }
        }, cb);
    }

    public static void resolvePlay(final String siteKey, final String flag, final String url, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeResolvePlay(siteKey, flag, url);
            }
        }, cb);
    }

    public static void saveHistory(final String historyJson, JsonCallback cb) {
        dispatchOn(HISTORY_POOL, new NativeCall() {
            @Override
            public String run() {
                return nativeSaveHistory(historyJson);
            }
        }, cb);
    }

    public static void listHistory(final int limit, final int offset, JsonCallback cb) {
        dispatchOn(HISTORY_POOL, new NativeCall() {
            @Override
            public String run() {
                return nativeListHistory(limit, offset);
            }
        }, cb);
    }

    public static void listFavorites(final int limit, final int offset, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeListFavorites(limit, offset);
            }
        }, cb);
    }

    public static void toggleFavorite(final String favJson, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeToggleFavorite(favJson);
            }
        }, cb);
    }

    public static void loadLive(final String url, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeLoadLive(url);
            }
        }, cb);
    }

    public static void updateGetPrefs(JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeUpdateGetPrefs();
            }
        }, cb);
    }

    public static void updateSetPrefs(final String prefsJson, JsonCallback cb) {
        dispatchOn(UPDATE_PREFS_POOL, new NativeCall() {
            @Override
            public String run() {
                return nativeUpdateSetPrefs(prefsJson);
            }
        }, cb);
    }

    public static void updateCheck(final String currentVersion, final long buildCode,
                                   final String platform, final String routeOverride, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeUpdateCheck(currentVersion, buildCode, platform, routeOverride);
            }
        }, cb);
    }

    public static void updateStartDownload(final String assetJson, final String destDir,
                                           final String routeOverride, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeUpdateStartDownload(assetJson, destDir, routeOverride);
            }
        }, cb);
    }

    public static void updatePollDownload(final long taskId, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeUpdatePollDownload(taskId);
            }
        }, cb);
    }

    public static void updateCancelDownload(final long taskId, JsonCallback cb) {
        dispatch(new NativeCall() {
            @Override
            public String run() {
                return nativeUpdateCancelDownload(taskId);
            }
        }, cb);
    }

    /**
     * Routes an upstream media URL through the Rust LocalMediaProxy (modern TLS 1.3 +
     * custom headers + M3U8 rewriting) so Android 4.4 API 19 MediaPlayer reads plain local HTTP.
     */
    public static String proxyStreamSync(String url, String headersJson, boolean isLive) {
        if (!sLoaded || url == null || url.length() == 0) {
            return url != null ? url : "";
        }
        try {
            String raw = nativeProxyStream(url, headersJson != null ? headersJson : "{}", isLive);
            JSONObject obj = new JSONObject(raw);
            if (obj.optBoolean("ok", false)) {
                String data = obj.optString("data", "");
                if (data.length() > 0) {
                    return data;
                }
            }
        } catch (Throwable ignored) {
        }
        return url;
    }

    /**
     * Routes a poster URL (including Douban / TLS 1.3 / @Referer= specs) through the Rust
     * LocalMediaProxy over local HTTP so Android 4.4 HttpURLConnection succeeds reliably.
     */
    public static String proxyImageSync(String url) {
        if (!sLoaded || url == null || url.length() == 0) {
            return url != null ? url : "";
        }
        try {
            String raw = nativeProxyImage(url);
            JSONObject obj = new JSONObject(raw);
            if (obj.optBoolean("ok", false)) {
                String data = obj.optString("data", "");
                if (data.length() > 0) {
                    return data;
                }
            }
        } catch (Throwable ignored) {
        }
        return url;
    }
}
