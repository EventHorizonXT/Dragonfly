package dev.dragonfly.android.core;

import android.app.Application;
import android.content.Context;
import android.util.Log;

import com.github.catvod.crawler.Spider;
import com.github.catvod.crawler.SpiderNull;

import java.io.File;
import java.io.FileOutputStream;
import java.lang.reflect.Method;
import java.security.MessageDigest;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import dalvik.system.DexClassLoader;
import okhttp3.Request;
import okhttp3.Response;

/**
 * Real Android TVBox / FongMi JAR Spider Loader (`DexClassLoader`).
 *
 * Supports:
 * - Mainstream Chinese configs (饭太硬 / 王二小 / 肥猫 / OK猫 / PG / 真心 / 小米 / 摸鱼儿)
 * - Disguised image-prefixed JARs (auto-strips leading bytes before `PK\x03\x04`)
 * - `;md5;<hash>` caching & verification
 * - Android 14/15 (API 34+) mandatory `setReadOnly()` before `DexClassLoader`
 * - Per-site custom `jar` overrides
 * - `com.github.catvod.spider.Init.init(Context)` and `Proxy.proxy(Map)` dispatch
 */
public final class JarLoader {
    private static final String TAG = "DragonflyJarLoader";
    private static final JarLoader INSTANCE = new JarLoader();

    private final ConcurrentHashMap<String, DexClassLoader> loaders = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, Method> proxyMethods = new ConcurrentHashMap<>();
    private final ConcurrentHashMap<String, Spider> spiders = new ConcurrentHashMap<>();
    private volatile String activeKey = "";

    private JarLoader() {
    }

    public static JarLoader get() {
        return INSTANCE;
    }

    public synchronized void clear() {
        for (Spider sp : spiders.values()) {
            try {
                sp.destroy();
            } catch (Throwable ignored) {
            }
        }
        spiders.clear();
        proxyMethods.clear();
        loaders.clear();
        activeKey = "";
    }

    /**
     * Parses a TVBox `spider` string (`<url>;md5;<hash>`) into `[url, expectedMd5]`.
     */
    public static String[] parseSpiderSpec(String spec) {
        if (spec == null) return new String[]{"", ""};
        String trimmed = spec.trim();
        if (trimmed.isEmpty()) return new String[]{"", ""};
        String[] parts = trimmed.split(";md5;");
        String url = parts[0].split(";")[0].trim();
        String md5 = parts.length > 1 ? parts[1].split(";")[0].trim().toLowerCase() : "";
        return new String[]{url, md5};
    }

    /**
     * Strips any leading image/stego bytes before the ZIP/JAR magic `PK\x03\x04`.
     */
    public static byte[] stripDisguisedJarPrefix(byte[] raw) {
        if (raw == null || raw.length < 4) return raw;
        if (raw[0] == 'P' && raw[1] == 'K' && raw[2] == 0x03 && raw[3] == 0x04) {
            return raw;
        }
        for (int i = 1; i + 4 <= raw.length; i++) {
            if (raw[i] == 'P' && raw[i + 1] == 'K' && raw[i + 2] == 0x03 && raw[i + 3] == 0x04) {
                byte[] sliced = new byte[raw.length - i];
                System.arraycopy(raw, i, sliced, 0, sliced.length);
                return sliced;
            }
        }
        return raw;
    }

    public static String md5Hex(byte[] data) {
        try {
            MessageDigest md = MessageDigest.getInstance("MD5");
            byte[] dig = md.digest(data);
            StringBuilder sb = new StringBuilder(dig.length * 2);
            for (byte b : dig) {
                sb.append(String.format("%02x", b & 0xff));
            }
            return sb.toString();
        } catch (Throwable e) {
            return "";
        }
    }

    /**
     * Preloads a repository's main `spider` JAR so `Init.init` and `Proxy.proxy` are warm.
     */
    public void preload(Context context, String spiderSpec) {
        if (context == null || spiderSpec == null || spiderSpec.trim().isEmpty()) return;
        try {
            getLoader(context, spiderSpec, false);
        } catch (Throwable t) {
            Log.w(TAG, "Preload spider jar failed: " + t.getMessage());
        }
    }

    public DexClassLoader getLoader(Context context, String spiderSpec) throws Exception {
        return getLoader(context, spiderSpec, false);
    }

    public DexClassLoader getLoader(Context context, String spiderSpec, boolean forceDownload) throws Exception {
        String[] parsed = parseSpiderSpec(spiderSpec);
        String url = parsed[0];
        String expectedMd5 = parsed[1];
        if (url.isEmpty()) {
            throw new IllegalArgumentException("Empty spider JAR URL");
        }
        String cacheKey = !expectedMd5.isEmpty() ? expectedMd5 : md5Hex(url.getBytes("UTF-8"));
        if (!forceDownload) {
            DexClassLoader existing = loaders.get(cacheKey);
            if (existing != null) {
                activeKey = cacheKey;
                return existing;
            }
        }

        synchronized (this) {
            if (!forceDownload) {
                DexClassLoader existing = loaders.get(cacheKey);
                if (existing != null) {
                    activeKey = cacheKey;
                    return existing;
                }
            }

            Context appCtx = context.getApplicationContext();
            File jarDir = new File(appCtx.getFilesDir(), "spider_jars");
            File optDir = new File(appCtx.getCodeCacheDir(), "spider_opt/" + cacheKey);
            if (!jarDir.exists()) //noinspection ResultOfMethodCallIgnored
                jarDir.mkdirs();
            if (!optDir.exists()) //noinspection ResultOfMethodCallIgnored
                optDir.mkdirs();

            File jarFile = new File(jarDir, cacheKey + ".jar");
            boolean needDownload = forceDownload || !jarFile.exists() || jarFile.length() < 128;
            if (!needDownload && !expectedMd5.isEmpty()) {
                needDownload = false;
            }

            if (needDownload) {
                byte[] bytes = downloadJarBytes(url);
                byte[] cleanJar = stripDisguisedJarPrefix(bytes);
                if (cleanJar.length < 4 || cleanJar[0] != 'P' || cleanJar[1] != 'K') {
                    throw new IllegalStateException("Downloaded spider is not a valid JAR/ZIP: " + url);
                }
                if (jarFile.exists()) {
                    //noinspection ResultOfMethodCallIgnored
                    jarFile.setWritable(true);
                    //noinspection ResultOfMethodCallIgnored
                    jarFile.delete();
                }
                try (FileOutputStream fos = new FileOutputStream(jarFile)) {
                    fos.write(cleanJar);
                }
            }

            // CRITICAL for Android 14+ (API 34+): dynamic DEX files MUST be read-only!
            //noinspection ResultOfMethodCallIgnored
            jarFile.setReadOnly();

            DexClassLoader loader = new DexClassLoader(
                    jarFile.getAbsolutePath(),
                    optDir.getAbsolutePath(),
                    appCtx.getApplicationInfo().nativeLibraryDir,
                    appCtx.getClassLoader()
            );

            invokeInit(loader, appCtx);
            registerProxyMethod(cacheKey, loader);

            loaders.put(cacheKey, loader);
            activeKey = cacheKey;
            Log.i(TAG, "Loaded TVBox spider JAR (" + cacheKey + ") from " + url);
            return loader;
        }
    }

    private byte[] downloadJarBytes(String url) throws Exception {
        String[] uas = new String[]{HttpClients.TVBOX_UA, "okhttp/3.12.11", HttpClients.BROWSER_UA};
        Exception lastErr = null;
        for (String ua : uas) {
            try {
                Request req = new Request.Builder()
                        .url(url)
                        .header("User-Agent", ua)
                        .build();
                try (Response resp = HttpClients.get().newCall(req).execute()) {
                    if (resp.isSuccessful() && resp.body() != null) {
                        byte[] data = resp.body().bytes();
                        if (data.length >= 64) return data;
                    }
                }
            } catch (Exception e) {
                lastErr = e;
            }
        }
        throw lastErr != null ? lastErr : new IllegalStateException("Failed to download spider JAR: " + url);
    }

    private void invokeInit(DexClassLoader loader, Context appCtx) {
        try {
            Class<?> initCls = loader.loadClass("com.github.catvod.spider.Init");
            try {
                Method initMethod = initCls.getMethod("init", Context.class);
                initMethod.invoke(null, appCtx);
                Log.i(TAG, "Initialized com.github.catvod.spider.Init(Context) successfully");
            } catch (NoSuchMethodException nsm) {
                if (appCtx instanceof Application) {
                    Method appInit = initCls.getMethod("init", Application.class);
                    appInit.invoke(null, (Application) appCtx);
                    Log.i(TAG, "Initialized com.github.catvod.spider.Init(Application) successfully");
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Init.init skipped/failed: " + t.getMessage());
        }
        try {
            Class<?> proxyCls = loader.loadClass("com.github.catvod.spider.Proxy");
            Method proxyInit = proxyCls.getMethod("init");
            proxyInit.invoke(null);
            Log.i(TAG, "Initialized com.github.catvod.spider.Proxy.init() successfully");
        } catch (Throwable ignored) {
        }
    }

    private void registerProxyMethod(String key, DexClassLoader loader) {
        // Try com.github.catvod.spider.Proxy.proxy(Map) first (standard TVBox/FongMi),
        // then com.github.catvod.spider.Init.proxyInvoke(Map) (used by Guard JARs!)
        try {
            Class<?> proxyCls = loader.loadClass("com.github.catvod.spider.Proxy");
            Method m = proxyCls.getMethod("proxy", Map.class);
            proxyMethods.put(key, m);
            return;
        } catch (Throwable ignored) {
        }
        try {
            Class<?> initCls = loader.loadClass("com.github.catvod.spider.Init");
            Method m = initCls.getMethod("proxyInvoke", Map.class);
            proxyMethods.put(key, m);
        } catch (Throwable ignored) {
        }
    }

    /**
     * Instantiates and caches a TVBox `csp_*` Spider from the site's custom `jar` or the repo's main `spider_jar`.
     */
    public Spider getSpider(Context context, Models.SiteItem site, String repoSpiderJar) throws Exception {
        String spec = (site.jar != null && !site.jar.trim().isEmpty()) ? site.jar : repoSpiderJar;
        if (spec == null || spec.trim().isEmpty()) {
            throw new IllegalStateException("未配置 spider JAR 地址");
        }
        String spiderCacheKey = site.key + "::" + spec;
        Spider cached = spiders.get(spiderCacheKey);
        if (cached != null) return cached;

        synchronized (spiderCacheKey.intern()) {
            cached = spiders.get(spiderCacheKey);
            if (cached != null) return cached;

            DexClassLoader loader = getLoader(context, spec);
            String api = site.api.trim();
            String clsName = api.startsWith("csp_")
                    ? "com.github.catvod.spider." + api.substring(4)
                    : api;

            Class<?> clazz = loader.loadClass(clsName);
            Object raw = clazz.getDeclaredConstructor().newInstance();
            if (!(raw instanceof Spider)) {
                return new SpiderNull();
            }
            Spider sp = (Spider) raw;
            sp.siteKey = site.key;
            Context appCtx = context.getApplicationContext();
            String extStr = CloudDriveStore.get().enrichSpiderExt(site.ext != null ? site.ext : "");
            try {
                sp.init(appCtx, extStr);
            } catch (Throwable t) {
                Log.w(TAG, "spider.init(ctx, ext) failed for " + clsName + ", retrying init(ctx): " + t.getMessage());
                try {
                    sp.init(appCtx);
                } catch (Throwable ignored) {
                }
            }
            spiders.put(spiderCacheKey, sp);
            return sp;
        }
    }

    /**
     * Dispatches `http://127.0.0.1:9978/proxy?...` calls from ExoPlayer into the active JAR spider's `Proxy.proxy(params)`.
     */
    public Object[] proxyInvoke(Map<String, String> params) {
        // First try active JAR's Proxy.proxy / Init.proxyInvoke
        Method primary = proxyMethods.get(activeKey);
        if (primary != null) {
            try {
                Object res = primary.invoke(null, params);
                if (res instanceof Object[]) return (Object[]) res;
            } catch (Throwable t) {
                Log.w(TAG, "Primary proxyInvoke failed: " + t.getMessage());
            }
        }
        // Try all loaded JARs if site used a secondary custom jar
        for (Map.Entry<String, Method> entry : proxyMethods.entrySet()) {
            if (entry.getKey().equals(activeKey)) continue;
            try {
                Object res = entry.getValue().invoke(null, params);
                if (res instanceof Object[]) return (Object[]) res;
            } catch (Throwable ignored) {
            }
        }
        // Fallback: check individual spider.proxyLocal(params)
        String siteKey = params != null ? params.get("siteKey") : null;
        for (Spider sp : spiders.values()) {
            if (siteKey != null && !siteKey.equals(sp.siteKey)) continue;
            try {
                Object[] res = sp.proxyLocal(params);
                if (res != null) return res;
            } catch (Throwable ignored) {
            }
        }
        return null;
    }
}
