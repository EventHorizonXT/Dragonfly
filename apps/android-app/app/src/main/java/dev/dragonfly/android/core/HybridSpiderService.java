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

    private final ExecutorService ioPool = Executors.newFixedThreadPool(6);
    private final ExecutorService searchPool = Executors.newFixedThreadPool(8);
    private final Handler main = new Handler(Looper.getMainLooper());
    private final java.util.concurrent.atomic.AtomicLong searchSeq = new java.util.concurrent.atomic.AtomicLong(0);

    private volatile Models.ActiveRepo activeRepo;
    private volatile List<Models.RepoRecordItem> savedRepos = new ArrayList<>();
    private volatile String persistedHomeSiteKey = "";
    private volatile List<Models.LiveGroupItem> cachedLiveGroups = new ArrayList<>();
    private volatile int activeLiveSourceIndex = 0;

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
        return cachedLiveGroups;
    }

    public int getActiveLiveSourceIndex() {
        return activeLiveSourceIndex;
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
            activeRepo = Models.ActiveRepo.fromJson(data.optJSONObject("active_repo"));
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

    public void loadDetail(Context ctx, Models.SiteItem site, String vodId, ResultCallback<Models.VodDetailItem> cb) {
        Context appCtx = ctx.getApplicationContext();
        Models.ActiveRepo repo = activeRepo;
        ioPool.execute(() -> {
            try {
                Models.VodDetailItem det = loadDetailSync(appCtx, site, repo, vodId);
                if (det == null) throw new IllegalStateException("未获取到影片详情");
                main.post(() -> cb.onSuccess(det));
            } catch (Throwable t) {
                main.post(() -> cb.onError(t.getMessage() != null ? t.getMessage() : t.toString()));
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
    public void resolvePlay(Context ctx, Models.SiteItem site, String flag, String epUrl, ResultCallback<Models.PlayResolved> cb) {
        Context appCtx = ctx.getApplicationContext();
        Models.ActiveRepo repo = activeRepo;
        ioPool.execute(() -> {
            try {
                Models.PlayResolved resolved = resolvePlayRawSync(appCtx, site, repo, flag, epUrl);
                if (resolved.url == null || resolved.url.trim().isEmpty()) {
                    main.post(() -> cb.onError("未能解析出播放地址，请尝试切换线路或换源"));
                    return;
                }
                resolved.url = LocalProxyServer.normalizeProxyScheme(resolved.url);
                for (Models.QualityVariant q : resolved.variants) {
                    q.url = LocalProxyServer.normalizeProxyScheme(q.url);
                }

                // Localhost JAR proxy (/proxy?...) or local media proxy (/media/...) is always directly playable!
                if (WebViewSniffer.isLocalProxyUrl(resolved.url)) {
                    main.post(() -> cb.onSuccess(resolved));
                    return;
                }

                // Strictly respect TVBox protocol (fixes P0-09):
                // When spider explicitly returned parse=0 & jx=0 AND URL is NOT a known HTML video portal,
                // play it directly without leaking private cloud-drive / CDN URLs to third-party `parses`!
                boolean needsExternalParse = resolved.needSniff
                        || resolved.jx
                        || WebViewSniffer.isKnownWebPlayerPage(resolved.url);
                if (!needsExternalParse) {
                    main.post(() -> cb.onSuccess(resolved));
                    return;
                }

                // Try TVBox JSON parses (type == 1) first!
                if (repo != null && !repo.parses.isEmpty()) {
                    Models.PlayResolved fromParse = tryJsonParses(repo.parses, resolved.url);
                    if (fromParse != null && !fromParse.url.isEmpty()) {
                        main.post(() -> cb.onSuccess(fromParse));
                        return;
                    }
                }

                // Fall back to hidden WebViewSniffer!
                if (needsExternalParse) {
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
                    WebViewSniffer.sniff(appCtx, finalTarget, resolved.headers, 12_000L, new WebViewSniffer.Callback() {
                        @Override
                        public void onFound(String streamUrl, HashMap<String, String> headers) {
                            Models.PlayResolved out = new Models.PlayResolved();
                            out.url = streamUrl;
                            out.headers = headers;
                            cb.onSuccess(out);
                        }

                        @Override
                        public void onFailed(String reason) {
                            // Fall back to trying the original URL directly in ExoPlayer just in case
                            if (!resolved.url.isEmpty()) {
                                cb.onSuccess(resolved);
                            } else {
                                cb.onError(reason);
                            }
                        }
                    });
                    return;
                }

                main.post(() -> cb.onSuccess(resolved));
            } catch (Throwable t) {
                main.post(() -> cb.onError(t.getMessage() != null ? t.getMessage() : t.toString()));
            }
        });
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
        long mySeq = searchSeq.incrementAndGet();

        ioPool.execute(() -> {
            long deadlineNanos = System.nanoTime() + TimeUnit.SECONDS.toNanos(9);
            List<Future<?>> futures = new ArrayList<>();
            for (Models.SiteItem site : jarTargets) {
                futures.add(searchPool.submit(() -> {
                    if (searchSeq.get() != mySeq) return;
                    List<Models.VodItem> hits = new ArrayList<>();
                    try {
                        Spider sp = JarLoader.get().getSpider(appCtx, site, repo.spiderJar);
                        String json = sp.searchContent(kw, quickOnly);
                        hits.addAll(Models.parseSpiderVodList(json, site));
                    } catch (Throwable ignored) {
                    }
                    if (searchSeq.get() != mySeq) return;
                    int d = done.incrementAndGet();
                    if (!hits.isEmpty()) {
                        totalFound.addAndGet(hits.size());
                        List<Models.VodItem> copy = new CopyOnWriteArrayList<>(hits);
                        main.post(() -> {
                            if (searchSeq.get() == mySeq) cb.onBatch(copy, d, totalTasks);
                        });
                    }
                }));
            }

            if (!rustTargets.isEmpty()) {
                futures.add(searchPool.submit(() -> {
                    if (searchSeq.get() != mySeq) return;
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
                    if (searchSeq.get() != mySeq) return;
                    int d = done.incrementAndGet();
                    if (!hits.isEmpty()) {
                        totalFound.addAndGet(hits.size());
                        List<Models.VodItem> copy = new CopyOnWriteArrayList<>(hits);
                        main.post(() -> {
                            if (searchSeq.get() == mySeq) cb.onBatch(copy, d, totalTasks);
                        });
                    }
                }));
            }

            for (Future<?> f : futures) {
                long remaining = deadlineNanos - System.nanoTime();
                if (remaining <= 0 || searchSeq.get() != mySeq) {
                    f.cancel(true);
                    continue;
                }
                try {
                    f.get(remaining, TimeUnit.NANOSECONDS);
                } catch (Throwable ignored) {
                    f.cancel(true);
                }
            }
            if (searchSeq.get() == mySeq) {
                main.post(() -> {
                    if (searchSeq.get() == mySeq) cb.onComplete(totalFound.get(), totalTasks, totalTasks);
                });
            }
        });
    }

    /**
     * Loads Live IPTV sources with automatic cascade failover across backup sources in the repo
     * (plus standalone user-configured Live URLs stored in SQLite KV `custom_live_url`).
     */
    public void loadLiveCascade(int startIndex, ResultCallback<List<Models.LiveGroupItem>> cb) {
        ioPool.execute(() -> {
            List<Models.LiveSourceItem> sources = new ArrayList<>();
            String customLiveUrl = CoreBridge.getKvSync("custom_live_url");
            String customLiveName = CoreBridge.getKvSync("custom_live_name");
            if (customLiveUrl != null && !customLiveUrl.trim().isEmpty()) {
                Models.LiveSourceItem custom = new Models.LiveSourceItem();
                custom.name = (customLiveName != null && !customLiveName.trim().isEmpty()) ? customLiveName.trim() : "自定义直播源";
                custom.url = customLiveUrl.trim();
                sources.add(custom);
            }
            if (activeRepo != null) {
                sources.addAll(activeRepo.lives);
            }
            if (sources.isEmpty()) {
                main.post(() -> cb.onError("当前未配置直播源，可在「配置」里单独添加直播地址"));
                return;
            }
            String lastErr = "直播源加载失败";
            for (int i = Math.max(0, startIndex); i < sources.size(); i++) {
                Models.LiveSourceItem src = sources.get(i);
                try {
                    JSONObject env = CoreBridge.loadLiveSync(src.url);
                    if (env.optBoolean("ok", false)) {
                        List<Models.LiveGroupItem> groups = Models.parseRustLiveGroups(env.optJSONArray("data"));
                        if (!groups.isEmpty()) {
                            cachedLiveGroups = groups;
                            activeLiveSourceIndex = i;
                            main.post(() -> cb.onSuccess(groups));
                            return;
                        }
                    } else {
                        lastErr = env.optString("error", lastErr);
                    }
                } catch (Throwable t) {
                    lastErr = t.getMessage() != null ? t.getMessage() : lastErr;
                }
            }
            String err = lastErr;
            main.post(() -> cb.onError(err));
        });
    }
}
