package dev.dragonfly.tv.legacy;

import android.app.Application;
import android.content.Context;
import android.util.Log;

import com.github.catvod.crawler.Spider;
import com.github.catvod.crawler.SpiderNull;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.lang.reflect.Method;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.MessageDigest;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import dalvik.system.DexClassLoader;

/**
 * Lightweight Android 4.4 (API 19, 32-bit armeabi-v7a) TVBox DEX/JAR Spider Loader.
 * Zero external library dependencies (uses pure HttpURLConnection + DexClassLoader).
 * Uses `context.getDir("dex_opt", MODE_PRIVATE)` instead of API-21 `getCodeCacheDir()`.
 */
public final class LegacyJarLoader {
    private static final String TAG = "LegacyJarLoader";
    private static final LegacyJarLoader INSTANCE = new LegacyJarLoader();

    private final ConcurrentHashMap<String, DexClassLoader> loaders = new ConcurrentHashMap<String, DexClassLoader>();
    private final ConcurrentHashMap<String, Method> proxyMethods = new ConcurrentHashMap<String, Method>();
    private final ConcurrentHashMap<String, Spider> spiders = new ConcurrentHashMap<String, Spider>();
    private volatile String activeKey = "";

    private LegacyJarLoader() {
    }

    public static LegacyJarLoader get() {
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

    public static String[] parseSpiderSpec(String spec) {
        if (spec == null) return new String[]{"", ""};
        String trimmed = spec.trim();
        if (trimmed.isEmpty()) return new String[]{"", ""};
        String[] parts = trimmed.split(";md5;");
        String url = parts[0].split(";")[0].trim();
        String md5 = parts.length > 1 ? parts[1].split(";")[0].trim().toLowerCase() : "";
        return new String[]{url, md5};
    }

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

    private static String md5Hex(byte[] data) {
        try {
            MessageDigest md = MessageDigest.getInstance("MD5");
            byte[] dig = md.digest(data);
            StringBuilder sb = new StringBuilder(dig.length * 2);
            for (byte b : dig) {
                sb.append(String.format("%02x", b & 0xff));
            }
            return sb.toString();
        } catch (Throwable e) {
            return "jar";
        }
    }

    public void preload(final Context context, final String spiderSpec) {
        if (context == null || spiderSpec == null || spiderSpec.trim().isEmpty()) return;
        new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    getLoader(context, spiderSpec);
                } catch (Throwable t) {
                    Log.w(TAG, "Legacy JAR preload failed: " + t.getMessage());
                }
            }
        }, "legacy-jar-preload").start();
    }

    public DexClassLoader getLoader(Context context, String spiderSpec) throws Exception {
        String[] parsed = parseSpiderSpec(spiderSpec);
        String url = parsed[0];
        String expectedMd5 = parsed[1];
        if (url.isEmpty()) {
            throw new IllegalArgumentException("Empty spider JAR URL");
        }
        String cacheKey = !expectedMd5.isEmpty() ? expectedMd5 : md5Hex(url.getBytes("UTF-8"));
        DexClassLoader existing = loaders.get(cacheKey);
        if (existing != null) {
            activeKey = cacheKey;
            return existing;
        }

        synchronized (this) {
            existing = loaders.get(cacheKey);
            if (existing != null) {
                activeKey = cacheKey;
                return existing;
            }
            Context appCtx = context.getApplicationContext();
            File jarDir = new File(appCtx.getFilesDir(), "spider_jars");
            // API 19 compatible private optimized dex dir (getCodeCacheDir requires API 21)
            File optRoot = appCtx.getDir("dex_opt", Context.MODE_PRIVATE);
            File optDir = new File(optRoot, cacheKey);
            if (!jarDir.exists()) jarDir.mkdirs();
            if (!optDir.exists()) optDir.mkdirs();

            File jarFile = new File(jarDir, cacheKey + ".jar");
            if (!jarFile.exists() || jarFile.length() < 128) {
                byte[] bytes = downloadBytes(url);
                byte[] cleanJar = stripDisguisedJarPrefix(bytes);
                if (cleanJar.length < 4 || cleanJar[0] != 'P' || cleanJar[1] != 'K') {
                    throw new IllegalStateException("Downloaded spider is not a valid JAR: " + url);
                }
                if (jarFile.exists()) {
                    jarFile.setWritable(true);
                    jarFile.delete();
                }
                FileOutputStream fos = new FileOutputStream(jarFile);
                try {
                    fos.write(cleanJar);
                } finally {
                    fos.close();
                }
            }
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
            Log.i(TAG, "Loaded legacy API-19 JAR spider (" + cacheKey + ")");
            return loader;
        }
    }

    private static byte[] downloadBytes(String urlStr) throws Exception {
        String[] uas = new String[]{"okhttp/3.15", "okhttp/3.12.11", "Mozilla/5.0"};
        Exception lastErr = null;
        for (String ua : uas) {
            HttpURLConnection conn = null;
            try {
                conn = (HttpURLConnection) new URL(urlStr).openConnection();
                conn.setConnectTimeout(10000);
                conn.setReadTimeout(20000);
                conn.setInstanceFollowRedirects(true);
                conn.setRequestProperty("User-Agent", ua);
                int code = conn.getResponseCode();
                if (code >= 200 && code < 300) {
                    InputStream in = conn.getInputStream();
                    try {
                        ByteArrayOutputStream bos = new ByteArrayOutputStream();
                        byte[] buf = new byte[8192];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            bos.write(buf, 0, n);
                        }
                        byte[] data = bos.toByteArray();
                        if (data.length >= 64) return data;
                    } finally {
                        in.close();
                    }
                }
            } catch (Exception e) {
                lastErr = e;
            } finally {
                if (conn != null) conn.disconnect();
            }
        }
        throw lastErr != null ? lastErr : new IllegalStateException("Failed to download JAR: " + urlStr);
    }

    private void invokeInit(DexClassLoader loader, Context appCtx) {
        try {
            Class<?> initCls = loader.loadClass("com.github.catvod.spider.Init");
            try {
                Method m = initCls.getMethod("init", Context.class);
                m.invoke(null, appCtx);
            } catch (NoSuchMethodException nsm) {
                if (appCtx instanceof Application) {
                    Method m = initCls.getMethod("init", Application.class);
                    m.invoke(null, (Application) appCtx);
                }
            }
        } catch (Throwable ignored) {
        }
        try {
            Class<?> proxyCls = loader.loadClass("com.github.catvod.spider.Proxy");
            Method m = proxyCls.getMethod("init");
            m.invoke(null);
        } catch (Throwable ignored) {
        }
    }

    private void registerProxyMethod(String key, DexClassLoader loader) {
        try {
            Class<?> proxyCls = loader.loadClass("com.github.catvod.spider.Proxy");
            proxyMethods.put(key, proxyCls.getMethod("proxy", Map.class));
            return;
        } catch (Throwable ignored) {
        }
        try {
            Class<?> initCls = loader.loadClass("com.github.catvod.spider.Init");
            proxyMethods.put(key, initCls.getMethod("proxyInvoke", Map.class));
        } catch (Throwable ignored) {
        }
    }

    public Spider getSpider(Context context, String siteKey, String api, String ext, String siteJar, String repoSpiderJar) throws Exception {
        String spec = (siteJar != null && !siteJar.trim().isEmpty()) ? siteJar : repoSpiderJar;
        if (spec == null || spec.trim().isEmpty()) {
            throw new IllegalStateException("未配置 spider JAR");
        }
        String cacheKey = siteKey + "::" + spec;
        Spider cached = spiders.get(cacheKey);
        if (cached != null) return cached;

        synchronized (cacheKey.intern()) {
            cached = spiders.get(cacheKey);
            if (cached != null) return cached;
            DexClassLoader loader = getLoader(context, spec);
            String clsName = api.startsWith("csp_")
                    ? "com.github.catvod.spider." + api.substring(4)
                    : api;
            Object raw = loader.loadClass(clsName).getDeclaredConstructor().newInstance();
            if (!(raw instanceof Spider)) {
                return new SpiderNull();
            }
            Spider sp = (Spider) raw;
            sp.siteKey = siteKey;
            Context appCtx = context.getApplicationContext();
            try {
                sp.init(appCtx, ext != null ? ext : "");
            } catch (Throwable t) {
                try {
                    sp.init(appCtx);
                } catch (Throwable ignored) {
                }
            }
            spiders.put(cacheKey, sp);
            return sp;
        }
    }

    public Object[] proxyInvoke(Map<String, String> params) {
        Method primary = proxyMethods.get(activeKey);
        if (primary != null) {
            try {
                Object res = primary.invoke(null, params);
                if (res instanceof Object[]) return (Object[]) res;
            } catch (Throwable ignored) {
            }
        }
        for (Map.Entry<String, Method> entry : proxyMethods.entrySet()) {
            if (entry.getKey().equals(activeKey)) continue;
            try {
                Object res = entry.getValue().invoke(null, params);
                if (res instanceof Object[]) return (Object[]) res;
            } catch (Throwable ignored) {
            }
        }
        for (Spider sp : spiders.values()) {
            try {
                Object[] res = sp.proxyLocal(params);
                if (res != null) return res;
            } catch (Throwable ignored) {
            }
        }
        return null;
    }
}
