package dev.dragonfly.android.core;

import android.content.Context;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;

import com.github.catvod.crawler.Spider;

import org.json.JSONArray;
import org.json.JSONObject;

import java.net.URLEncoder;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.concurrent.CopyOnWriteArrayList;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

import okhttp3.Request;
import okhttp3.Response;

/**
 * Unified Hybrid Spider & Config Service (FongMi-grade):
 * - Executes Android TVBox `csp_*` sites via REAL `DexClassLoader` (`JarLoader`)
 * - Falls back seamlessly to shared Rust `core-ffi` (`CoreBridge`) for CMS / T4 / JS / drpy2 / XBPQ / AppYsV2 / Alist / WebDAV / Douban
 * - Runs concurrent streaming multi-site aggregate search across ALL JAR + Rust sites
 * - Resolves JSON `parses` (`type=1`) and falls back to `WebViewSniffer` for `parse=1` / `jx=1`
 */
public final class HybridSpiderService {
    private static final String TAG = "HybridSpiderService";
    private static final HybridSpiderService INSTANCE = new HybridSpiderService();

    private static final long DETAIL_CACHE_TTL_MS = 90_000L;
    private static final long PLAY_CACHE_TTL_MS = 45_000L;

    private static final class TimedEntry<T> {
        final T value;
        final long expiresAt;

        TimedEntry(T value, long ttlMs) {
            this.value = value;
            this.expiresAt = System.currentTimeMillis() + ttlMs;
        }

        boolean isValid() {
            return System.currentTimeMillis() < expiresAt;
        }
    }

    private final java.util.Map<String, TimedEntry<Models.VodDetailItem>> detailCache =
            Collections.synchronizedMap(new java.util.LinkedHashMap<String, TimedEntry<Models.VodDetailItem>>(32, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(java.util.Map.Entry<String, TimedEntry<Models.VodDetailItem>> eldest) {
                    return size() > 24;
                }
            });
    private final java.util.Map<String, TimedEntry<Models.PlayResolved>> playCache =
            Collections.synchronizedMap(new java.util.LinkedHashMap<String, TimedEntry<Models.PlayResolved>>(48, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(java.util.Map.Entry<String, TimedEntry<Models.PlayResolved>> eldest) {
                    return size() > 32;
                }
            });

    private final ExecutorService ioPool = Executors.newFixedThreadPool(8);
    private final ExecutorService searchPool = Executors.newFixedThreadPool(8);
    private final ExecutorService prefetchPool = Executors.newFixedThreadPool(2);
    private final Handler main = new Handler(Looper.getMainLooper());
    private final java.util.concurrent.atomic.AtomicLong searchSeq = new java.util.concurrent.atomic.AtomicLong(0);
    private final java.util.concurrent.atomic.AtomicLong detailSearchSeq = new java.util.concurrent.atomic.AtomicLong(0);
    private final java.util.concurrent.atomic.AtomicLong repoGeneration = new java.util.concurrent.atomic.AtomicLong(1);
    private final java.util.concurrent.atomic.AtomicLong liveLoadSeq = new java.util.concurrent.atomic.AtomicLong(0);
    /** H15: Atomic `(activeRepo, repoGeneration)` snapshot preventing split-brain JAR/cache key pairing. */
    private static final class RepoSnapshot {
        final Models.ActiveRepo repo;
        final long generation;

        RepoSnapshot(Models.ActiveRepo repo, long generation) {
            this.repo = repo;
            this.generation = generation;
        }
    }

    private RepoSnapshot snapshotRepo() {
        synchronized (liveCacheLock) {
            return new RepoSnapshot(activeRepo, repoGeneration.get());
        }
    }

    /** H16: Immutable generation-tagged snapshot keeping live groups & active source index coherent. */
    private static final class LiveCacheSnapshot {
        final long repoGen;
        final List<Models.LiveGroupItem> groups;
        final int activeSourceIndex;

        LiveCacheSnapshot(long repoGen, List<Models.LiveGroupItem> groups, int activeSourceIndex) {
            this.repoGen = repoGen;
            this.groups = groups != null ? Collections.unmodifiableList(new ArrayList<>(groups)) : Collections.emptyList();
            this.activeSourceIndex = activeSourceIndex;
        }
    }

    private final Object liveCacheLock = new Object();

    private volatile Models.ActiveRepo activeRepo;
    private volatile String activeRepoFingerprint = "";
    private volatile List<Models.RepoRecordItem> savedRepos = new ArrayList<>();
    private volatile String persistedHomeSiteKey = "";
    private volatile LiveCacheSnapshot liveCacheSnapshot = new LiveCacheSnapshot(1L, Collections.emptyList(), 0);

    private HybridSpiderService() {
    }

    public static HybridSpiderService get() {
        return INSTANCE;
    }

    public Models.ActiveRepo getActiveRepo() {
        return activeRepo;
    }

    public List<Models.RepoRecordItem> getSavedRepos() {
        return savedRepos;
    }

    public String getPersistedHomeSiteKey() {
        return persistedHomeSiteKey;
    }

    public List<Models.LiveGroupItem> getCachedLiveGroups() {
        LiveCacheSnapshot snap = liveCacheSnapshot;
        return snap.repoGen == repoGeneration.get() ? snap.groups : Collections.emptyList();
    }

    public int getActiveLiveSourceIndex() {
        LiveCacheSnapshot snap = liveCacheSnapshot;
        return snap.repoGen == repoGeneration.get() ? snap.activeSourceIndex : 0;
    }

    /**
     * Executes a standard TVBox T4 HTTP Spider Bridge request (`GET /t4?site=<key>&...`) so
     * macOS / Windows / Linux / iOS Dragonfly clients on the same LAN can transparently run
     * Android-only `csp_*Guard` JAR spiders hosted on this Android device!
     */
    public String executeT4BridgeSync(Context ctx, java.util.Map<String, String> params, String lanBaseUrl) throws Exception {
        Context appCtx = ctx.getApplicationContext();
        Models.ActiveRepo repo = activeRepo;
        if (repo == null) {
            return new JSONObject().put("error", "Android 节点尚未激活订阅仓").toString();
        }
        String siteKey = params.get("site");
        if (siteKey == null || siteKey.trim().isEmpty()) {
            JSONArray arr = new JSONArray();
            for (Models.SiteItem s : repo.sites) {
                JSONObject o = new JSONObject();
                o.put("key", s.key);
                o.put("name", s.name);
                o.put("api", s.api);
                o.put("searchable", s.searchable);
                o.put("quick_search", s.quickSearch);
                o.put("is_jar", s.isJarSpider());
                arr.put(o);
            }
            return new JSONObject()
                    .put("repo_name", repo.name)
                    .put("sites", arr)
                    .toString();
        }

        Models.SiteItem site = repo.findSite(siteKey.trim());
        if (site == null) {
            return new JSONObject().put("error", "未找到站点: " + siteKey).toString();
        }

        String play = params.get("play");
        String ids = params.get("ids");
        String wd = params.get("wd");
        String t = params.get("t");
        String pg = params.get("pg");
        if (pg == null || pg.trim().isEmpty()) pg = "1";
        String flag = params.get("flag");
        if (flag == null) flag = "";

        String rawJson;
        if (site.isJarSpider()) {
            Spider sp = JarLoader.get().getSpider(appCtx, site, repo.spiderJar);
            if (play != null && !play.trim().isEmpty()) {
                rawJson = sp.playerContent(flag, play.trim(), repo.flags);
            } else if (ids != null && !ids.trim().isEmpty()) {
                List<String> idList = java.util.Arrays.asList(ids.trim().split(","));
                rawJson = sp.detailContent(idList);
            } else if (wd != null && !wd.trim().isEmpty()) {
                rawJson = sp.searchContent(wd.trim(), false);
            } else if (t != null && !t.trim().isEmpty()) {
                HashMap<String, String> extMap = new HashMap<>();
                String extB64 = params.get("extend");
                if (extB64 != null && !extB64.trim().isEmpty()) {
                    try {
                        byte[] dec = android.util.Base64.decode(extB64.trim(), android.util.Base64.URL_SAFE | android.util.Base64.NO_PADDING | android.util.Base64.NO_WRAP);
                        JSONObject extObj = new JSONObject(new String(dec, java.nio.charset.StandardCharsets.UTF_8));
                        java.util.Iterator<String> it = extObj.keys();
                        while (it.hasNext()) {
                            String k = it.next();
                            extMap.put(k, extObj.optString(k, ""));
                        }
                    } catch (Throwable ignored) {
                    }
                }
                rawJson = sp.categoryContent(t.trim(), pg.trim(), !extMap.isEmpty(), extMap);
            } else {
                rawJson = sp.homeContent(true);
                try {
                    JSONObject obj = new JSONObject(rawJson != null ? rawJson : "{}");
                    JSONArray list = obj.optJSONArray("list");
                    if (list == null || list.length() == 0) {
                        String hv = sp.homeVideoContent();
                        if (hv != null && !hv.trim().isEmpty()) {
                            JSONObject hvObj = new JSONObject(hv);
                            if (hvObj.has("list")) {
                                obj.put("list", hvObj.optJSONArray("list"));
                                rawJson = obj.toString();
                            }
                        }
                    }
                } catch (Throwable ignored) {
                }
            }
        } else {
            // Non-JAR sites can also be bridged via Rust CoreBridge
            JSONObject env;
            if (play != null && !play.trim().isEmpty()) {
                env = CoreBridge.resolvePlaySync(site.key, flag, play.trim());
            } else if (ids != null && !ids.trim().isEmpty()) {
                env = CoreBridge.getDetailSync(site.key, ids.trim());
            } else if (t != null && !t.trim().isEmpty()) {
                env = CoreBridge.getCategorySync(site.key, t.trim(), Integer.parseInt(pg.trim()));
            } else {
                env = CoreBridge.getHomeSync(site.key);
            }
            rawJson = env.opt("data") != null ? env.opt("data").toString() : "{}";
        }

        if (rawJson == null || rawJson.trim().isEmpty()) {
            rawJson = "{}";
        }
        // Rewrite loopback proxy URLs to this Android device's LAN IP so Mac/iOS/Win players can stream them!
        if (lanBaseUrl != null && !lanBaseUrl.isEmpty()) {
            String localPrefix = LocalProxyServer.getBaseUrl() + "/proxy";
            String lanPrefix = lanBaseUrl + "/proxy";
            rawJson = rawJson.replace(localPrefix, lanPrefix)
                    .replace("proxy://", lanPrefix + "?");
        }
        return rawJson;
    }

    public interface ResultCallback<T> {
        void onSuccess(T data);
        void onError(String message);
    }

    public interface SearchStreamCallback {
        void onBatch(List<Models.VodItem> newItems, int doneSites, int totalSites);
        void onComplete(int totalItems, int doneSites, int totalSites);
    }

    public void bootstrap(Context ctx, ResultCallback<Models.ActiveRepo> cb) {
        Context appCtx = ctx.getApplicationContext();
        ioPool.execute(() -> {
            try {
                CoreBridge.initAppSync(appCtx.getFilesDir().getAbsolutePath());
                CloudDriveStore.get().loadFromStorage(appCtx);
                refreshStateSync(appCtx);
                main.post(() -> cb.onSuccess(activeRepo));
            } catch (Throwable t) {
                main.post(() -> cb.onError(t.getMessage() != null ? t.getMessage() : t.toString()));
            }
        });
    }

    public void refreshStateSync(Context appCtx) throws Exception {
        refreshStateSync(appCtx, false);
    }

    public void refreshStateSync(Context appCtx, boolean forceInvalidate) throws Exception {
        JSONObject env = CoreBridge.getStateSync();
        if (!env.optBoolean("ok", false)) {
            throw new IllegalStateException(env.optString("error", "获取状态失败"));
        }
        JSONObject data = env.optJSONObject("data");
        List<Models.RepoRecordItem> list = new ArrayList<>();
        if (data != null) {
            JSONArray rArr = data.optJSONArray("repos");
            if (rArr != null) {
                for (int i = 0; i < rArr.length(); i++) {
                    list.add(Models.RepoRecordItem.fromJson(rArr.optJSONObject(i)));
                }
            }
            savedRepos = list;
            Models.ActiveRepo nextRepo = Models.ActiveRepo.fromJson(data.optJSONObject("active_repo"));
            String nextFp = repoFingerprint(nextRepo);
            synchronized (liveCacheLock) {
                activeRepo = nextRepo;
                if (forceInvalidate || !nextFp.equals(activeRepoFingerprint)) {
                    activeRepoFingerprint = nextFp;
                    // H15 + H16: Bump repository generation and atomically reset detail/play/live caches
                    // on repo switch, content change, or explicit refresh!
                    long nextGen = repoGeneration.incrementAndGet();
                    detailCache.clear();
                    playCache.clear();
                    liveCacheSnapshot = new LiveCacheSnapshot(nextGen, Collections.emptyList(), 0);
                }
            }
            persistedHomeSiteKey = data.isNull("home_site_key") ? "" : data.optString("home_site_key", "");
        }
        if (activeRepo != null && !activeRepo.spiderJar.isEmpty()) {
            JarLoader.get().preload(appCtx, activeRepo.spiderJar);
        }
    }

    /**
     * Picks the Home Site to open:
     * 1. User's persisted `home_site_key` for this repo (FongMi parity!)
     * 2. First site in repo
     */
    public Models.SiteItem resolveHomeSite() {
        Models.ActiveRepo repo = activeRepo;
        if (repo == null || repo.sites.isEmpty()) return null;
        if (persistedHomeSiteKey != null && !persistedHomeSiteKey.isEmpty()) {
            Models.SiteItem saved = repo.findSite(persistedHomeSiteKey);
            if (saved != null) return saved;
        }
        return repo.sites.get(0);
    }

    public void setHomeSite(Models.SiteItem site) {
        if (site == null || activeRepo == null) return;
        persistedHomeSiteKey = site.key;
        String repoId = activeRepo.id;
        String siteKey = site.key;
        ioPool.execute(() -> {
            try {
                CoreBridge.setHomeSiteSync(repoId, siteKey);
            } catch (Throwable ignored) {
            }
        });
    }

    public void loadHome(Context ctx, Models.SiteItem site, ResultCallback<Models.HomeResult> cb) {
        Context appCtx = ctx.getApplicationContext();
        Models.ActiveRepo repo = activeRepo;
        ioPool.execute(() -> {
            try {
                Models.HomeResult res = loadHomeSync(appCtx, site, repo);
                main.post(() -> cb.onSuccess(res));
            } catch (Throwable t) {
                Log.w(TAG, "loadHome failed for " + site.name + ": " + t.getMessage());
                main.post(() -> cb.onError(t.getMessage() != null ? t.getMessage() : t.toString()));
            }
        });
    }

    private Models.HomeResult loadHomeSync(Context appCtx, Models.SiteItem site, Models.ActiveRepo repo) throws Exception {
        if (site.isJarSpider()) {
            try {
                String spiderJar = repo != null ? repo.spiderJar : "";
                Spider sp = JarLoader.get().getSpider(appCtx, site, spiderJar);
                String homeJson = sp.homeContent(true);
                Models.HomeResult res = Models.parseSpiderHome(homeJson, site);
                if (res.items.isEmpty()) {
                    try {
                        String hv = sp.homeVideoContent();
                        res.items.addAll(Models.parseSpiderVodList(hv, site));
                    } catch (Throwable ignored) {
                    }
                }
                if (res.items.isEmpty() && !res.categories.isEmpty()) {
                    int maxTry = Math.min(res.categories.size(), 3);
                    for (int ci = 0; ci < maxTry && res.items.isEmpty(); ci++) {
                        Models.CategoryItem cat = res.categories.get(ci);
                        try {
                            HashMap<String, String> defFilters = new HashMap<>();
                            for (Models.FilterGroup fg : cat.filters) {
                                if (!fg.values.isEmpty() && !fg.values.get(0).value.isEmpty()) {
                                    defFilters.put(fg.key, fg.values.get(0).value);
                                }
                            }
                            String catJson = sp.categoryContent(cat.id, "1", !defFilters.isEmpty(), defFilters);
                            List<Models.VodItem> loaded = Models.parseSpiderVodList(catJson, site);
                            if (loaded.isEmpty() && !defFilters.isEmpty()) {
                                catJson = sp.categoryContent(cat.id, "1", false, new HashMap<>());
                                loaded = Models.parseSpiderVodList(catJson, site);
                            }
                            res.items.addAll(loaded);
                        } catch (Throwable ignored) {
                        }
                    }
                }
                if (!res.categories.isEmpty() || !res.items.isEmpty()) {
                    return res;
                }
            } catch (Throwable jarErr) {
                Log.w(TAG, "JAR homeContent failed for " + site.key + ", trying Rust fallback: " + jarErr.getMessage());
            }
        }

        // Rust core-ffi path (CMS / T4 / JS / drpy2 / native Douban / AppYsV2 / XBPQ / Alist / WebDAV)
        JSONObject env = CoreBridge.getHomeSync(site.key);
        if (!env.optBoolean("ok", false)) {
            throw new IllegalStateException(env.optString("error", "加载首页失败"));
        }
        JSONObject data = env.optJSONObject("data");
        return Models.parseSpiderHome(data != null ? data.toString() : "{}", site);
    }

    public void loadCategory(Context ctx, Models.SiteItem site, String tid, int page, HashMap<String, String> filters, ResultCallback<List<Models.VodItem>> cb) {
        Context appCtx = ctx.getApplicationContext();
        Models.ActiveRepo repo = activeRepo;
        ioPool.execute(() -> {
            try {
                List<Models.VodItem> list = loadCategorySync(appCtx, site, repo, tid, page, filters);
                main.post(() -> cb.onSuccess(list));
            } catch (Throwable t) {
                main.post(() -> cb.onError(t.getMessage() != null ? t.getMessage() : t.toString()));
            }
        });
    }

    private List<Models.VodItem> loadCategorySync(Context appCtx, Models.SiteItem site, Models.ActiveRepo repo, String tid, int page, HashMap<String, String> filters) throws Exception {
        if (site.isJarSpider()) {
            try {
                Spider sp = JarLoader.get().getSpider(appCtx, site, repo != null ? repo.spiderJar : "");
                HashMap<String, String> ext = filters != null ? filters : new HashMap<>();
                String json = sp.categoryContent(tid, String.valueOf(page), !ext.isEmpty(), ext);
                return Models.parseSpiderVodList(json, site);
            } catch (Throwable jarErr) {
                Log.w(TAG, "JAR categoryContent failed for " + site.key + ": " + jarErr.getMessage());
            }
        }
        String filtersJson = (filters != null && !filters.isEmpty()) ? new JSONObject(filters).toString() : null;
        JSONObject env = filtersJson != null
                ? CoreBridge.getCategoryFilteredSync(site.key, tid, page, filtersJson)
                : CoreBridge.getCategorySync(site.key, tid, page);
        if (!env.optBoolean("ok", false)) {
            throw new IllegalStateException(env.optString("error", "加载分类失败"));
        }
        JSONObject wrap = new JSONObject();
        wrap.put("list", env.optJSONArray("data"));
        return Models.parseSpiderVodList(wrap, site);
    }

    /** H15: Delegates to {@link Models.ActiveRepo#computeFingerprint} for content-sensitive invalidation. */
    static String repoFingerprint(Models.ActiveRepo repo) {
        return Models.ActiveRepo.computeFingerprint(repo);
    }

    public long getRepoGeneration() {
        return repoGeneration.get();
    }

    public void clearSpiderCaches() {
        synchronized (liveCacheLock) {
            long nextGen = repoGeneration.incrementAndGet();
            detailCache.clear();
            playCache.clear();
            liveCacheSnapshot = new LiveCacheSnapshot(nextGen, Collections.emptyList(), 0);
        }
    }

    /**
     * Silently pre-resolves an upcoming episode (e.g. next episode on 玩偶哥哥 / Quark / UC)
     * into {@link #playCache} so episode switching starts with near-0ms spider latency.
     */
    public void prefetchPlay(Context ctx, Models.SiteItem site, String flag, String epUrl) {
        if (ctx == null || site == null || epUrl == null || epUrl.trim().isEmpty()) return;
        final RepoSnapshot repoSnap = snapshotRepo();
        final long reqRepoGen = repoSnap.generation;
        final Models.ActiveRepo repo = repoSnap.repo;
        final String key = playCacheKey(reqRepoGen, site, flag, epUrl);
        TimedEntry<Models.PlayResolved> existing = playCache.get(key);
        if (existing != null && existing.isValid()) return;
        final Context appCtx = ctx.getApplicationContext();
        prefetchPool.execute(() -> {
            try {
                if (repoGeneration.get() != reqRepoGen) return;
                Models.PlayResolved resolved = resolvePlayRawSync(appCtx, site, repo, flag, epUrl);
                if (repoGeneration.get() != reqRepoGen) return;
                if (resolved == null || resolved.url == null || resolved.url.trim().isEmpty()) return;
                resolved.url = LocalProxyServer.normalizeProxyScheme(resolved.url);
                for (Models.QualityVariant q : resolved.variants) {
                    q.url = LocalProxyServer.normalizeProxyScheme(q.url);
                }
                for (Models.SubtitleItem sub : resolved.subtitles) {
                    sub.url = LocalProxyServer.normalizeProxyScheme(sub.url);
                }
                for (Models.DanmakuItem dm : resolved.danmakuTracks) {
                    dm.url = LocalProxyServer.normalizeProxyScheme(dm.url);
                }
                if (resolved.danmaku != null && !resolved.danmaku.isEmpty()) {
                    resolved.danmaku = LocalProxyServer.normalizeProxyScheme(resolved.danmaku);
                }
                if (resolved.needSniff || resolved.jx) return;
                String low = resolved.url.toLowerCase(java.util.Locale.ROOT);
                if (low.contains("qr") && (low.endsWith(".png") || low.contains("qrcode"))) return;
                if (repoGeneration.get() == reqRepoGen) {
                    playCache.put(key, new TimedEntry<>(resolved, PLAY_CACHE_TTL_MS));
                }
            } catch (Throwable ignored) {
            }
        });
    }

    private static String playCacheKey(long repoGen, Models.SiteItem site, String flag, String epUrl) {
        return repoGen + "::" + (site != null ? site.key : "") + "::" + (flag != null ? flag : "") + "::" + epUrl;
    }

    private static String detailCacheKey(long repoGen, Models.SiteItem site, String vodId) {
        return repoGen + "::" + (site != null ? site.key : "") + "::" + vodId;
    }

    public void loadDetail(Context ctx, Models.SiteItem site, String vodId, ResultCallback<Models.VodDetailItem> cb) {
        final RepoSnapshot repoSnap = snapshotRepo();
        final long reqRepoGen = repoSnap.generation;
        final Models.ActiveRepo repo = repoSnap.repo;
        String cacheKey = detailCacheKey(reqRepoGen, site, vodId);
        TimedEntry<Models.VodDetailItem> cached = detailCache.get(cacheKey);
        if (cached != null && cached.isValid() && cached.value != null) {
            main.post(() -> {
                if (repoGeneration.get() == reqRepoGen) cb.onSuccess(cached.value);
            });
            return;
        }
        Context appCtx = ctx.getApplicationContext();
        ioPool.execute(() -> {
            try {
                if (repoGeneration.get() != reqRepoGen) return;
                Models.VodDetailItem det = loadDetailSync(appCtx, site, repo, vodId);
                if (repoGeneration.get() != reqRepoGen) return;
                if (det == null) throw new IllegalStateException("未获取到影片详情");
                if (!det.playLines.isEmpty()) {
                    detailCache.put(cacheKey, new TimedEntry<>(det, DETAIL_CACHE_TTL_MS));
                }
                main.post(() -> {
                    if (repoGeneration.get() == reqRepoGen) cb.onSuccess(det);
                });
            } catch (Throwable t) {
                main.post(() -> {
                    if (repoGeneration.get() == reqRepoGen) {
                        cb.onError(t.getMessage() != null ? t.getMessage() : t.toString());
                    }
                });
            }
        });
    }

    private Models.VodDetailItem loadDetailSync(Context appCtx, Models.SiteItem site, Models.ActiveRepo repo, String vodId) throws Exception {
        if (site.isJarSpider()) {
            try {
                Spider sp = JarLoader.get().getSpider(appCtx, site, repo != null ? repo.spiderJar : "");
                String json = sp.detailContent(Collections.singletonList(vodId));
                Models.VodDetailItem det = Models.parseSpiderDetail(json, site);
                if (det != null) {
                    if (det.vodId.isEmpty()) det.vodId = vodId;
                    return det;
                }
            } catch (Throwable jarErr) {
                Log.w(TAG, "JAR detailContent failed for " + site.key + ": " + jarErr.getMessage());
            }
        }
        JSONObject env = CoreBridge.getDetailSync(site.key, vodId);
        if (!env.optBoolean("ok", false)) {
            throw new IllegalStateException(env.optString("error", "加载详情失败"));
        }
        JSONObject data = env.optJSONObject("data");
        return Models.parseSpiderDetail(data != null ? data.toString() : "{}", site);
    }

    /**
     * Resolves an episode to a playable stream URL + HTTP headers:
     * 1. Invokes JAR `spider.playerContent(flag, id, vipFlags)` OR Rust `resolve_play`
     * 2. Normalizes `proxy://` and plays localhost `/proxy` & direct video URLs immediately
     * 3. If `parse == 1` or `jx == 1` or non-direct URL -> tries `repo.parses` JSON (`type=1`) first
     * 4. If still a webpage -> runs `WebViewSniffer` to capture the real `.m3u8` / `.mp4` + headers!
     */
    public WebViewSniffer.CancelHandle resolvePlay(Context ctx, Models.SiteItem site, String flag, String epUrl, ResultCallback<Models.PlayResolved> cb) {
        Context appCtx = ctx.getApplicationContext();
        // H15: Capture activeRepo and repoGeneration atomically under liveCacheLock together!
        final RepoSnapshot repoSnap = snapshotRepo();
        final Models.ActiveRepo repo = repoSnap.repo;
        final long reqRepoGen = repoSnap.generation;
        java.util.concurrent.atomic.AtomicBoolean cancelled = new java.util.concurrent.atomic.AtomicBoolean(false);
        java.util.concurrent.atomic.AtomicReference<WebViewSniffer.CancelHandle> sniffRef =
                new java.util.concurrent.atomic.AtomicReference<>(null);
        WebViewSniffer.CancelHandle handle = () -> {
            cancelled.set(true);
            WebViewSniffer.CancelHandle h = sniffRef.getAndSet(null);
            if (h != null) h.cancel();
        };

        final String cacheKey = playCacheKey(reqRepoGen, site, flag, epUrl);
        TimedEntry<Models.PlayResolved> hit = playCache.get(cacheKey);
        if (hit != null && hit.isValid() && hit.value != null) {
            Models.PlayResolved cachedVal = hit.value;
            main.post(() -> {
                if (!cancelled.get() && repoGeneration.get() == reqRepoGen) cb.onSuccess(cachedVal);
            });
            return handle;
        }

        ioPool.execute(() -> {
            if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
            try {
                Models.PlayResolved resolved = resolvePlayRawSync(appCtx, site, repo, flag, epUrl);
                if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                if (resolved.url == null || resolved.url.trim().isEmpty()) {
                    main.post(() -> {
                        if (!cancelled.get() && repoGeneration.get() == reqRepoGen) {
                            cb.onError("未能解析出播放地址，请尝试切换线路或换源");
                        }
                    });
                    return;
                }
                resolved.url = LocalProxyServer.normalizeProxyScheme(resolved.url);
                for (Models.QualityVariant q : resolved.variants) {
                    q.url = LocalProxyServer.normalizeProxyScheme(q.url);
                }
                for (Models.SubtitleItem sub : resolved.subtitles) {
                    sub.url = LocalProxyServer.normalizeProxyScheme(sub.url);
                }
                for (Models.DanmakuItem dm : resolved.danmakuTracks) {
                    dm.url = LocalProxyServer.normalizeProxyScheme(dm.url);
                }
                if (resolved.danmaku != null && !resolved.danmaku.isEmpty()) {
                    resolved.danmaku = LocalProxyServer.normalizeProxyScheme(resolved.danmaku);
                }

                // Localhost JAR proxy (/proxy?...) or local media proxy (/media/...) is always directly playable!
                if (WebViewSniffer.isLocalProxyUrl(resolved.url)) {
                    if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                    String lowUrl = resolved.url.toLowerCase(java.util.Locale.ROOT);
                    if (!lowUrl.contains("qrcode") && !lowUrl.contains("/qr/")) {
                        playCache.put(cacheKey, new TimedEntry<>(resolved, PLAY_CACHE_TTL_MS));
                    }
                    main.post(() -> {
                        if (!cancelled.get() && repoGeneration.get() == reqRepoGen) cb.onSuccess(resolved);
                    });
                    return;
                }

                // Strictly respect TVBox protocol (fixes P0-09):
                // When spider explicitly returned parse=0 & jx=0 AND URL is NOT a known HTML video portal,
                // play it directly without leaking private cloud-drive / CDN URLs to third-party `parses`!
                boolean needsExternalParse = resolved.needSniff
                        || resolved.jx
                        || WebViewSniffer.isKnownWebPlayerPage(resolved.url);
                if (!needsExternalParse) {
                    if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                    String lowUrl = resolved.url.toLowerCase(java.util.Locale.ROOT);
                    if (!lowUrl.contains("qrcode") && !lowUrl.contains("/qr/")) {
                        playCache.put(cacheKey, new TimedEntry<>(resolved, PLAY_CACHE_TTL_MS));
                    }
                    main.post(() -> {
                        if (!cancelled.get() && repoGeneration.get() == reqRepoGen) cb.onSuccess(resolved);
                    });
                    return;
                }

                // Try TVBox JSON parses (type == 1) first!
                if (repo != null && !repo.parses.isEmpty()) {
                    Models.PlayResolved fromParse = tryJsonParses(repo.parses, resolved.url);
                    if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                    if (fromParse != null && !fromParse.url.isEmpty()) {
                        fromParse.url = LocalProxyServer.normalizeProxyScheme(fromParse.url);
                        for (Models.QualityVariant q : fromParse.variants) {
                            q.url = LocalProxyServer.normalizeProxyScheme(q.url);
                        }
                        for (Models.SubtitleItem sub : fromParse.subtitles) {
                            sub.url = LocalProxyServer.normalizeProxyScheme(sub.url);
                        }
                        if (fromParse.subtitles.isEmpty() && !resolved.subtitles.isEmpty()) {
                            fromParse.subtitles.addAll(resolved.subtitles);
                        }
                        if (fromParse.danmakuTracks.isEmpty() && !resolved.danmakuTracks.isEmpty()) {
                            fromParse.danmakuTracks.addAll(resolved.danmakuTracks);
                        }
                        if (fromParse.danmaku.isEmpty() && !resolved.danmaku.isEmpty()) {
                            fromParse.danmaku = resolved.danmaku;
                        }
                        if (repoGeneration.get() == reqRepoGen) {
                            playCache.put(cacheKey, new TimedEntry<>(fromParse, PLAY_CACHE_TTL_MS));
                            main.post(() -> {
                                if (!cancelled.get() && repoGeneration.get() == reqRepoGen) {
                                    cb.onSuccess(fromParse);
                                }
                            });
                        }
                        return;
                    }
                }

                // Fall back to hidden WebViewSniffer!
                if (needsExternalParse) {
                    if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                    String sniffTarget = resolved.url;
                    if (resolved.jx && repo != null) {
                        // Prefer first type=0 web parse if jx=1
                        for (Models.ParseItem p : repo.parses) {
                            if (p.type == 0 && (p.url.startsWith("http://") || p.url.startsWith("https://"))) {
                                sniffTarget = p.url + URLEncoder.encode(resolved.url, "UTF-8");
                                break;
                            }
                        }
                    }
                    String finalTarget = sniffTarget;
                    WebViewSniffer.CancelHandle sh = WebViewSniffer.sniff(appCtx, finalTarget, resolved.headers, 12_000L, new WebViewSniffer.Callback() {
                        @Override
                        public void onFound(String streamUrl, HashMap<String, String> headers) {
                            sniffRef.set(null);
                            if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                            Models.PlayResolved out = new Models.PlayResolved();
                            out.url = streamUrl;
                            out.headers = headers;
                            if (!resolved.subtitles.isEmpty()) {
                                out.subtitles.addAll(resolved.subtitles);
                            }
                            if (!resolved.danmakuTracks.isEmpty()) {
                                out.danmakuTracks.addAll(resolved.danmakuTracks);
                            }
                            out.danmaku = resolved.danmaku;
                            cb.onSuccess(out);
                        }

                        @Override
                        public void onFailed(String reason) {
                            sniffRef.set(null);
                            if (cancelled.get() || repoGeneration.get() != reqRepoGen) return;
                            // Fall back to trying the original URL directly in ExoPlayer just in case
                            if (!resolved.url.isEmpty()) {
                                cb.onSuccess(resolved);
                            } else {
                                cb.onError(reason);
                            }
                        }
                    });
                    sniffRef.set(sh);
                    if (cancelled.get() || repoGeneration.get() != reqRepoGen) {
                        WebViewSniffer.CancelHandle h = sniffRef.getAndSet(null);
                        if (h != null) h.cancel();
                    }
                    return;
                }

                main.post(() -> {
                    if (!cancelled.get() && repoGeneration.get() == reqRepoGen) cb.onSuccess(resolved);
                });
            } catch (Throwable t) {
                if (!cancelled.get() && repoGeneration.get() == reqRepoGen) {
                    main.post(() -> {
                        if (!cancelled.get() && repoGeneration.get() == reqRepoGen) {
                            cb.onError(t.getMessage() != null ? t.getMessage() : t.toString());
                        }
                    });
                }
            }
        });
        return handle;
    }

    private Models.PlayResolved resolvePlayRawSync(Context appCtx, Models.SiteItem site, Models.ActiveRepo repo, String flag, String epUrl) throws Exception {
        if (site != null && site.isJarSpider()) {
            try {
                Spider sp = JarLoader.get().getSpider(appCtx, site, repo != null ? repo.spiderJar : "");
                List<String> vipFlags = repo != null ? repo.flags : Collections.emptyList();
                String json = sp.playerContent(flag, epUrl, vipFlags);
                Models.PlayResolved pr = Models.parseSpiderPlay(json);
                if (!pr.url.isEmpty()) return pr;
            } catch (Throwable jarErr) {
                Log.w(TAG, "JAR playerContent failed for " + site.key + ": " + jarErr.getMessage());
            }
        }
        if (site != null) {
            try {
                JSONObject env = CoreBridge.resolvePlaySync(site.key, flag, epUrl);
                if (env.optBoolean("ok", false)) {
                    JSONObject data = env.optJSONObject("data");
                    if (data != null) {
                        Models.PlayResolved pr = Models.parseSpiderPlay(data.toString());
                        if (!pr.url.isEmpty()) return pr;
                    }
                }
            } catch (Throwable ignored) {
            }
        }
        Models.PlayResolved direct = new Models.PlayResolved();
        direct.url = epUrl;
        return direct;
    }

    private Models.PlayResolved tryJsonParses(List<Models.ParseItem> parses, String rawUrl) {
        String encoded;
        try {
            encoded = URLEncoder.encode(rawUrl, "UTF-8");
        } catch (Throwable e) {
            return null;
        }
        int tried = 0;
        for (Models.ParseItem p : parses) {
            if (p.type != 1 || !(p.url.startsWith("http://") || p.url.startsWith("https://"))) continue;
            if (tried++ >= 4) break;
            String reqUrl = p.url.endsWith("=") ? (p.url + encoded)
                    : (p.url.contains("?") ? (p.url + "&url=" + encoded) : (p.url + "?url=" + encoded));
            try {
                Request req = new Request.Builder()
                        .url(reqUrl)
                        .header("User-Agent", HttpClients.TVBOX_UA)
                        .build();
                try (Response resp = HttpClients.get().newCall(req).execute()) {
                    if (resp.isSuccessful() && resp.body() != null) {
                        Models.PlayResolved pr = Models.parseSpiderPlay(resp.body().string());
                        if (!pr.url.isEmpty() && WebViewSniffer.looksLikeDirectVideo(pr.url)) {
                            return pr;
                        }
                    }
                }
            } catch (Throwable ignored) {
            }
        }
        return null;
    }

    /**
     * Concurrent streaming aggregate search across ALL searchable JAR + Rust sites!
     * Powers both the Search screen AND Detail screen automatic cross-site source matching ("换源").
     */
    public void searchAllSites(Context ctx, String keyword, String excludeSiteKey, boolean quickOnly, SearchStreamCallback cb) {
        Context appCtx = ctx.getApplicationContext();
        Models.ActiveRepo repo = activeRepo;
        if (repo == null || keyword == null || keyword.trim().isEmpty()) {
            main.post(() -> cb.onComplete(0, 0, 0));
            return;
        }

        List<Models.SiteItem> targets = new ArrayList<>();
        for (Models.SiteItem s : repo.sites) {
            if (!s.searchable || s.isDouban()) continue;
            if (excludeSiteKey != null && excludeSiteKey.equals(s.key)) continue;
            if (quickOnly && !s.quickSearch) continue;
            targets.add(s);
        }
        if (targets.isEmpty() && quickOnly) {
            for (Models.SiteItem s : repo.sites) {
                if (!s.searchable || s.isDouban()) continue;
                if (excludeSiteKey != null && excludeSiteKey.equals(s.key)) continue;
                targets.add(s);
            }
        }

        List<Models.SiteItem> jarTargets = new ArrayList<>();
        List<Models.SiteItem> rustTargets = new ArrayList<>();
        for (Models.SiteItem s : targets) {
            if (s.isJarSpider()) {
                if (jarTargets.size() < 28) jarTargets.add(s);
            } else {
                rustTargets.add(s);
            }
        }
        int totalTasks = jarTargets.size() + (rustTargets.isEmpty() ? 0 : 1);
        if (totalTasks == 0) {
            main.post(() -> cb.onComplete(0, 0, 0));
            return;
        }

        AtomicInteger done = new AtomicInteger(0);
        AtomicInteger totalFound = new AtomicInteger(0);
        String kw = keyword.trim();
        final boolean isDetailScope = excludeSiteKey != null && !excludeSiteKey.isEmpty();
        final java.util.concurrent.atomic.AtomicLong activeSeq = isDetailScope ? detailSearchSeq : searchSeq;
        long mySeq = activeSeq.incrementAndGet();

        ioPool.execute(() -> {
            long deadlineNanos = System.nanoTime() + TimeUnit.SECONDS.toNanos(9);
            List<Future<?>> futures = new ArrayList<>();
            for (Models.SiteItem site : jarTargets) {
                futures.add(searchPool.submit(() -> {
                    if (activeSeq.get() != mySeq) return;
                    List<Models.VodItem> hits = new ArrayList<>();
                    try {
                        Spider sp = JarLoader.get().getSpider(appCtx, site, repo.spiderJar);
                        String json = sp.searchContent(kw, quickOnly);
                        hits.addAll(Models.parseSpiderVodList(json, site));
                    } catch (Throwable ignored) {
                    }
                    if (activeSeq.get() != mySeq) return;
                    int d = done.incrementAndGet();
                    if (!hits.isEmpty()) {
                        totalFound.addAndGet(hits.size());
                        List<Models.VodItem> copy = new CopyOnWriteArrayList<>(hits);
                        main.post(() -> {
                            if (activeSeq.get() == mySeq) cb.onBatch(copy, d, totalTasks);
                        });
                    }
                }));
            }

            if (!rustTargets.isEmpty()) {
                futures.add(searchPool.submit(() -> {
                    if (activeSeq.get() != mySeq) return;
                    List<Models.VodItem> hits = new ArrayList<>();
                    try {
                        JSONObject env = CoreBridge.searchJsonSync(kw, 1);
                        if (env.optBoolean("ok", false)) {
                            JSONObject data = env.optJSONObject("data");
                            List<Models.VodItem> all = Models.parseSpiderVodList(data, null);
                            for (Models.VodItem item : all) {
                                if (excludeSiteKey != null && excludeSiteKey.equals(item.siteKey)) continue;
                                Models.SiteItem matched = repo.findSite(item.siteKey);
                                if (matched != null) item.siteName = matched.name;
                                hits.add(item);
                            }
                        }
                    } catch (Throwable ignored) {
                    }
                    if (activeSeq.get() != mySeq) return;
                    int d = done.incrementAndGet();
                    if (!hits.isEmpty()) {
                        totalFound.addAndGet(hits.size());
                        List<Models.VodItem> copy = new CopyOnWriteArrayList<>(hits);
                        main.post(() -> {
                            if (activeSeq.get() == mySeq) cb.onBatch(copy, d, totalTasks);
                        });
                    }
                }));
            }

            for (Future<?> f : futures) {
                long remaining = deadlineNanos - System.nanoTime();
                if (remaining <= 0 || activeSeq.get() != mySeq) {
                    f.cancel(true);
                    continue;
                }
                try {
                    f.get(remaining, TimeUnit.NANOSECONDS);
                } catch (Throwable ignored) {
                    f.cancel(true);
                }
            }
            if (activeSeq.get() == mySeq) {
                main.post(() -> {
                    if (activeSeq.get() == mySeq) cb.onComplete(totalFound.get(), totalTasks, totalTasks);
                });
            }
        });
    }

    /**
     * Loads Live IPTV sources with automatic cascade failover across backup sources in the repo
     * (plus standalone user-configured Live URLs stored in SQLite KV `custom_live_url`).
     * H16: Returns a cancellable handle and binds delivery & cache updates to a monotonic generation
     * so rapid source switches or Activity teardown can never deliver out-of-order callbacks.
     */
    public WebViewSniffer.CancelHandle loadLiveCascade(int startIndex, ResultCallback<Models.LiveCatalogPayload> cb) {
        return loadLiveCascade(startIndex, null, cb);
    }

    public WebViewSniffer.CancelHandle loadLiveCascade(
            int startIndex,
            String preferredRepoSourceUrl,
            ResultCallback<Models.LiveCatalogPayload> cb) {
        final long mySeq = liveLoadSeq.incrementAndGet();
        final java.util.concurrent.atomic.AtomicBoolean cancelled =
                new java.util.concurrent.atomic.AtomicBoolean(false);
        final java.util.concurrent.atomic.AtomicReference<java.util.concurrent.Future<?>> activeFuture =
                new java.util.concurrent.atomic.AtomicReference<>(null);
        // R7-02: One shared budget of EXACTLY 3 total snapshot attempts (initial + up to 2 retries
        // across any combination of worker-thread and main-thread repository generation changes).
        final Models.LiveAttemptBudget attemptBudget = new Models.LiveAttemptBudget(3);
        submitLiveCascadeAttempt(mySeq, cancelled, activeFuture, startIndex, preferredRepoSourceUrl, cb, attemptBudget);
        return () -> {
            cancelled.set(true);
            synchronized (liveCacheLock) {
                liveLoadSeq.compareAndSet(mySeq, mySeq + 1L);
            }
            java.util.concurrent.Future<?> f = activeFuture.getAndSet(null);
            if (f != null) {
                f.cancel(true);
            }
        };
    }

    /**
     * H16 + R7-02 + R4-01: Runs a coherent snapshot-bound live cascade load using one shared attempt
     * budget (`attemptBudget`, max 3 total snapshot attempts). Cancelled or superseded (`liveLoadSeq != mySeq`)
     * requests exit silently; if the active repository generation changes while THIS request is still
     * current and uncancelled, automatic loads retry within the shared budget and explicit repository
     * selections deliver an explicit expiry error so the activity spinner never hangs!
     */
    private void submitLiveCascadeAttempt(
            final long mySeq,
            final java.util.concurrent.atomic.AtomicBoolean cancelled,
            final java.util.concurrent.atomic.AtomicReference<java.util.concurrent.Future<?>> activeFuture,
            final int startIndex,
            final String preferredRepoSourceUrl,
            final ResultCallback<Models.LiveCatalogPayload> cb,
            final Models.LiveAttemptBudget attemptBudget) {
        if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
        final boolean isExplicitRepoSelection =
                preferredRepoSourceUrl != null && !preferredRepoSourceUrl.trim().isEmpty();
        java.util.concurrent.Future<?> future = ioPool.submit(() -> {
            while (true) {
                if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                if (!attemptBudget.tryConsumeAttempt()) {
                    deliverLiveErrorIfCurrent(mySeq, cancelled, cb, "仓库正在更新，请稍后重试加载直播源");
                    return;
                }
                final RepoSnapshot repoSnap = snapshotRepo();
                final long reqRepoGen = repoSnap.generation;
                final Models.ActiveRepo initialRepoSnap = repoSnap.repo;

                List<Models.LiveSourceItem> sources = new ArrayList<>();
                // R4-01 + H16: Read the single unified CustomLiveSource record via FIFO KV executor
                // so saves/clears from BOTH Settings and Live drawer are strictly visible in order!
                Models.CustomLiveSource customSrc = CoreBridge.loadCustomLiveSourceSync();
                if (customSrc != null && customSrc.hasUrl()) {
                    Models.LiveSourceItem custom = new Models.LiveSourceItem();
                    custom.name = customSrc.displayName();
                    custom.url = customSrc.url;
                    custom.isCustom = true;
                    sources.add(custom);
                }
                if (initialRepoSnap != null) {
                    sources.addAll(initialRepoSnap.lives);
                }
                if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                if (repoGeneration.get() != reqRepoGen) {
                    if (isExplicitRepoSelection) {
                        deliverLiveErrorIfCurrent(mySeq, cancelled, cb, "所选仓库直播源已变更，请重新打开列表选择");
                        return;
                    }
                    continue;
                }
                if (sources.isEmpty()) {
                    boolean cleared = false;
                    synchronized (liveCacheLock) {
                        if (!cancelled.get() && liveLoadSeq.get() == mySeq && repoGeneration.get() == reqRepoGen) {
                            liveCacheSnapshot = new LiveCacheSnapshot(reqRepoGen, Collections.emptyList(), 0);
                            cleared = true;
                        }
                    }
                    if (!cleared) {
                        if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                        if (isExplicitRepoSelection) {
                            deliverLiveErrorIfCurrent(mySeq, cancelled, cb, "所选仓库直播源已变更，请重新打开列表选择");
                            return;
                        }
                        continue;
                    }
                    main.post(() -> {
                        if (cancelled.get() || liveLoadSeq.get() != mySeq || cb == null) return;
                        if (repoGeneration.get() != reqRepoGen) {
                            if (isExplicitRepoSelection) {
                                cb.onError("所选仓库直播源已变更，请重新打开列表选择");
                            } else if (attemptBudget.remaining() > 0) {
                                submitLiveCascadeAttempt(mySeq, cancelled, activeFuture, startIndex, null, cb, attemptBudget);
                            } else {
                                cb.onError("仓库正在更新，请稍后重试加载直播源");
                            }
                            return;
                        }
                        cb.onError("当前未配置直播源，可在「配置」里单独添加直播地址");
                    });
                    return;
                }
                int resolvedStart = Models.CustomLiveSource.resolveSourceStartIndex(
                        sources, preferredRepoSourceUrl, startIndex);
                if (resolvedStart == Models.CustomLiveSource.SOURCE_NOT_FOUND) {
                    deliverLiveErrorIfCurrent(mySeq, cancelled, cb, "所选仓库直播源已变更，请重新打开列表选择");
                    return;
                }
                String lastErr = "直播源加载失败";
                boolean repoChangedMidFetch = false;
                for (int i = Math.max(0, resolvedStart); i < sources.size(); i++) {
                    if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                    if (repoGeneration.get() != reqRepoGen) {
                        repoChangedMidFetch = true;
                        break;
                    }
                    Models.LiveSourceItem src = sources.get(i);
                    try {
                        JSONObject env = CoreBridge.loadLiveSync(src.url);
                        if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                        if (repoGeneration.get() != reqRepoGen) {
                            repoChangedMidFetch = true;
                            break;
                        }
                        if (env.optBoolean("ok", false)) {
                            List<Models.LiveGroupItem> groups = Models.parseRustLiveGroups(env.optJSONArray("data"));
                            if (!groups.isEmpty()) {
                                boolean published = false;
                                synchronized (liveCacheLock) {
                                    if (!cancelled.get() && liveLoadSeq.get() == mySeq && repoGeneration.get() == reqRepoGen) {
                                        liveCacheSnapshot = new LiveCacheSnapshot(reqRepoGen, groups, i);
                                        published = true;
                                    }
                                }
                                if (!published) {
                                    if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                                    repoChangedMidFetch = true;
                                    break;
                                }
                                final Models.LiveCatalogPayload payload =
                                        new Models.LiveCatalogPayload(groups, src.url, src.isCustom);
                                main.post(() -> {
                                    if (cancelled.get() || liveLoadSeq.get() != mySeq || cb == null) return;
                                    if (repoGeneration.get() != reqRepoGen) {
                                        if (isExplicitRepoSelection) {
                                            cb.onError("所选仓库直播源已变更，请重新打开列表选择");
                                        } else if (attemptBudget.remaining() > 0) {
                                            submitLiveCascadeAttempt(mySeq, cancelled, activeFuture, startIndex, null, cb, attemptBudget);
                                        } else {
                                            cb.onError("仓库正在更新，请稍后重试加载直播源");
                                        }
                                        return;
                                    }
                                    cb.onSuccess(payload);
                                });
                                return;
                            }
                        } else {
                            lastErr = env.optString("error", lastErr);
                        }
                    } catch (Throwable t) {
                        lastErr = t.getMessage() != null ? t.getMessage() : lastErr;
                    }
                }
                if (repoChangedMidFetch || repoGeneration.get() != reqRepoGen) {
                    if (cancelled.get() || liveLoadSeq.get() != mySeq) return;
                    if (isExplicitRepoSelection) {
                        deliverLiveErrorIfCurrent(mySeq, cancelled, cb, "所选仓库直播源已变更，请重新打开列表选择");
                        return;
                    }
                    continue;
                }
                final String err = lastErr;
                main.post(() -> {
                    if (cancelled.get() || liveLoadSeq.get() != mySeq || cb == null) return;
                    if (repoGeneration.get() != reqRepoGen) {
                        if (isExplicitRepoSelection) {
                            cb.onError("所选仓库直播源已变更，请重新打开列表选择");
                        } else if (attemptBudget.remaining() > 0) {
                            submitLiveCascadeAttempt(mySeq, cancelled, activeFuture, startIndex, null, cb, attemptBudget);
                        } else {
                            cb.onError("仓库正在更新，请稍后重试加载直播源");
                        }
                        return;
                    }
                    cb.onError(err);
                });
                return;
            }
        });
        activeFuture.set(future);
        if (cancelled.get()) {
            future.cancel(true);
        }
    }

    private void deliverLiveErrorIfCurrent(
            final long mySeq,
            final java.util.concurrent.atomic.AtomicBoolean cancelled,
            final ResultCallback<Models.LiveCatalogPayload> cb,
            final String message) {
        main.post(() -> {
            if (!cancelled.get() && liveLoadSeq.get() == mySeq && cb != null) {
                cb.onError(message);
            }
        });
    }
}
