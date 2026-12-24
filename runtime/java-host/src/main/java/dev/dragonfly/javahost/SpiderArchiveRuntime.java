package dev.dragonfly.javahost;

import com.github.catvod.crawler.Spider;

import java.io.Closeable;
import java.io.File;
import java.lang.reflect.Method;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * Manages one loaded TVBox / FongMi / YingshiCang spider archive (identified by JAR SHA-256):
 * - Runs `com.github.catvod.spider.Init.init(Context)` once per archive
 * - Maintains an LRU cache of up to 24 instantiated `Spider` objects
 * - Resolves `csp_*` API names cleanly across standard package conventions
 * - Routes `/proxy` callbacks to either the spider's `proxyLocal` or archive `Proxy.proxy`
 */
public final class SpiderArchiveRuntime implements Closeable {
    private static final int MAX_SPIDERS = 24;

    private final String sha256;
    private final OnDemandDexClassLoader classLoader;
    private final Map<String, Spider> spiderCache = new LinkedHashMap<>(16, 0.75f, true) {
        @Override
        protected boolean removeEldestEntry(Map.Entry<String, Spider> eldest) {
            if (size() > MAX_SPIDERS) {
                try {
                    eldest.getValue().destroy();
                } catch (Throwable ignored) {
                }
                return true;
            }
            return false;
        }
    };
    private boolean initInvoked = false;
    private volatile Spider lastUsedSpider;
    private int activeRefs = 0;
    private boolean closeRequested = false;
    private boolean closed = false;

    public SpiderArchiveRuntime(File jarFile, String sha256) throws Exception {
        this.sha256 = sha256;
        this.classLoader = new OnDemandDexClassLoader(jarFile, sha256, SpiderArchiveRuntime.class.getClassLoader());
        NativeGuardBridge.registerClassLoader(sha256, classLoader);
        ensureArchiveInit();
    }

    /** Acquires an in-flight usage lease; returns false if archive is closing/closed. */
    public synchronized boolean retain() {
        if (closeRequested || closed) return false;
        activeRefs++;
        return true;
    }

    /** Releases an in-flight usage lease and finalizes deferred close if pending. */
    public synchronized void release() {
        if (activeRefs > 0) {
            activeRefs--;
        }
        if (activeRefs == 0 && closeRequested && !closed) {
            closeInternal();
        }
    }

    public String getSha256() { return sha256; }
    public OnDemandDexClassLoader getClassLoader() { return classLoader; }

    private synchronized void ensureArchiveInit() {
        if (initInvoked) return;
        initInvoked = true;
        LocalProxyHost.ensureStarted();
        ClassLoader prev = Thread.currentThread().getContextClassLoader();
        Thread.currentThread().setContextClassLoader(classLoader);
        try {
            if (classLoader.hasClass("com.github.catvod.spider.Init")) {
                Class<?> initCls = classLoader.loadClass("com.github.catvod.spider.Init");
                try {
                    Method m = initCls.getMethod("init", android.content.Context.class);
                    m.invoke(null, HostRuntimeState.getApplication());
                } catch (NoSuchMethodException e) {
                    try {
                        Method m = initCls.getMethod("init");
                        m.invoke(null);
                    } catch (Throwable ignored) {
                    }
                }
            }
        } catch (Throwable t) {
            System.err.println("[SpiderArchiveRuntime] Init.init warning (" + sha256.substring(0, 8) + "): " + t);
            t.printStackTrace(System.err);
        } finally {
            Thread.currentThread().setContextClassLoader(prev);
        }
    }

    public synchronized Spider getOrCreateSpider(String siteKey, String api, String ext) throws Exception {
        String cacheKey = (siteKey != null ? siteKey : "") + "::" + (api != null ? api : "") + "::" + (ext != null ? ext : "");
        Spider existing = spiderCache.get(cacheKey);
        if (existing != null) {
            lastUsedSpider = existing;
            return existing;
        }

        ClassLoader prev = Thread.currentThread().getContextClassLoader();
        Thread.currentThread().setContextClassLoader(classLoader);
        try {
            String className = resolveSpiderClassName(api);
            Class<?> cls = classLoader.loadClass(className);
            Object instance = cls.getDeclaredConstructor().newInstance();
            if (!(instance instanceof Spider spider)) {
                throw new IllegalStateException("Class " + className + " does not extend com.github.catvod.crawler.Spider");
            }
            spider.siteKey = siteKey != null ? siteKey : "";
            String safeExt = ext != null ? ext : "";
            try {
                spider.init(HostRuntimeState.getApplication(), safeExt);
            } catch (AbstractMethodError | NoSuchMethodError e) {
                spider.init(HostRuntimeState.getApplication());
            }
            spiderCache.put(cacheKey, spider);
            lastUsedSpider = spider;
            return spider;
        } finally {
            Thread.currentThread().setContextClassLoader(prev);
        }
    }

    private String resolveSpiderClassName(String api) throws ClassNotFoundException {
        if (api == null || api.trim().isEmpty()) {
            throw new ClassNotFoundException("Empty spider api");
        }
        String trimmed = api.trim();
        if (classLoader.hasClass(trimmed)) return trimmed;

        String suffix = trimmed.startsWith("csp_") ? trimmed.substring(4) : trimmed;
        String candidate = "com.github.catvod.spider." + suffix;
        if (classLoader.hasClass(candidate)) return candidate;

        // Case-insensitive match against com.github.catvod.spider.*
        String targetLower = candidate.toLowerCase(Locale.ROOT);
        for (String avail : classLoader.getAvailableClassNames()) {
            if (avail.toLowerCase(Locale.ROOT).equals(targetLower)) {
                return avail;
            }
        }
        // Suffix match for non-standard packages
        String dotSuffix = "." + suffix.toLowerCase(Locale.ROOT);
        for (String avail : classLoader.getAvailableClassNames()) {
            if (avail.toLowerCase(Locale.ROOT).endsWith(dotSuffix)) {
                return avail;
            }
        }
        throw new ClassNotFoundException("Spider class not found in JAR for api=" + api
                + " (checked " + candidate + ", archive has " + classLoader.getAvailableClassNames().size() + " classes)");
    }

    public Object[] invokeProxy(Map<String, String> params) throws Exception {
        ClassLoader prev = Thread.currentThread().getContextClassLoader();
        Thread.currentThread().setContextClassLoader(classLoader);
        try {
            // 1. Try archive's com.github.catvod.spider.Proxy.proxy(Map)
            if (classLoader.hasClass("com.github.catvod.spider.Proxy")) {
                Class<?> proxyCls = classLoader.loadClass("com.github.catvod.spider.Proxy");
                try {
                    Method m = proxyCls.getMethod("proxy", Map.class);
                    Object r = m.invoke(null, params);
                    if (r instanceof Object[] arr) return arr;
                } catch (NoSuchMethodException ignored) {
                }
            }
            // 2. Try matching spider by `siteKey` or `do` parameter (snapshot under lock to avoid CME)
            String doParam = params.getOrDefault("do", "");
            if (!doParam.isEmpty()) {
                List<Spider> snapshot;
                synchronized (this) {
                    snapshot = new java.util.ArrayList<>(spiderCache.values());
                }
                for (Spider s : snapshot) {
                    String cn = s.getClass().getSimpleName().toLowerCase(Locale.ROOT);
                    if (cn.contains(doParam.toLowerCase(Locale.ROOT)) || s.siteKey.equalsIgnoreCase(doParam)) {
                        Object[] r = s.proxyLocal(params);
                        if (r != null) return r;
                    }
                }
            }
            // 3. Fallback to last used spider
            Spider last = lastUsedSpider;
            if (last != null) {
                return last.proxyLocal(params);
            }
            return null;
        } finally {
            Thread.currentThread().setContextClassLoader(prev);
        }
    }

    public String callHome(Spider spider, boolean filter) throws Exception {
        return withClassLoader(() -> {
            String home = spider.homeContent(filter);
            if (home == null || home.trim().isEmpty()) {
                String hv = spider.homeVideoContent();
                return hv != null ? hv : "{}";
            }
            // Some TVBox spiders return categories in homeContent() and recommended videos separately in homeVideoContent()
            if (!home.contains("\"list\"") || home.contains("\"list\":[]") || home.contains("\"list\": []")) {
                try {
                    String hv = spider.homeVideoContent();
                    if (hv != null && hv.contains("\"list\"")) {
                        org.json.JSONObject hObj = new org.json.JSONObject(home);
                        org.json.JSONObject vObj = new org.json.JSONObject(hv);
                        org.json.JSONArray vList = vObj.optJSONArray("list");
                        if (vList != null && vList.length() > 0) {
                            hObj.put("list", vList);
                            return hObj.toString();
                        }
                    }
                } catch (Throwable ignored) {
                }
            }
            return home;
        });
    }

    public String callCategory(Spider spider, String tid, String pg, boolean filter, HashMap<String, String> extend) throws Exception {
        return withClassLoader(() -> {
            String r = spider.categoryContent(tid, pg, filter, extend != null ? extend : new HashMap<>());
            return r != null ? r : "{}";
        });
    }

    public String callDetail(Spider spider, List<String> ids) throws Exception {
        return withClassLoader(() -> {
            String r = spider.detailContent(ids != null ? ids : Collections.emptyList());
            return r != null ? r : "{}";
        });
    }

    public String callSearch(Spider spider, String key, boolean quick, String pg) throws Exception {
        return withClassLoader(() -> {
            String r = (pg != null && !pg.isEmpty() && !"1".equals(pg))
                    ? spider.searchContent(key, quick, pg)
                    : spider.searchContent(key, quick);
            return r != null ? r : "{}";
        });
    }

    public String callPlayer(Spider spider, String flag, String id, List<String> vipFlags) throws Exception {
        return withClassLoader(() -> {
            String r = spider.playerContent(flag, id, vipFlags != null ? vipFlags : Collections.emptyList());
            return r != null ? r : "{}";
        });
    }

    @FunctionalInterface
    private interface SupplierWithException<T> {
        T get() throws Exception;
    }

    private <T> T withClassLoader(SupplierWithException<T> fn) throws Exception {
        ClassLoader prev = Thread.currentThread().getContextClassLoader();
        Thread.currentThread().setContextClassLoader(classLoader);
        try {
            return fn.get();
        } finally {
            Thread.currentThread().setContextClassLoader(prev);
        }
    }

    @Override
    public synchronized void close() {
        closeRequested = true;
        if (activeRefs == 0 && !closed) {
            closeInternal();
        }
    }

    private void closeInternal() {
        closed = true;
        for (Spider s : spiderCache.values()) {
            try {
                s.destroy();
            } catch (Throwable ignored) {
            }
        }
        spiderCache.clear();
        NativeGuardBridge.releaseArchive(sha256);
        try {
            classLoader.close();
        } catch (Throwable ignored) {
        }
    }
}
