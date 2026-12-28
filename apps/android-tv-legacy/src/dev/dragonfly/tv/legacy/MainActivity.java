package dev.dragonfly.tv.legacy;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.DialogInterface;
import android.content.Intent;
import android.graphics.Typeface;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.widget.AdapterView;
import android.widget.BaseAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.GridView;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * Dragonfly TV (Android 4.4+ / 32-bit armeabi-v7a) thin native UI shell.
 *
 * Strictly Cinema Editorial Flat (0 blur, 0 shadow, high-contrast amber D-Pad focus)
 * powered 100% by the shared Rust core (`libdragonfly_core.so`).
 */
public class MainActivity extends Activity {
    private static final int TAB_DISCOVER = 0;
    private static final int TAB_LIVE = 1;
    private static final int TAB_SEARCH = 2;
    private static final int TAB_LIBRARY = 3;
    private static final int TAB_SETTINGS = 4;

    private int activeTab = TAB_DISCOVER;
    private final List<Button> navButtons = new ArrayList<Button>();
    private LinearLayout mainShellCol;
    private FrameLayout contentHost;
    private TextView headerStatus;
    private Button discoverMoreBtn;

    // Active subscription state
    private String activeRepoId = "";
    private String activeRepoName = "未导入订阅仓";
    private String activeSpiderJar = "";
    private JSONArray savedRepos = new JSONArray();
    private JSONArray sites = new JSONArray();
    private JSONArray liveSources = new JSONArray();
    private int activeSiteIndex = 0;
    private String activeCategoryTid = "";
    private int activePage = 1;

    private JSONArray homeCategories = new JSONArray();
    private final List<JSONObject> gridItems = new ArrayList<JSONObject>();
    private VodGridAdapter discoverAdapter;

    // HIG-30 / HIG-31 / HIG-44 / HIG-81: Library cache, pagination, search seq & focus memory
    private final List<JSONObject> cachedHistoryItems = new ArrayList<JSONObject>();
    private final List<JSONObject> cachedFavoriteItems = new ArrayList<JSONObject>();
    private int historyLimit = 20;
    private int favoritesLimit = 30;
    private int libraryReqSeq = 0;
    private int searchReqSeq = 0;
    private View lastFocusBeforeDetail = null;
    private Object lastFocusTagBeforeDetail = null;

    // Detail overlay state
    private ScrollView detailOverlay;

    // In-app update state (pure android.* API 19 safe; powered by Rust core-ffi + rustls-tls)
    private static final String ROUTE_GH_PROXY_COM = "gh_proxy_com";
    private static final String ROUTE_GH_PROXY_NET = "gh_proxy_net";
    private static final String ROUTE_GITHUB_DIRECT = "github_direct";
    private static final String[] UPDATE_ROUTES = new String[]{
            ROUTE_GH_PROXY_COM, ROUTE_GH_PROXY_NET, ROUTE_GITHUB_DIRECT
    };
    private static final String UPDATE_PLATFORM_TV = "android_tv_universal";
    private static final long AUTO_CHECK_THROTTLE_SEC = 6L * 3600L;

    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private String updateRoute = ROUTE_GH_PROXY_COM;
    private boolean updateAutoCheck = true;
    private String updateSkippedVersion = null;
    private Long updateLastCheckedAt = null;
    private JSONObject cachedUpdateData = null;
    private String lastLegacyUpdateError = null;
    private boolean coreInitInFlight = false;
    private boolean coreInitFailed = false;
    private String coreInitError = null;
    private boolean initialUpdatePrefsLoaded = false;
    private boolean updateCheckInFlight = false;
    private boolean autoCheckAttempted = false;
    private boolean legacyDestroyed = false;
    private AlertDialog activeUpdateDialog = null;
    private Runnable activeUpdatePollTask = null;
    private long activeUpdateTaskId = 0L;
    private boolean activeUpdateTaskTerminal = true;
    private int updateDialogGen = 0;
    private int updateCheckSeq = 0;
    private int updatePrefsSeq = 0;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        LegacyProxyServer.startIfNeeded();
        buildShell();
        bootstrapCore();
    }

    private void buildShell() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(TvTheme.BG_CANVAS);

        LinearLayout col = new LinearLayout(this);
        mainShellCol = col;
        col.setOrientation(LinearLayout.VERTICAL);

        // Top 10-foot TV navigation bar (HIG-15: 5% TV overscan safe area)
        int safeH = TvTheme.safeH(this);
        int safeV = TvTheme.safeV(this);
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setBackgroundColor(TvTheme.BG_SURFACE);
        topBar.setPadding(safeH, safeV, safeH, TvTheme.dp(this, 12));

        TextView brand = new TextView(this);
        brand.setText("Dragonfly TV");
        brand.setTextColor(TvTheme.ACCENT_AMBER);
        brand.setTextSize(20);
        brand.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams brandLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        brandLp.rightMargin = TvTheme.dp(this, 24);
        topBar.addView(brand, brandLp);

        String[] labels = new String[]{"发现", "直播", "搜索", "历史与收藏", "订阅仓"};
        navButtons.clear();
        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            Button btn = makeChipButton(labels[i], i == activeTab);
            btn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    switchTab(idx);
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = TvTheme.dp(this, 10);
            topBar.addView(btn, lp);
            navButtons.add(btn);
        }

        View spacer = new View(this);
        topBar.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));

        headerStatus = new TextView(this);
        headerStatus.setText("Android 4.4+ · 32位极速版");
        headerStatus.setTextColor(TvTheme.TEXT_MUTED);
        headerStatus.setTextSize(13);
        topBar.addView(headerStatus);

        col.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        contentHost = new FrameLayout(this);
        contentHost.setPadding(safeH, TvTheme.dp(this, 14), safeH, safeV);
        col.addView(contentHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        root.addView(col, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Fullscreen detail modal overlay
        detailOverlay = new ScrollView(this);
        detailOverlay.setBackgroundColor(TvTheme.BG_CANVAS);
        detailOverlay.setVisibility(View.GONE);
        root.addView(detailOverlay, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        setContentView(root);
        renderActiveTab();
    }

    private void bootstrapCore() {
        if (coreInitInFlight) return;
        coreInitInFlight = true;
        coreInitFailed = false;
        coreInitError = null;
        String dataDir = getFilesDir().getAbsolutePath();
        headerStatus.setText("正在启动 Rust 核心...");
        if (activeTab == TAB_SETTINGS) {
            renderActiveTab();
        }
        CoreBridge.initApp(dataDir, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                coreInitInFlight = false;
                if (legacyDestroyed) return;
                if (!ok) {
                    coreInitFailed = true;
                    coreInitError = TvTheme.humanizeError(error, "核心初始化异常，请稍后重试");
                    headerStatus.setText("核心启动失败：" + coreInitError);
                    toast("核心启动失败：" + coreInitError);
                    if (activeTab == TAB_SETTINGS) {
                        renderActiveTab();
                    }
                    return;
                }
                coreInitFailed = false;
                coreInitError = null;
                refreshCoreState(true);
                loadLegacyUpdatePrefs();
            }
        });
    }

    private void refreshCoreState(final boolean loadHomeIfReady) {
        CoreBridge.getState(new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) return;
                JSONObject data = env.optJSONObject("data");
                if (data == null) return;
                JSONArray reposArr = data.optJSONArray("repos");
                savedRepos = reposArr != null ? reposArr : new JSONArray();
                JSONObject active = data.optJSONObject("active_repo");
                if (active != null) {
                    activeRepoId = active.optString("id", "");
                    activeRepoName = active.optString("name", "已激活订阅仓");
                    activeSpiderJar = active.isNull("spider_jar") ? "" : active.optString("spider_jar", "");
                    if (activeSpiderJar.length() > 0) {
                        LegacyJarLoader.get().preload(MainActivity.this, activeSpiderJar);
                    }
                    sites = active.optJSONArray("sites");
                    if (sites == null) sites = new JSONArray();
                    liveSources = active.optJSONArray("lives");
                    if (liveSources == null) liveSources = new JSONArray();
                    String savedHomeKey = data.isNull("home_site_key") ? "" : data.optString("home_site_key", "");
                    if (savedHomeKey.length() > 0) {
                        for (int i = 0; i < sites.length(); i++) {
                            JSONObject s = sites.optJSONObject(i);
                            if (s != null && savedHomeKey.equals(s.optString("key", ""))) {
                                activeSiteIndex = i;
                                break;
                            }
                        }
                    }
                    if (activeSiteIndex >= sites.length()) activeSiteIndex = 0;
                    headerStatus.setText(activeRepoName + " · " + sites.length() + " 站点 / " + liveSources.length() + " 直播源");
                    if (loadHomeIfReady && sites.length() > 0) {
                        loadActiveSiteHome();
                    } else {
                        renderActiveTab();
                    }
                } else {
                    activeRepoId = "";
                    activeRepoName = "未导入订阅仓";
                    sites = new JSONArray();
                    liveSources = new JSONArray();
                    headerStatus.setText("请先在「订阅仓」导入 TVBox 配置地址");
                    renderActiveTab();
                }
            }
        });
    }

    private void switchTab(int tab) {
        activeTab = tab;
        for (int i = 0; i < navButtons.size(); i++) {
            styleChipButton(navButtons.get(i), i == activeTab);
        }
        renderActiveTab();
    }

    private void renderActiveTab() {
        contentHost.removeAllViews();
        switch (activeTab) {
            case TAB_DISCOVER:
                renderDiscoverTab();
                break;
            case TAB_LIVE:
                renderLiveTab();
                break;
            case TAB_SEARCH:
                renderSearchTab();
                break;
            case TAB_LIBRARY:
                renderLibraryTab();
                break;
            case TAB_SETTINGS:
                renderSettingsTab();
                break;
            default:
                break;
        }
    }

    private void renderDiscoverTab() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);

        if (sites.length() == 0) {
            box.addView(makeEmptyState(
                    "尚未配置影视订阅源",
                    "按遥控器进入顶部「订阅仓」导入任意 TVBox / CatVod JSON 或图片隐写接口，即可解锁全部影视与 IPTV 直播。",
                    "前往订阅仓",
                    new View.OnClickListener() {
                        @Override
                        public void onClick(View v) { switchTab(TAB_SETTINGS); }
                    }));
            contentHost.addView(box);
            return;
        }

        // Site selector row (with full Home Site picker dialog + persistence)
        HorizontalScrollView siteScroll = new HorizontalScrollView(this);
        siteScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout siteRow = new LinearLayout(this);
        siteRow.setOrientation(LinearLayout.HORIZONTAL);
        Button pickAllBtn = makePrimaryButton("切换首页源(" + sites.length() + ")");
        pickAllBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                showAllSitesPicker();
            }
        });
        LinearLayout.LayoutParams pickLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pickLp.rightMargin = TvTheme.dp(this, 10);
        siteRow.addView(pickAllBtn, pickLp);

        for (int i = 0; i < Math.min(sites.length(), 25); i++) {
            final int idx = i;
            JSONObject s = sites.optJSONObject(i);
            final String siteKey = s != null ? s.optString("key", "") : "";
            final String label = s != null ? s.optString("name", "源" + (i + 1)) : "源";
            Button b = makeChipButton(label, i == activeSiteIndex);
            b.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    selectHomeSiteByIndex(idx, siteKey, label);
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = TvTheme.dp(this, 8);
            siteRow.addView(b, lp);
        }
        siteScroll.addView(siteRow);
        LinearLayout.LayoutParams scLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        scLp.bottomMargin = TvTheme.dp(this, 10);
        box.addView(siteScroll, scLp);

        // Category tabs row
        if (homeCategories.length() > 0) {
            HorizontalScrollView catScroll = new HorizontalScrollView(this);
            catScroll.setHorizontalScrollBarEnabled(false);
            LinearLayout catRow = new LinearLayout(this);
            catRow.setOrientation(LinearLayout.HORIZONTAL);

            Button allBtn = makeChipButton("推荐首页", activeCategoryTid.length() == 0);
            allBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    activeCategoryTid = "";
                    activePage = 1;
                    loadActiveSiteHome();
                }
            });
            LinearLayout.LayoutParams lp0 = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp0.rightMargin = TvTheme.dp(this, 8);
            catRow.addView(allBtn, lp0);

            for (int i = 0; i < Math.min(homeCategories.length(), 20); i++) {
                JSONObject c = homeCategories.optJSONObject(i);
                if (c == null) continue;
                final String tid = c.optString("type_id", "");
                String cname = c.optString("type_name", "分类");
                Button cb = makeChipButton(cname, tid.equals(activeCategoryTid));
                cb.setOnClickListener(new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        activeCategoryTid = tid;
                        activePage = 1;
                        loadCategoryPage(false);
                    }
                });
                LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                clp.rightMargin = TvTheme.dp(this, 8);
                catRow.addView(cb, clp);
            }
            catScroll.addView(catRow);
            LinearLayout.LayoutParams cslp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            cslp.bottomMargin = TvTheme.dp(this, 12);
            box.addView(catScroll, cslp);
        }

        // 5-column TV Poster Grid
        GridView grid = new GridView(this);
        grid.setNumColumns(5);
        grid.setHorizontalSpacing(TvTheme.dp(this, 14));
        grid.setVerticalSpacing(TvTheme.dp(this, 16));
        grid.setSelector(TvTheme.focusableBox(this, 0x00000000, TvTheme.BG_ACTIVE, 10, 2));
        discoverAdapter = new VodGridAdapter(gridItems);
        grid.setAdapter(discoverAdapter);
        grid.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> p, View v, int pos, long id) {
                if (pos < gridItems.size()) {
                    openDetail(gridItems.get(pos));
                }
            }
        });
        box.addView(grid, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        if (activeCategoryTid.length() > 0) {
            discoverMoreBtn = makeChipButton("加载第 " + (activePage + 1) + " 页", false);
            discoverMoreBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    activePage += 1;
                    loadCategoryPage(true);
                }
            });
            LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            mlp.topMargin = TvTheme.dp(this, 8);
            mlp.gravity = Gravity.CENTER_HORIZONTAL;
            box.addView(discoverMoreBtn, mlp);
        } else {
            discoverMoreBtn = null;
        }

        contentHost.addView(box);
    }

    private JSONObject findSiteByKey(String siteKey) {
        if (siteKey == null) return null;
        for (int i = 0; i < sites.length(); i++) {
            JSONObject s = sites.optJSONObject(i);
            if (s != null && siteKey.equals(s.optString("key", ""))) return s;
        }
        return null;
    }

    private boolean isLegacyJarSite(JSONObject s) {
        if (s == null) return false;
        String api = s.optString("api", "").trim();
        if (!api.startsWith("csp_")) return false;
        String jar = s.isNull("jar") ? "" : s.optString("jar", "").trim();
        return jar.length() > 0 || activeSpiderJar.length() > 0;
    }

    private static String extractExtString(JSONObject s) {
        Object ext = s.opt("ext");
        if (ext == null || ext == JSONObject.NULL) return "";
        return String.valueOf(ext);
    }

    private static JSONArray parseJarVodList(String rawJson, String siteKey) {
        JSONArray out = new JSONArray();
        try {
            JSONObject obj = new JSONObject(rawJson != null ? rawJson : "{}");
            JSONArray list = obj.optJSONArray("list");
            if (list != null) {
                for (int i = 0; i < list.length(); i++) {
                    JSONObject it = list.optJSONObject(i);
                    if (it == null) continue;
                    JSONObject norm = new JSONObject();
                    norm.put("site_key", siteKey);
                    norm.put("vod_id", it.optString("vod_id", ""));
                    norm.put("title", it.optString("vod_name", ""));
                    norm.put("poster", it.optString("vod_pic", ""));
                    norm.put("remarks", it.optString("vod_remarks", ""));
                    norm.put("year", it.optString("vod_year", ""));
                    out.put(norm);
                }
            }
        } catch (Throwable ignored) {
        }
        return out;
    }

    private void loadActiveSiteHome() {
        final JSONObject s = sites.optJSONObject(activeSiteIndex);
        if (s == null) return;
        final String siteKey = s.optString("key", "");
        headerStatus.setText("正在加载 " + s.optString("name", siteKey) + "...");

        if (isLegacyJarSite(s)) {
            new Thread(new Runnable() {
                @Override
                public void run() {
                    try {
                        com.github.catvod.crawler.Spider sp = LegacyJarLoader.get().getSpider(
                                MainActivity.this, siteKey, s.optString("api", ""),
                                extractExtString(s),
                                s.isNull("jar") ? "" : s.optString("jar", ""),
                                activeSpiderJar);
                        String raw = sp.homeContent(true);
                        JSONObject parsed = new JSONObject(raw != null && raw.trim().startsWith("{") ? raw : "{}");
                        final JSONArray cats = parsed.optJSONArray("class") != null ? parsed.optJSONArray("class") : new JSONArray();
                        JSONArray items = parseJarVodList(raw, siteKey);
                        if (items.length() == 0) {
                            try {
                                String hv = sp.homeVideoContent();
                                items = parseJarVodList(hv, siteKey);
                            } catch (Throwable ignored) {
                            }
                        }
                        if (items.length() == 0 && cats.length() > 0) {
                            JSONObject firstCat = cats.optJSONObject(0);
                            if (firstCat != null) {
                                String catRaw = sp.categoryContent(firstCat.optString("type_id", ""), "1", false, new java.util.HashMap<String, String>());
                                items = parseJarVodList(catRaw, siteKey);
                            }
                        }
                        final JSONArray finalItems = items;
                        if (cats.length() > 0 || finalItems.length() > 0) {
                            runOnUiThread(new Runnable() {
                                @Override
                                public void run() {
                                    homeCategories = cats;
                                    gridItems.clear();
                                    for (int i = 0; i < finalItems.length(); i++) {
                                        JSONObject it = finalItems.optJSONObject(i);
                                        if (it != null) gridItems.add(it);
                                    }
                                    headerStatus.setText(activeRepoName + " · " + gridItems.size() + " 部影片 (JAR)");
                                    if (activeTab == TAB_DISCOVER) renderActiveTab();
                                }
                            });
                            return;
                        }
                    } catch (Throwable ignored) {
                    }
                    runOnUiThread(new Runnable() {
                        @Override
                        public void run() {
                            loadActiveSiteHomeViaRust(siteKey);
                        }
                    });
                }
            }, "legacy-jar-home").start();
            return;
        }
        loadActiveSiteHomeViaRust(siteKey);
    }

    private void loadActiveSiteHomeViaRust(String siteKey) {
        CoreBridge.getHome(siteKey, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    toast("加载首页失败: " + error);
                    headerStatus.setText("加载失败: " + error);
                    return;
                }
                JSONObject data = env.optJSONObject("data");
                if (data == null) return;
                homeCategories = data.optJSONArray("categories");
                if (homeCategories == null) homeCategories = new JSONArray();
                gridItems.clear();
                JSONArray items = data.optJSONArray("items");
                if (items != null) {
                    for (int i = 0; i < items.length(); i++) {
                        JSONObject item = items.optJSONObject(i);
                        if (item != null) gridItems.add(item);
                    }
                }
                headerStatus.setText(activeRepoName + " · " + gridItems.size() + " 部影片");
                if (activeTab == TAB_DISCOVER) {
                    renderActiveTab();
                }
            }
        });
    }

    private void loadCategoryPage(final boolean append) {
        final JSONObject s = sites.optJSONObject(activeSiteIndex);
        if (s == null) return;
        final String siteKey = s.optString("key", "");
        headerStatus.setText("正在加载分类第 " + activePage + " 页...");
        if (isLegacyJarSite(s)) {
            final int reqPage = activePage;
            final String reqTid = activeCategoryTid;
            new Thread(new Runnable() {
                @Override
                public void run() {
                    try {
                        com.github.catvod.crawler.Spider sp = LegacyJarLoader.get().getSpider(
                                MainActivity.this, siteKey, s.optString("api", ""),
                                extractExtString(s),
                                s.isNull("jar") ? "" : s.optString("jar", ""),
                                activeSpiderJar);
                        String raw = sp.categoryContent(reqTid, String.valueOf(reqPage), false, new java.util.HashMap<String, String>());
                        final JSONArray arr = parseJarVodList(raw, siteKey);
                        runOnUiThread(new Runnable() {
                            @Override
                            public void run() {
                                if (!append) gridItems.clear();
                                for (int i = 0; i < arr.length(); i++) {
                                    JSONObject it = arr.optJSONObject(i);
                                    if (it != null) gridItems.add(it);
                                }
                                headerStatus.setText(activeRepoName + " · 当前 " + gridItems.size() + " 部");
                                if (activeTab == TAB_DISCOVER) {
                                    if (append && discoverAdapter != null) {
                                        discoverAdapter.notifyDataSetChanged();
                                        if (discoverMoreBtn != null) discoverMoreBtn.setText("加载第 " + (activePage + 1) + " 页");
                                    } else {
                                        renderActiveTab();
                                    }
                                }
                            }
                        });
                        return;
                    } catch (Throwable ignored) {
                    }
                    runOnUiThread(new Runnable() {
                        @Override
                        public void run() {
                            loadCategoryPageViaRust(siteKey, append);
                        }
                    });
                }
            }, "legacy-jar-cat").start();
            return;
        }
        loadCategoryPageViaRust(siteKey, append);
    }

    private void loadCategoryPageViaRust(String siteKey, final boolean append) {
        CoreBridge.getCategory(siteKey, activeCategoryTid, activePage, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    toast("加载分类失败: " + error);
                    return;
                }
                if (!append) gridItems.clear();
                JSONArray arr = env.optJSONArray("data");
                if (arr != null) {
                    for (int i = 0; i < arr.length(); i++) {
                        JSONObject item = arr.optJSONObject(i);
                        if (item != null) gridItems.add(item);
                    }
                }
                headerStatus.setText(activeRepoName + " · 当前 " + gridItems.size() + " 部");
                if (activeTab == TAB_DISCOVER) {
                    if (append && discoverAdapter != null) {
                        discoverAdapter.notifyDataSetChanged();
                        if (discoverMoreBtn != null) {
                            discoverMoreBtn.setText("加载第 " + (activePage + 1) + " 页");
                        }
                    } else {
                        renderActiveTab();
                    }
                }
            }
        });
    }

    private void renderLiveTab() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);

        TextView title = makeSectionTitle("IPTV 电视直播源（遥控器 ↑/↓ 换台 · OK 频道抽屉 · 0-9 数字直达）");
        box.addView(title);

        // Quick custom M3U / TXT input
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        final EditText liveInput = makeInput("输入 M3U / TXT 直播源 URL（支持 http:// 与 https://）");
        Button loadBtn = makePrimaryButton("加载并全屏播放");
        loadBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                String u = liveInput.getText().toString().trim();
                if (u.length() > 0) {
                    launchLivePlaylist(u);
                } else {
                    toast("请先输入直播源 URL");
                }
            }
        });
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ilp.rightMargin = TvTheme.dp(this, 12);
        row.addView(liveInput, ilp);
        row.addView(loadBtn);
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.bottomMargin = TvTheme.dp(this, 16);
        box.addView(row, rlp);

        if (liveSources.length() == 0) {
            box.addView(makeEmptyState(
                    "订阅仓中暂无内置直播源",
                    "你可以在上方直接输入任意 M3U / TVBox TXT 直播列表地址，或导入包含 lives 字段的订阅仓。",
                    null, null));
        } else {
            ScrollView sv = new ScrollView(this);
            LinearLayout list = new LinearLayout(this);
            list.setOrientation(LinearLayout.VERTICAL);
            for (int i = 0; i < liveSources.length(); i++) {
                JSONObject src = liveSources.optJSONObject(i);
                if (src == null) continue;
                final String name = src.optString("name", "直播源 #" + (i + 1));
                final String url = src.optString("url", "");
                Button b = makeChipButton("● " + name + "   (" + url + ")", false);
                b.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
                b.setSingleLine(true);
                b.setEllipsize(TextUtils.TruncateAt.MIDDLE);
                b.setOnClickListener(new View.OnClickListener() {
                    @Override
                    public void onClick(View v) { launchLivePlaylist(url); }
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.bottomMargin = TvTheme.dp(this, 10);
                list.addView(b, lp);
            }
            sv.addView(list);
            box.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        }

        contentHost.addView(box);
    }

    private void launchLivePlaylist(String url) {
        toast("正在解析直播源...");
        CoreBridge.loadLive(url, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    toast("解析直播源失败: " + error);
                    return;
                }
                JSONArray groups = env.optJSONArray("data");
                if (groups == null || groups.length() == 0) {
                    toast("未在直播源中发现有效频道");
                    return;
                }
                Intent intent = new Intent(MainActivity.this, PlayerActivity.class);
                intent.putExtra(PlayerActivity.EXTRA_MODE, "live");
                intent.putExtra(PlayerActivity.EXTRA_LIVE_GROUPS_JSON, groups.toString());
                intent.putExtra(PlayerActivity.EXTRA_LIVE_GROUP_INDEX, 0);
                intent.putExtra(PlayerActivity.EXTRA_LIVE_CHANNEL_INDEX, 0);
                startActivity(intent);
            }
        });
    }

    private void renderSearchTab() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);

        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        final EditText kwInput = makeInput("输入影片名称 / 演员（多站点 5s 并发聚合搜索）");
        Button searchBtn = makePrimaryButton("聚合搜索");
        final List<JSONObject> results = new ArrayList<JSONObject>();
        final VodGridAdapter searchAdapter = new VodGridAdapter(results);

        // HIG-44: Dedicated inline status + focusable Retry row
        final LinearLayout statusRow = new LinearLayout(this);
        statusRow.setOrientation(LinearLayout.HORIZONTAL);
        statusRow.setGravity(Gravity.CENTER_VERTICAL);
        statusRow.setVisibility(View.GONE);
        final TextView searchStatusTv = makeMutedLine("");
        final Button retrySearchBtn = makeChipButton("重试搜索", false);
        retrySearchBtn.setVisibility(View.GONE);
        LinearLayout.LayoutParams stLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        stLp.rightMargin = TvTheme.dp(this, 12);
        statusRow.addView(searchStatusTv, stLp);
        statusRow.addView(retrySearchBtn);

        final Runnable executeSearch = new Runnable() {
            @Override
            public void run() {
                final String kw = kwInput.getText().toString().trim();
                if (kw.length() == 0) {
                    toast("请输入搜索关键词");
                    return;
                }
                final int seq = ++searchReqSeq;
                // HIG-44: Clear stale results immediately when starting a new search
                results.clear();
                searchAdapter.notifyDataSetChanged();
                statusRow.setVisibility(View.VISIBLE);
                searchStatusTv.setTextColor(TvTheme.ACCENT_AMBER);
                searchStatusTv.setText("正在聚合搜索「" + kw + "」...");
                retrySearchBtn.setVisibility(View.GONE);
                headerStatus.setText("正在聚合搜索「" + kw + "」...");
                CoreBridge.searchJson(kw, 1, new CoreBridge.JsonCallback() {
                    @Override
                    public void onResult(boolean ok, JSONObject env, String error) {
                        if (seq != searchReqSeq || legacyDestroyed) {
                            return;
                        }
                        if (!ok || env == null) {
                            String friendly = TvTheme.humanizeError(error, "搜索失败，请检查网络或切换站点后重试");
                            headerStatus.setText("搜索失败");
                            statusRow.setVisibility(View.VISIBLE);
                            searchStatusTv.setTextColor(TvTheme.LIVE_RED);
                            searchStatusTv.setText("搜索失败：" + friendly);
                            retrySearchBtn.setVisibility(View.VISIBLE);
                            retrySearchBtn.requestFocus();
                            toast("搜索失败：" + friendly);
                            return;
                        }
                        JSONObject data = env.optJSONObject("data");
                        results.clear();
                        if (data != null) {
                            JSONArray arr = data.optJSONArray("items");
                            if (arr != null) {
                                for (int i = 0; i < arr.length(); i++) {
                                    JSONObject it = arr.optJSONObject(i);
                                    if (it != null) results.add(it);
                                }
                            }
                        }
                        searchAdapter.notifyDataSetChanged();
                        headerStatus.setText("搜索完成，找到 " + results.size() + " 条结果");
                        if (results.isEmpty()) {
                            statusRow.setVisibility(View.VISIBLE);
                            searchStatusTv.setTextColor(TvTheme.TEXT_MUTED);
                            searchStatusTv.setText("未找到与「" + kw + "」相关的影片，可更换关键词或重试");
                            retrySearchBtn.setVisibility(View.VISIBLE);
                        } else {
                            statusRow.setVisibility(View.GONE);
                            retrySearchBtn.setVisibility(View.GONE);
                        }
                    }
                });
            }
        };

        searchBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                executeSearch.run();
            }
        });
        retrySearchBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                executeSearch.run();
            }
        });

        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ilp.rightMargin = TvTheme.dp(this, 12);
        row.addView(kwInput, ilp);
        row.addView(searchBtn);
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.bottomMargin = TvTheme.dp(this, 10);
        box.addView(row, rlp);

        LinearLayout.LayoutParams srlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        srlp.bottomMargin = TvTheme.dp(this, 10);
        box.addView(statusRow, srlp);

        GridView grid = new GridView(this);
        grid.setNumColumns(5);
        grid.setHorizontalSpacing(TvTheme.dp(this, 14));
        grid.setVerticalSpacing(TvTheme.dp(this, 16));
        grid.setSelector(TvTheme.focusableBox(this, 0x00000000, TvTheme.BG_ACTIVE, 10, 2));
        grid.setAdapter(searchAdapter);
        grid.setOnItemClickListener(new AdapterView.OnItemClickListener() {
            @Override
            public void onItemClick(AdapterView<?> p, View v, int pos, long id) {
                if (pos < results.size()) openDetail(results.get(pos));
            }
        });
        box.addView(grid, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        contentHost.addView(box);
    }

    private static String formatLegacyDuration(long ms) {
        if (ms <= 0) return "00:00";
        long sec = ms / 1000L;
        long h = sec / 3600L;
        long m = (sec % 3600L) / 60L;
        long s = sec % 60L;
        if (h > 0) {
            return String.format(Locale.US, "%d:%02d:%02d", h, m, s);
        }
        return String.format(Locale.US, "%02d:%02d", m, s);
    }

    private void renderLibraryTab() {
        final int seq = ++libraryReqSeq;
        ScrollView sv = new ScrollView(this);
        final LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);

        box.addView(makeSectionTitle("最近观看（点击续播）"));
        final LinearLayout historyBox = new LinearLayout(this);
        historyBox.setOrientation(LinearLayout.VERTICAL);
        box.addView(historyBox);

        box.addView(makeSectionTitle("我的收藏"));
        final LinearLayout favBox = new LinearLayout(this);
        favBox.setOrientation(LinearLayout.VERTICAL);
        box.addView(favBox);

        loadLegacyHistorySection(historyBox, seq, null);
        loadLegacyFavoritesSection(favBox, seq, null);

        sv.addView(box);
        contentHost.addView(sv);
    }

    private void loadLegacyHistorySection(final LinearLayout historyBox, final int seq, final Object restoreTag) {
        if (cachedHistoryItems.isEmpty()) {
            historyBox.removeAllViews();
            historyBox.addView(makeMutedLine("正在加载观看记录..."));
        }
        CoreBridge.listHistory(historyLimit + 1, 0, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (seq != libraryReqSeq || legacyDestroyed || activeTab != TAB_LIBRARY) return;
                Object focusTag = restoreTag;
                View cur = getCurrentFocus();
                if (focusTag == null && cur != null && cur.getTag() instanceof String
                        && ((String) cur.getTag()).startsWith("hist:")) {
                    focusTag = cur.getTag();
                }
                historyBox.removeAllViews();
                if (!ok || env == null) {
                    // HIG-30: Preserve cached history & show retry banner instead of pretending empty
                    String msg = TvTheme.humanizeError(error, "读取观看记录失败，请重试");
                    historyBox.addView(makeLibraryErrorRow(msg, "hist:retry", new Runnable() {
                        @Override
                        public void run() {
                            loadLegacyHistorySection(historyBox, seq, "hist:retry");
                        }
                    }));
                    renderHistoryItemsInto(historyBox, cachedHistoryItems, false, seq);
                    restoreFocusByTagIn(historyBox, focusTag);
                    return;
                }
                JSONArray arr = env.optJSONArray("data");
                cachedHistoryItems.clear();
                boolean hasMore = false;
                if (arr != null) {
                    hasMore = arr.length() > historyLimit;
                    int count = Math.min(arr.length(), historyLimit);
                    for (int i = 0; i < count; i++) {
                        JSONObject h = arr.optJSONObject(i);
                        if (h != null) cachedHistoryItems.add(h);
                    }
                }
                if (cachedHistoryItems.isEmpty()) {
                    historyBox.addView(makeMutedLine("暂无观看记录"));
                    return;
                }
                renderHistoryItemsInto(historyBox, cachedHistoryItems, hasMore, seq);
                restoreFocusByTagIn(historyBox, focusTag);
            }
        });
    }

    private void renderHistoryItemsInto(final LinearLayout historyBox, List<JSONObject> items,
                                        boolean hasMore, final int seq) {
        for (int i = 0; i < items.size(); i++) {
            final JSONObject h = items.get(i);
            String epName = h.optString("episode_name", "");
            String timeStr = formatLegacyDuration(h.optLong("position_ms", 0));
            String label = h.optString("title", "影片")
                    + (epName.length() > 0 ? " · " + epName : "")
                    + "  (" + timeStr + ")";
            Button b = makeChipButton(label, false);
            b.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
            b.setTag("hist:" + h.optString("site_key", "") + "::" + h.optString("vod_id", ""));
            b.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    JSONObject stub = new JSONObject();
                    try {
                        stub.put("site_key", h.optString("site_key"));
                        stub.put("vod_id", h.optString("vod_id"));
                        stub.put("title", h.optString("title"));
                        stub.put("poster", h.optString("poster"));
                        stub.put("play_flag", h.optString("play_flag", ""));
                        stub.put("episode_index", h.optInt("episode_index", 0));
                        stub.put("resume_ms", h.optLong("position_ms", 0));
                    } catch (Throwable ignored) {}
                    openDetail(stub);
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = TvTheme.dp(MainActivity.this, 8);
            historyBox.addView(b, lp);
        }
        if (hasMore) {
            // HIG-31: Pagination for older history items preserving focus
            final String anchorTag = !items.isEmpty()
                    ? ("hist:" + items.get(items.size() - 1).optString("site_key", "")
                    + "::" + items.get(items.size() - 1).optString("vod_id", ""))
                    : "hist:more";
            Button moreBtn = makeChipButton("加载更多历史（当前显示 " + items.size() + " 条）", false);
            moreBtn.setTag("hist:more");
            moreBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    historyLimit += 20;
                    loadLegacyHistorySection(historyBox, seq, anchorTag);
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = TvTheme.dp(MainActivity.this, 10);
            historyBox.addView(moreBtn, lp);
        }
    }

    private void loadLegacyFavoritesSection(final LinearLayout favBox, final int seq, final Object restoreTag) {
        if (cachedFavoriteItems.isEmpty()) {
            favBox.removeAllViews();
            favBox.addView(makeMutedLine("正在加载我的收藏..."));
        }
        CoreBridge.listFavorites(favoritesLimit + 1, 0, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (seq != libraryReqSeq || legacyDestroyed || activeTab != TAB_LIBRARY) return;
                Object focusTag = restoreTag;
                View cur = getCurrentFocus();
                if (focusTag == null && cur != null && cur.getTag() instanceof String
                        && ((String) cur.getTag()).startsWith("fav:")) {
                    focusTag = cur.getTag();
                }
                favBox.removeAllViews();
                if (!ok || env == null) {
                    // HIG-30: Preserve cached favorites & show retry banner
                    String msg = TvTheme.humanizeError(error, "读取收藏列表失败，请重试");
                    favBox.addView(makeLibraryErrorRow(msg, "fav:retry", new Runnable() {
                        @Override
                        public void run() {
                            loadLegacyFavoritesSection(favBox, seq, "fav:retry");
                        }
                    }));
                    renderFavoriteItemsInto(favBox, cachedFavoriteItems, false, seq);
                    restoreFocusByTagIn(favBox, focusTag);
                    return;
                }
                JSONArray arr = env.optJSONArray("data");
                cachedFavoriteItems.clear();
                boolean hasMore = false;
                if (arr != null) {
                    hasMore = arr.length() > favoritesLimit;
                    int count = Math.min(arr.length(), favoritesLimit);
                    for (int i = 0; i < count; i++) {
                        JSONObject f = arr.optJSONObject(i);
                        if (f != null) cachedFavoriteItems.add(f);
                    }
                }
                if (cachedFavoriteItems.isEmpty()) {
                    favBox.addView(makeMutedLine("暂无收藏影片"));
                    return;
                }
                renderFavoriteItemsInto(favBox, cachedFavoriteItems, hasMore, seq);
                restoreFocusByTagIn(favBox, focusTag);
            }
        });
    }

    private void renderFavoriteItemsInto(final LinearLayout favBox, List<JSONObject> items,
                                         boolean hasMore, final int seq) {
        for (int i = 0; i < items.size(); i++) {
            final JSONObject f = items.get(i);
            Button b = makeChipButton("★ " + f.optString("title", "收藏"), false);
            b.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
            b.setTag("fav:" + f.optString("site_key", "") + "::" + f.optString("vod_id", ""));
            b.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) { openDetail(f); }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = TvTheme.dp(MainActivity.this, 8);
            favBox.addView(b, lp);
        }
        if (hasMore) {
            // HIG-31: Pagination for older favorites preserving focus
            final String anchorTag = !items.isEmpty()
                    ? ("fav:" + items.get(items.size() - 1).optString("site_key", "")
                    + "::" + items.get(items.size() - 1).optString("vod_id", ""))
                    : "fav:more";
            Button moreBtn = makeChipButton("加载更多收藏（当前显示 " + items.size() + " 条）", false);
            moreBtn.setTag("fav:more");
            moreBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    favoritesLimit += 30;
                    loadLegacyFavoritesSection(favBox, seq, anchorTag);
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = TvTheme.dp(MainActivity.this, 10);
            favBox.addView(moreBtn, lp);
        }
    }

    private LinearLayout makeLibraryErrorRow(String msg, String retryTag, final Runnable onRetry) {
        LinearLayout errRow = new LinearLayout(this);
        errRow.setOrientation(LinearLayout.HORIZONTAL);
        errRow.setGravity(Gravity.CENTER_VERTICAL);
        errRow.setBackgroundColor(TvTheme.BG_SURFACE);
        errRow.setPadding(TvTheme.dp(this, 12), TvTheme.dp(this, 10), TvTheme.dp(this, 12), TvTheme.dp(this, 10));
        TextView tv = makeMutedLine(msg);
        tv.setTextColor(TvTheme.LIVE_RED);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        tlp.rightMargin = TvTheme.dp(this, 12);
        errRow.addView(tv, tlp);
        Button retryBtn = makeChipButton("重试加载", false);
        retryBtn.setTag(retryTag);
        retryBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) { onRetry.run(); }
        });
        errRow.addView(retryBtn);
        LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        elp.bottomMargin = TvTheme.dp(this, 10);
        errRow.setLayoutParams(elp);
        return errRow;
    }

    private void restoreFocusByTagIn(View container, Object tag) {
        if (container == null || tag == null) return;
        final View target = container.findViewWithTag(tag);
        if (target != null && target.isFocusable()) {
            target.post(new Runnable() {
                @Override
                public void run() {
                    if (target.isShown()) target.requestFocus();
                }
            });
        }
    }

    private void renderSettingsTab() {
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);

        box.addView(makeSectionTitle("导入 TVBox / CatVod / 直播配置"));
        box.addView(makeMutedLine("支持自定义配置名称、单仓/多仓 JSON、非标准 JSON5、图片隐写、直接 M3U/TXT 直播源及内建豆瓣/AppYsV2/XBPQ/Alist/CatVod JS 解析。"));

        final EditText nameInput = makeInput("配置名称（选填，例如：蜂蜜主仓 / 客厅直播）");
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        nlp.topMargin = TvTheme.dp(this, 10);
        box.addView(nameInput, nlp);

        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        final EditText urlInput = makeInput("配置地址（https://.../config.json 或 .m3u / .txt）");
        Button importBtn = makePrimaryButton("拉取并激活");
        importBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                String url = urlInput.getText().toString().trim();
                String customName = nameInput.getText().toString().trim();
                if (url.length() == 0) {
                    toast("请先输入订阅地址");
                    return;
                }
                syncRepoUrl(url, customName);
            }
        });
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ilp.rightMargin = TvTheme.dp(this, 12);
        row.addView(urlInput, ilp);
        row.addView(importBtn);
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.topMargin = TvTheme.dp(this, 10);
        rlp.bottomMargin = TvTheme.dp(this, 18);
        box.addView(row, rlp);

        box.addView(makeSectionTitle("已保存配置（" + savedRepos.length() + "）"));
        if (savedRepos.length() == 0) {
            box.addView(makeMutedLine("暂无已保存配置，请在上方输入配置地址导入。"));
        } else {
            for (int i = 0; i < savedRepos.length(); i++) {
                final JSONObject r = savedRepos.optJSONObject(i);
                if (r == null) continue;
                final String rid = r.optString("id", "");
                final String rname = r.optString("name", "未命名配置");
                final String rurl = r.optString("url", "");
                final boolean isCurrent = rid.equals(activeRepoId) || r.optBoolean("is_active", false);

                LinearLayout itemRow = new LinearLayout(this);
                itemRow.setOrientation(LinearLayout.HORIZONTAL);
                itemRow.setGravity(Gravity.CENTER_VERTICAL);
                itemRow.setBackgroundColor(TvTheme.BG_SURFACE);
                itemRow.setPadding(TvTheme.dp(this, 14), TvTheme.dp(this, 10), TvTheme.dp(this, 14), TvTheme.dp(this, 10));

                LinearLayout infoCol = new LinearLayout(this);
                infoCol.setOrientation(LinearLayout.VERTICAL);
                TextView title = new TextView(this);
                title.setText((isCurrent ? "● " : "") + rname + (isCurrent ? "（当前）" : ""));
                title.setTextColor(isCurrent ? TvTheme.ACCENT_AMBER : TvTheme.TEXT_PRIMARY);
                title.setTextSize(15);
                title.setTypeface(Typeface.DEFAULT_BOLD);
                infoCol.addView(title);
                TextView sub = new TextView(this);
                sub.setText(rurl);
                sub.setTextColor(TvTheme.TEXT_MUTED);
                sub.setTextSize(12);
                sub.setSingleLine(true);
                infoCol.addView(sub);
                itemRow.addView(infoCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

                if (!isCurrent) {
                    Button useBtn = makeChipButton("启用", false);
                    useBtn.setOnClickListener(new View.OnClickListener() {
                        @Override
                        public void onClick(View v) {
                            CoreBridge.activateRepo(rid, new CoreBridge.JsonCallback() {
                                @Override
                                public void onResult(boolean ok, JSONObject env, String error) {
                                    if (!ok) {
                                        toast("切换失败：" + TvTheme.humanizeError(error, "切换配置失败，请重试"));
                                        return;
                                    }
                                    toast("已切换到「" + rname + "」");
                                    refreshCoreState(true);
                                }
                            });
                        }
                    });
                    LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    blp.leftMargin = TvTheme.dp(this, 8);
                    itemRow.addView(useBtn, blp);
                }

                Button renameBtn = makeChipButton("改名", false);
                renameBtn.setOnClickListener(new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        showRenameRepoDialog(rid, rname);
                    }
                });
                LinearLayout.LayoutParams rnlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rnlp.leftMargin = TvTheme.dp(this, 8);
                itemRow.addView(renameBtn, rnlp);

                Button refreshBtn = makeChipButton("刷新", false);
                refreshBtn.setOnClickListener(new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        syncRepoUrl(rurl, rname);
                    }
                });
                LinearLayout.LayoutParams rflp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rflp.leftMargin = TvTheme.dp(this, 8);
                itemRow.addView(refreshBtn, rflp);

                Button delBtn = makeChipButton("删除", false);
                delBtn.setOnClickListener(new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        // HIG-02: Confirm destructive repo deletion with repo name, impact, and Cancel-default focus
                        String impact = isCurrent
                                ? "将删除当前正在使用的配置「" + rname + "」。删除后将自动切换至其他已保存配置，若无其他配置则清空首页片单。"
                                : "将删除已保存配置「" + rname + "」，此操作无法撤销。";
                        AlertDialog dlg = new AlertDialog.Builder(MainActivity.this)
                                .setTitle("确认删除配置")
                                .setMessage(impact)
                                .setNegativeButton("取消", null)
                                .setPositiveButton("确认删除", new DialogInterface.OnClickListener() {
                                    @Override
                                    public void onClick(DialogInterface dialog, int which) {
                                        CoreBridge.deleteRepo(rid, new CoreBridge.JsonCallback() {
                                            @Override
                                            public void onResult(boolean ok, JSONObject env, String error) {
                                                if (!ok) {
                                                    toast("删除失败：" + TvTheme.humanizeError(error, "删除配置失败，请重试"));
                                                    return;
                                                }
                                                toast("已删除配置「" + rname + "」");
                                                refreshCoreState(true);
                                            }
                                        });
                                    }
                                })
                                .show();
                        Button cancelBtn = dlg.getButton(DialogInterface.BUTTON_NEGATIVE);
                        if (cancelBtn != null) {
                            cancelBtn.requestFocus();
                        }
                    }
                });
                LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                dlp.leftMargin = TvTheme.dp(this, 8);
                itemRow.addView(delBtn, dlp);

                LinearLayout.LayoutParams itemLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                itemLp.topMargin = TvTheme.dp(this, 8);
                box.addView(itemRow, itemLp);
            }
        }

        LinearLayout.LayoutParams updTitleLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        updTitleLp.topMargin = TvTheme.dp(this, 18);
        box.addView(makeSectionTitle("应用更新"), updTitleLp);

        String verName = getLegacyVersionName();
        String verLine = "当前版本：v" + verName + "（TV 通用版 · Android 4.4+ 兼容模式）";
        box.addView(makeMutedLine(verLine));

        // M01 + H05 + R6-03: Inline mutually exclusive check status inside Settings (zero auto-popup!)
        if (coreInitFailed) {
            TextView initErrTv = makeMutedLine("核心初始化失败，应用内更新暂不可用："
                    + (coreInitError != null ? coreInitError : "未知错误"));
            initErrTv.setTextColor(TvTheme.LIVE_RED);
            box.addView(initErrTv);
        } else if (updateCheckInFlight) {
            TextView chkTv = makeMutedLine("正在通过 " + legacyRouteShortName(updateRoute) + " 检查最新版本...");
            chkTv.setTextColor(TvTheme.ACCENT_AMBER);
            box.addView(chkTv);
        } else if (lastLegacyUpdateError != null && lastLegacyUpdateError.length() > 0) {
            TextView errTv = makeMutedLine("检查更新失败：" + lastLegacyUpdateError);
            errTv.setTextColor(TvTheme.LIVE_RED);
            box.addView(errTv);
        } else if (cachedUpdateData != null && cachedUpdateData.optBoolean("has_update", false)) {
            TextView newTv = makeMutedLine("发现新版本：v" + verName + " → v"
                    + cachedUpdateData.optString("latest_version", "")
                    + "（经由 " + legacyRouteShortName(cachedUpdateData.optString("resolved_route", updateRoute)) + " 检查）");
            newTv.setTextColor(TvTheme.ACCENT_AMBER);
            box.addView(newTv);
        } else if (cachedUpdateData != null) {
            TextView curTv = makeMutedLine("✓ 当前已是最新版本 v"
                    + cachedUpdateData.optString("current_version", verName)
                    + "（经由 " + legacyRouteShortName(cachedUpdateData.optString("resolved_route", updateRoute)) + " 检查）");
            curTv.setTextColor(TvTheme.ACCENT_CYAN);
            box.addView(curTv);
        }

        TextView routeTitle = new TextView(this);
        routeTitle.setText("安装包下载线路");
        routeTitle.setTextColor(TvTheme.TEXT_PRIMARY);
        routeTitle.setTextSize(15);
        routeTitle.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams rtLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rtLp.topMargin = TvTheme.dp(this, 8);
        box.addView(routeTitle, rtLp);

        final TextView routeDescTv = makeMutedLine(legacyRouteDescription(updateRoute));
        LinearLayout routeRow = buildLegacyRouteSelectorRow(updateRoute, routeDescTv, new LegacyRoutePickListener() {
            @Override
            public void onPick(String nextRoute) {
                if (!initialUpdatePrefsLoaded) return;
                invalidateLegacyUpdateCheck();
                updateRoute = nextRoute;
                saveLegacyUpdatePrefs("已切换下载线路：" + legacyRouteShortName(nextRoute));
            }
        });
        if (!initialUpdatePrefsLoaded) {
            @SuppressWarnings("unchecked")
            List<Button> rBtns = (List<Button>) routeRow.getTag();
            if (rBtns != null) {
                for (int i = 0; i < rBtns.size(); i++) {
                    rBtns.get(i).setEnabled(false);
                    rBtns.get(i).setFocusable(false);
                }
            }
        }
        LinearLayout.LayoutParams rrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rrLp.topMargin = TvTheme.dp(this, 6);
        box.addView(routeRow, rrLp);
        box.addView(routeDescTv);

        LinearLayout updBtnRow = new LinearLayout(this);
        updBtnRow.setOrientation(LinearLayout.HORIZONTAL);
        updBtnRow.setGravity(Gravity.CENTER_VERTICAL);

        boolean hasLegacyErr = lastLegacyUpdateError != null && lastLegacyUpdateError.length() > 0;
        if (coreInitFailed) {
            // R6-03: Explicit recovery controls when core initialization failed (never strand on "reading prefs")
            Button retryInitBtn = makePrimaryButton("重试初始化核心");
            retryInitBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    bootstrapCore();
                }
            });
            updBtnRow.addView(retryInitBtn);

            Button releasePageBtn = makeChipButton("前往官方发布页", false);
            releasePageBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    String releaseUrl = "https://github.com/EventHorizonXT/Dragonfly/releases";
                    try {
                        Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(releaseUrl));
                        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        startActivity(i);
                    } catch (Throwable t) {
                        toast("无法打开浏览器: " + releaseUrl);
                    }
                }
            });
            LinearLayout.LayoutParams rpLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rpLp.leftMargin = TvTheme.dp(this, 10);
            updBtnRow.addView(releasePageBtn, rpLp);
        } else {
            Button checkUpdateBtn = makePrimaryButton(
                    !initialUpdatePrefsLoaded
                            ? "正在读取更新设置..."
                            : (updateCheckInFlight ? "正在检查更新..." : (hasLegacyErr ? "重试检查" : "检查更新")));
            checkUpdateBtn.setEnabled(initialUpdatePrefsLoaded && !updateCheckInFlight);
            checkUpdateBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    checkLegacyUpdateManually();
                }
            });
            updBtnRow.addView(checkUpdateBtn);

            final Button autoToggleBtn = makeChipButton("启动自动检查：" + (updateAutoCheck ? "开启" : "关闭"), updateAutoCheck);
            autoToggleBtn.setEnabled(initialUpdatePrefsLoaded);
            autoToggleBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    if (!initialUpdatePrefsLoaded) return;
                    updateAutoCheck = !updateAutoCheck;
                    autoToggleBtn.setText("启动自动检查：" + (updateAutoCheck ? "开启" : "关闭"));
                    styleChipButton(autoToggleBtn, updateAutoCheck);
                    saveLegacyUpdatePrefs(updateAutoCheck ? "已开启启动自动检查更新" : "已关闭启动自动检查更新");
                }
            });
            LinearLayout.LayoutParams atLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            atLp.leftMargin = TvTheme.dp(this, 10);
            updBtnRow.addView(autoToggleBtn, atLp);

            if (!updateCheckInFlight && !hasLegacyErr && cachedUpdateData != null
                    && cachedUpdateData.optBoolean("has_update", false)) {
                Button openUpdBtn = makeChipButton("查看与下载 v" + cachedUpdateData.optString("latest_version", ""), true);
                openUpdBtn.setOnClickListener(new View.OnClickListener() {
                    @Override
                    public void onClick(View v) {
                        showLegacyUpdateDialog(cachedUpdateData);
                    }
                });
                LinearLayout.LayoutParams ouLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                ouLp.leftMargin = TvTheme.dp(this, 10);
                updBtnRow.addView(openUpdBtn, ouLp);
            }
        }

        LinearLayout.LayoutParams ubrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ubrLp.topMargin = TvTheme.dp(this, 10);
        box.addView(updBtnRow, ubrLp);

        LinearLayout.LayoutParams envTitleLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        envTitleLp.topMargin = TvTheme.dp(this, 18);
        TextView envTitle = makeSectionTitle("当前运行环境");
        box.addView(envTitle, envTitleLp);
        box.addView(makeMutedLine("版本：Dragonfly TV v" + verName + " (Android 4.4+ 32位兼容专版 · minSdk 19)"));
        box.addView(makeMutedLine("架构：armeabi-v7a · 100% 共享 Rust core-ffi（零模糊扁平大屏引擎）"));
        box.addView(makeMutedLine("当前仓库：" + activeRepoName + "（" + sites.length() + " 站点 / " + liveSources.length() + " 直播源）"));

        sv.addView(box);
        contentHost.addView(sv);
    }

    private void selectHomeSiteByIndex(int idx, String siteKey, String label) {
        activeSiteIndex = idx;
        activeCategoryTid = "";
        activePage = 1;
        if (activeRepoId.length() > 0 && siteKey.length() > 0) {
            CoreBridge.setHomeSite(activeRepoId, siteKey, null);
        }
        toast("已切换首页源：" + label);
        loadActiveSiteHome();
    }

    private void showAllSitesPicker() {
        if (sites.length() == 0) return;
        final String[] names = new String[sites.length()];
        for (int i = 0; i < sites.length(); i++) {
            JSONObject s = sites.optJSONObject(i);
            String n = s != null ? s.optString("name", "源" + (i + 1)) : "源";
            names[i] = (i == activeSiteIndex ? "● " : "") + n;
        }
        new AlertDialog.Builder(this)
                .setTitle("切换首页数据源（自动记住）")
                .setItems(names, new DialogInterface.OnClickListener() {
                    @Override
                    public void onClick(DialogInterface dialog, int which) {
                        JSONObject s = sites.optJSONObject(which);
                        String k = s != null ? s.optString("key", "") : "";
                        String n = s != null ? s.optString("name", "源") : "源";
                        selectHomeSiteByIndex(which, k, n);
                    }
                })
                .show();
    }

    private void showRenameRepoDialog(final String repoId, final String currentName) {
        final EditText input = makeInput("输入新的配置名称");
        input.setText(currentName);
        new AlertDialog.Builder(this)
                .setTitle("重命名配置")
                .setView(input)
                .setPositiveButton("保存", new DialogInterface.OnClickListener() {
                    @Override
                    public void onClick(DialogInterface dialog, int which) {
                        final String nextName = input.getText().toString().trim();
                        if (nextName.length() == 0) {
                            toast("名称不能为空");
                            return;
                        }
                        CoreBridge.renameRepo(repoId, nextName, new CoreBridge.JsonCallback() {
                            @Override
                            public void onResult(boolean ok, JSONObject env, String error) {
                                if (!ok) {
                                    toast("重命名失败：" + TvTheme.humanizeError(error, "保存名称失败，请重试"));
                                    return;
                                }
                                toast("已重命名为「" + nextName + "」");
                                refreshCoreState(false);
                            }
                        });
                    }
                })
                .setNegativeButton("取消", null)
                .show();
    }

    private void syncRepoUrl(String url, final String customName) {
        headerStatus.setText("正在拉取订阅仓...");
        CoreBridge.syncRepoNamed(url, customName, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    String friendly = TvTheme.humanizeError(error, "导入失败，请检查配置地址或网络后重试");
                    toast("导入失败：" + friendly);
                    headerStatus.setText("导入失败：" + friendly);
                    return;
                }
                JSONObject data = env.optJSONObject("data");
                if (data == null) return;
                String kind = data.optString("kind", "");
                if ("multi_repo".equals(kind)) {
                    final JSONArray repos = data.optJSONArray("repos");
                    if (repos != null && repos.length() > 0) {
                        showMultiRepoPicker(repos);
                    }
                } else {
                    toast("订阅仓激活成功！");
                    JSONObject repoObj = data.optJSONObject("repo");
                    JSONArray repoSites = repoObj != null ? repoObj.optJSONArray("sites") : null;
                    JSONArray repoLives = repoObj != null ? repoObj.optJSONArray("lives") : null;
                    boolean liveOnly = (repoSites == null || repoSites.length() == 0)
                            && (repoLives != null && repoLives.length() > 0);
                    activeTab = liveOnly ? TAB_LIVE : TAB_DISCOVER;
                    for (int i = 0; i < navButtons.size(); i++) {
                        styleChipButton(navButtons.get(i), i == activeTab);
                    }
                    refreshCoreState(true);
                }
            }
        });
    }

    private void showMultiRepoPicker(final JSONArray repos) {
        String[] names = new String[repos.length()];
        for (int i = 0; i < repos.length(); i++) {
            JSONObject r = repos.optJSONObject(i);
            names[i] = r != null ? r.optString("name", "子仓 " + (i + 1)) : "子仓";
        }
        new AlertDialog.Builder(this)
                .setTitle("检测到多仓订阅，请选择子仓库")
                .setItems(names, new DialogInterface.OnClickListener() {
                    @Override
                    public void onClick(DialogInterface dialog, int which) {
                        JSONObject chosen = repos.optJSONObject(which);
                        if (chosen != null) {
                            syncRepoUrl(chosen.optString("url", ""), chosen.optString("name", ""));
                        }
                    }
                })
                .show();
    }

    private void openDetail(final JSONObject summary) {
        final String siteKey = summary.optString("site_key", "");
        final String vodId = summary.optString("vod_id", "");
        final long resumeMs = summary.optLong("resume_ms", 0L);
        final String preferredFlag = summary.optString("play_flag", "");
        final int preferredEp = summary.optInt("episode_index", -1);
        if (siteKey.length() == 0 || vodId.length() == 0) {
            toast("缺少影片标识");
            return;
        }
        headerStatus.setText("正在获取影片详情...");
        final JSONObject siteObj = findSiteByKey(siteKey);
        if (isLegacyJarSite(siteObj)) {
            new Thread(new Runnable() {
                @Override
                public void run() {
                    try {
                        com.github.catvod.crawler.Spider sp = LegacyJarLoader.get().getSpider(
                                MainActivity.this, siteKey, siteObj.optString("api", ""),
                                extractExtString(siteObj),
                                siteObj.isNull("jar") ? "" : siteObj.optString("jar", ""),
                                activeSpiderJar);
                        String raw = sp.detailContent(java.util.Collections.singletonList(vodId));
                        JSONObject root = new JSONObject(raw != null ? raw : "{}");
                        JSONArray list = root.optJSONArray("list");
                        if (list != null && list.length() > 0) {
                            JSONObject item = list.optJSONObject(0);
                            final JSONObject norm = normalizeJarDetail(siteKey, vodId, item);
                            runOnUiThread(new Runnable() {
                                @Override
                                public void run() {
                                    showDetailOverlay(norm, preferredFlag, preferredEp, resumeMs);
                                }
                            });
                            return;
                        }
                    } catch (Throwable ignored) {
                    }
                    runOnUiThread(new Runnable() {
                        @Override
                        public void run() {
                            openDetailViaRust(siteKey, vodId, preferredFlag, preferredEp, resumeMs);
                        }
                    });
                }
            }, "legacy-jar-detail").start();
            return;
        }
        openDetailViaRust(siteKey, vodId, preferredFlag, preferredEp, resumeMs);
    }

    private static JSONObject normalizeJarDetail(String siteKey, String vodId, JSONObject item) throws Exception {
        JSONObject sum = new JSONObject();
        sum.put("site_key", siteKey);
        sum.put("vod_id", item.optString("vod_id", vodId));
        sum.put("title", item.optString("vod_name", ""));
        sum.put("poster", item.optString("vod_pic", ""));
        sum.put("remarks", item.optString("vod_remarks", ""));
        sum.put("year", item.optString("vod_year", ""));

        JSONArray playSources = new JSONArray();
        String[] froms = item.optString("vod_play_from", "").split("\\$\\$\\$");
        String[] groups = item.optString("vod_play_url", "").split("\\$\\$\\$");
        for (int i = 0; i < groups.length; i++) {
            String grp = groups[i].trim();
            if (grp.isEmpty()) continue;
            String flag = (i < froms.length && !froms[i].trim().isEmpty()) ? froms[i].trim() : ("线路" + (i + 1));
            JSONArray eps = new JSONArray();
            for (String seg : grp.split("#")) {
                String t = seg.trim();
                if (t.isEmpty()) continue;
                int dollar = t.indexOf('$');
                JSONObject ep = new JSONObject();
                if (dollar > 0) {
                    ep.put("name", t.substring(0, dollar).trim());
                    ep.put("url", t.substring(dollar + 1).trim());
                } else {
                    ep.put("name", "第" + (eps.length() + 1) + "集");
                    ep.put("url", t);
                }
                eps.put(ep);
            }
            if (eps.length() > 0) {
                JSONObject ps = new JSONObject();
                ps.put("flag", flag);
                ps.put("episodes", eps);
                playSources.put(ps);
            }
        }
        JSONObject det = new JSONObject();
        det.put("summary", sum);
        det.put("area", item.optString("vod_area", ""));
        det.put("director", item.optString("vod_director", ""));
        det.put("actors", item.optString("vod_actor", ""));
        det.put("content", item.optString("vod_content", ""));
        det.put("play_sources", playSources);
        return det;
    }

    private void openDetailViaRust(final String siteKey, final String vodId,
                                   final String preferredFlag, final int preferredEp,
                                   final long resumeMs) {
        CoreBridge.getDetail(siteKey, vodId, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    String friendly = TvTheme.humanizeError(error, "无法获取影片详情，请重试或换源");
                    headerStatus.setText("详情加载失败");
                    toast("详情加载失败：" + friendly);
                    return;
                }
                JSONObject detail = env.optJSONObject("data");
                if (detail != null) {
                    headerStatus.setText(activeRepoName);
                    showDetailOverlay(detail, preferredFlag, preferredEp, resumeMs);
                }
            }
        });
    }

    private void closeDetailOverlay() {
        detailOverlay.setVisibility(View.GONE);
        if (mainShellCol != null) {
            mainShellCol.setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        }
        // HIG-81: Restore focus to the launching item (or tag / active nav tab fallback)
        final View prevView = lastFocusBeforeDetail;
        final Object prevTag = lastFocusTagBeforeDetail;
        lastFocusBeforeDetail = null;
        lastFocusTagBeforeDetail = null;
        uiHandler.post(new Runnable() {
            @Override
            public void run() {
                if (legacyDestroyed) return;
                if (prevView != null && prevView.isShown() && prevView.isFocusable()) {
                    prevView.requestFocus();
                    return;
                }
                if (prevTag != null && contentHost != null) {
                    View byTag = contentHost.findViewWithTag(prevTag);
                    if (byTag != null && byTag.isShown() && byTag.isFocusable()) {
                        byTag.requestFocus();
                        return;
                    }
                }
                if (activeTab >= 0 && activeTab < navButtons.size()) {
                    navButtons.get(activeTab).requestFocus();
                }
            }
        });
    }

    private void showDetailOverlay(final JSONObject detail, final String preferredFlag,
                                   final int preferredEp, final long resumeMs) {
        if (detailOverlay.getVisibility() != View.VISIBLE) {
            lastFocusBeforeDetail = getCurrentFocus();
            lastFocusTagBeforeDetail = lastFocusBeforeDetail != null ? lastFocusBeforeDetail.getTag() : null;
        }
        detailOverlay.removeAllViews();
        final JSONObject sum = detail.optJSONObject("summary");
        final String siteKey = sum != null ? sum.optString("site_key", "") : "";
        final String vodId = sum != null ? sum.optString("vod_id", "") : "";
        final String title = sum != null ? sum.optString("title", "未命名") : "未命名";
        final String poster = sum != null ? sum.optString("poster", "") : "";

        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        // HIG-15: 5% TV overscan safe padding
        int safeH = TvTheme.safeH(this);
        int safeV = TvTheme.safeV(this);
        page.setPadding(safeH, safeV, safeH, safeV);

        // Top action row
        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        top.setGravity(Gravity.CENTER_VERTICAL);
        Button backBtn = makeChipButton("← 返回", false);
        backBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) { closeDetailOverlay(); }
        });
        Button favBtn = makeChipButton("★ 收藏 / 取消", false);
        favBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                try {
                    JSONObject fav = new JSONObject();
                    fav.put("id", siteKey + "::" + vodId);
                    fav.put("site_key", siteKey);
                    fav.put("vod_id", vodId);
                    fav.put("title", title);
                    if (poster.length() > 0) fav.put("poster", poster);
                    fav.put("created_at", System.currentTimeMillis() / 1000L);
                    CoreBridge.toggleFavorite(fav.toString(), new CoreBridge.JsonCallback() {
                        @Override
                        public void onResult(boolean ok, JSONObject env, String error) {
                            if (ok && env != null) {
                                toast(env.optBoolean("data", false) ? "已加入收藏" : "已取消收藏");
                            }
                        }
                    });
                } catch (Throwable ignored) {}
            }
        });
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        blp.rightMargin = TvTheme.dp(this, 12);
        top.addView(backBtn, blp);
        top.addView(favBtn);
        page.addView(top);

        // Hero meta row
        LinearLayout hero = new LinearLayout(this);
        hero.setOrientation(LinearLayout.HORIZONTAL);
        hero.setPadding(0, TvTheme.dp(this, 18), 0, TvTheme.dp(this, 18));

        ImageView img = new ImageView(this);
        img.setScaleType(ImageView.ScaleType.CENTER_CROP);
        img.setBackground(TvTheme.solidBox(this, TvTheme.BG_SURFACE, 8));
        ImageLoader.load(img, poster);
        LinearLayout.LayoutParams imgLp = new LinearLayout.LayoutParams(TvTheme.dp(this, 150), TvTheme.dp(this, 210));
        imgLp.rightMargin = TvTheme.dp(this, 22);
        hero.addView(img, imgLp);

        LinearLayout info = new LinearLayout(this);
        info.setOrientation(LinearLayout.VERTICAL);
        TextView tView = new TextView(this);
        tView.setText(title);
        tView.setTextColor(TvTheme.TEXT_PRIMARY);
        tView.setTextSize(26);
        tView.setTypeface(Typeface.DEFAULT_BOLD);
        info.addView(tView);

        String yearVal = (sum != null && !sum.isNull("year")) ? sum.optString("year", "") : detail.optString("year", "");
        String metaText = joinNonEmpty(" · ", yearVal, detail.optString("area", ""),
                sum != null ? sum.optString("remarks", "") : "");
        if (metaText.length() > 0) {
            TextView mView = new TextView(this);
            mView.setText(metaText);
            mView.setTextColor(TvTheme.ACCENT_AMBER);
            mView.setTextSize(14);
            mView.setPadding(0, TvTheme.dp(this, 6), 0, TvTheme.dp(this, 10));
            info.addView(mView);
        }
        TextView syn = new TextView(this);
        String rawContent = detail.optString("content", detail.optString("synopsis", ""));
        String contentText = rawContent.length() > 0
                ? android.text.Html.fromHtml(rawContent).toString().replace('\u00A0', ' ').trim()
                : "";
        syn.setText(contentText.length() > 0 ? contentText : "暂无剧情简介");
        syn.setTextColor(TvTheme.TEXT_MUTED);
        syn.setTextSize(14);
        syn.setMaxLines(5);
        syn.setEllipsize(TextUtils.TruncateAt.END);
        info.addView(syn);

        hero.addView(info, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        page.addView(hero);

        // Sources & Episodes (Rust serializes `play_sources`; fallback `sources` for safety)
        JSONArray sources = detail.optJSONArray("play_sources");
        if (sources == null) {
            sources = detail.optJSONArray("sources");
        }
        Button initialFocusBtn = null;
        if (sources != null && sources.length() > 0) {
            for (int sIdx = 0; sIdx < sources.length(); sIdx++) {
                JSONObject src = sources.optJSONObject(sIdx);
                if (src == null) continue;
                final String flag = src.optString("flag", "默认线路");
                final JSONArray eps = src.optJSONArray("episodes");
                if (eps == null || eps.length() == 0) continue;

                page.addView(makeSectionTitle("播放线路：" + flag + "（共 " + eps.length() + " 集）"));
                LinearLayout epRowWrap = new LinearLayout(this);
                epRowWrap.setOrientation(LinearLayout.VERTICAL);

                LinearLayout curRow = null;
                boolean flagMatches = preferredFlag.length() > 0 && preferredFlag.equals(flag);
                for (int eIdx = 0; eIdx < eps.length(); eIdx++) {
                    if (eIdx % 6 == 0) {
                        curRow = new LinearLayout(this);
                        curRow.setOrientation(LinearLayout.HORIZONTAL);
                        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                        rlp.bottomMargin = TvTheme.dp(this, 8);
                        epRowWrap.addView(curRow, rlp);
                    }
                    final int epIndex = eIdx;
                    final JSONObject ep = eps.optJSONObject(eIdx);
                    final String epName = ep != null ? ep.optString("name", "第" + (eIdx + 1) + "集") : "播放";
                    final String epUrl = ep != null ? ep.optString("url", "") : "";
                    final boolean isResumeTarget = (flagMatches && epIndex == preferredEp)
                            || (preferredFlag.length() == 0 && sIdx == 0 && preferredEp >= 0 && epIndex == preferredEp);
                    final long epResume = isResumeTarget ? resumeMs : 0L;
                    Button epBtn = makeChipButton(epName, isResumeTarget || (preferredEp < 0 && sIdx == 0 && eIdx == 0));
                    epBtn.setSingleLine(true);
                    epBtn.setOnClickListener(new View.OnClickListener() {
                        @Override
                        public void onClick(View v) {
                            resolveAndPlay(siteKey, vodId, title, poster, flag, epIndex, epName, epUrl, eps, epResume);
                        }
                    });
                    if (isResumeTarget) {
                        initialFocusBtn = epBtn;
                    } else if (initialFocusBtn == null) {
                        initialFocusBtn = epBtn;
                    }
                    LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                    elp.rightMargin = TvTheme.dp(this, 8);
                    curRow.addView(epBtn, elp);
                }
                page.addView(epRowWrap);
            }
        } else {
            page.addView(makeMutedLine("该站点未返回可播放剧集列表"));
        }

        detailOverlay.addView(page);
        if (mainShellCol != null) {
            mainShellCol.setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }
        detailOverlay.setVisibility(View.VISIBLE);
        if (initialFocusBtn != null) {
            initialFocusBtn.requestFocus();
        } else {
            backBtn.requestFocus();
        }
    }

    private void resolveAndPlay(final String siteKey, final String vodId, final String title,
                                final String poster, final String flag, final int epIndex,
                                final String epName, final String epUrl, final JSONArray eps,
                                final long resumeMs) {
        toast("正在解析播放地址...");
        final JSONObject siteObj = findSiteByKey(siteKey);
        if (isLegacyJarSite(siteObj)) {
            new Thread(new Runnable() {
                @Override
                public void run() {
                    try {
                        com.github.catvod.crawler.Spider sp = LegacyJarLoader.get().getSpider(
                                MainActivity.this, siteKey, siteObj.optString("api", ""),
                                extractExtString(siteObj),
                                siteObj.isNull("jar") ? "" : siteObj.optString("jar", ""),
                                activeSpiderJar);
                        String raw = sp.playerContent(flag, epUrl, java.util.Collections.<String>emptyList());
                        JSONObject obj = new JSONObject(raw != null ? raw : "{}");
                        String playUrl = LegacyProxyServer.normalizeProxyScheme(obj.optString("url", ""));
                        Object hdrObj = obj.opt("header");
                        if (hdrObj == null) hdrObj = obj.opt("headers");
                        final String hdrJson = hdrObj instanceof JSONObject ? hdrObj.toString()
                                : (hdrObj instanceof String && ((String) hdrObj).trim().startsWith("{") ? ((String) hdrObj).trim() : null);
                        if (playUrl.length() > 0) {
                            final String finalPlayUrl = playUrl;
                            runOnUiThread(new Runnable() {
                                @Override
                                public void run() {
                                    launchLegacyPlayer(siteKey, vodId, title, poster, flag, epIndex, epName, finalPlayUrl, hdrJson, eps, resumeMs);
                                }
                            });
                            return;
                        }
                    } catch (Throwable ignored) {
                    }
                    runOnUiThread(new Runnable() {
                        @Override
                        public void run() {
                            resolveAndPlayViaRust(siteKey, vodId, title, poster, flag, epIndex, epName, epUrl, eps, resumeMs);
                        }
                    });
                }
            }, "legacy-jar-play").start();
            return;
        }
        resolveAndPlayViaRust(siteKey, vodId, title, poster, flag, epIndex, epName, epUrl, eps, resumeMs);
    }

    private void resolveAndPlayViaRust(final String siteKey, final String vodId, final String title,
                                       final String poster, final String flag, final int epIndex,
                                       final String epName, final String epUrl, final JSONArray eps,
                                       final long resumeMs) {
        CoreBridge.resolvePlay(siteKey, flag, epUrl, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok || env == null) {
                    toast("播放地址解析失败：" + TvTheme.humanizeError(error, "请稍后重试或切换其他线路"));
                    return;
                }
                JSONObject data = env.optJSONObject("data");
                if (data == null) return;
                String playUrl = LegacyProxyServer.normalizeProxyScheme(data.optString("url", epUrl));
                JSONObject hdr = data.optJSONObject("headers");
                launchLegacyPlayer(siteKey, vodId, title, poster, flag, epIndex, epName, playUrl,
                        hdr != null ? hdr.toString() : null, eps, resumeMs);
            }
        });
    }

    private void launchLegacyPlayer(String siteKey, String vodId, String title, String poster,
                                    String flag, int epIndex, String epName, String playUrl,
                                    String hdrJson, JSONArray eps, long resumeMs) {
        Intent intent = new Intent(MainActivity.this, PlayerActivity.class);
        intent.putExtra(PlayerActivity.EXTRA_MODE, "vod");
        intent.putExtra(PlayerActivity.EXTRA_TITLE, title);
        intent.putExtra(PlayerActivity.EXTRA_URL, playUrl);
        if (hdrJson != null) intent.putExtra(PlayerActivity.EXTRA_HEADERS_JSON, hdrJson);
        intent.putExtra(PlayerActivity.EXTRA_SITE_KEY, siteKey);
        intent.putExtra(PlayerActivity.EXTRA_VOD_ID, vodId);
        intent.putExtra(PlayerActivity.EXTRA_POSTER, poster);
        intent.putExtra(PlayerActivity.EXTRA_PLAY_FLAG, flag);
        intent.putExtra(PlayerActivity.EXTRA_EPISODE_INDEX, epIndex);
        intent.putExtra(PlayerActivity.EXTRA_EPISODE_NAME, epName);
        intent.putExtra(PlayerActivity.EXTRA_EPISODES_JSON, eps.toString());
        intent.putExtra(PlayerActivity.EXTRA_RESUME_MS, resumeMs);
        startActivity(intent);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_BACK && detailOverlay.getVisibility() == View.VISIBLE) {
            closeDetailOverlay();
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    private class VodGridAdapter extends BaseAdapter {
        private final List<JSONObject> list;

        VodGridAdapter(List<JSONObject> list) {
            this.list = list;
        }

        @Override public int getCount() { return list.size(); }
        @Override public Object getItem(int pos) { return list.get(pos); }
        @Override public long getItemId(int pos) { return pos; }

        @Override
        public View getView(int position, View convertView, ViewGroup parent) {
            LinearLayout card;
            ImageView img;
            TextView title;
            TextView badge;
            if (convertView == null) {
                card = new LinearLayout(MainActivity.this);
                card.setOrientation(LinearLayout.VERTICAL);
                card.setPadding(TvTheme.dp(MainActivity.this, 6), TvTheme.dp(MainActivity.this, 6),
                        TvTheme.dp(MainActivity.this, 6), TvTheme.dp(MainActivity.this, 8));
                card.setBackground(TvTheme.solidBox(MainActivity.this, TvTheme.BG_SURFACE, 8));

                FrameLayout posterWrap = new FrameLayout(MainActivity.this);
                img = new ImageView(MainActivity.this);
                img.setScaleType(ImageView.ScaleType.CENTER_CROP);
                img.setBackgroundColor(TvTheme.BG_ELEVATED);
                posterWrap.addView(img, new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, TvTheme.dp(MainActivity.this, 185)));

                badge = new TextView(MainActivity.this);
                badge.setTextColor(TvTheme.TEXT_PRIMARY);
                badge.setTextSize(11);
                badge.setBackgroundColor(0xCC090A0D);
                badge.setPadding(TvTheme.dp(MainActivity.this, 6), TvTheme.dp(MainActivity.this, 2),
                        TvTheme.dp(MainActivity.this, 6), TvTheme.dp(MainActivity.this, 2));
                FrameLayout.LayoutParams blp = new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.RIGHT);
                posterWrap.addView(badge, blp);
                card.addView(posterWrap);

                title = new TextView(MainActivity.this);
                title.setTextColor(TvTheme.TEXT_PRIMARY);
                title.setTextSize(14);
                title.setSingleLine(true);
                title.setEllipsize(TextUtils.TruncateAt.END);
                title.setPadding(0, TvTheme.dp(MainActivity.this, 6), 0, 0);
                card.addView(title);

                card.setTag(new View[]{img, title, badge});
            } else {
                card = (LinearLayout) convertView;
                View[] h = (View[]) card.getTag();
                img = (ImageView) h[0];
                title = (TextView) h[1];
                badge = (TextView) h[2];
            }
            JSONObject item = list.get(position);
            title.setText(item.optString("title", "未命名"));
            String rem = item.optString("remarks", "");
            badge.setText(rem);
            badge.setVisibility(rem.length() > 0 ? View.VISIBLE : View.GONE);
            ImageLoader.load(img, item.optString("poster", ""));
            return card;
        }
    }

    private Button makeChipButton(String label, boolean active) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setFocusable(true);
        b.setTextSize(14);
        b.setPadding(TvTheme.dp(this, 16), TvTheme.dp(this, 8), TvTheme.dp(this, 16), TvTheme.dp(this, 8));
        styleChipButton(b, active);
        return b;
    }

    private void styleChipButton(Button b, boolean active) {
        b.setTextColor(active ? TvTheme.ACCENT_AMBER : TvTheme.TEXT_PRIMARY);
        b.setBackground(TvTheme.focusableBox(this, active ? TvTheme.BG_ACTIVE : TvTheme.BG_ELEVATED,
                TvTheme.BG_ACTIVE, 8, 2));
    }

    private Button makePrimaryButton(String label) {
        Button b = new Button(this);
        b.setText(label);
        b.setAllCaps(false);
        b.setFocusable(true);
        b.setTextColor(TvTheme.TEXT_DARK);
        b.setTextSize(15);
        b.setTypeface(Typeface.DEFAULT_BOLD);
        b.setPadding(TvTheme.dp(this, 20), TvTheme.dp(this, 10), TvTheme.dp(this, 20), TvTheme.dp(this, 10));
        b.setBackground(TvTheme.focusableBox(this, TvTheme.ACCENT_AMBER, 0xFFFCD34D, 8, 2));
        return b;
    }

    private EditText makeInput(String hint) {
        EditText et = new EditText(this);
        et.setHint(hint);
        et.setHintTextColor(TvTheme.TEXT_MUTED);
        et.setTextColor(TvTheme.TEXT_PRIMARY);
        et.setTextSize(15);
        et.setSingleLine(true);
        et.setPadding(TvTheme.dp(this, 14), TvTheme.dp(this, 10), TvTheme.dp(this, 14), TvTheme.dp(this, 10));
        et.setBackground(TvTheme.focusableBox(this, TvTheme.BG_SURFACE, TvTheme.BG_ELEVATED, 8, 2));
        return et;
    }

    private TextView makeSectionTitle(String text) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(TvTheme.TEXT_PRIMARY);
        tv.setTextSize(17);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setPadding(0, TvTheme.dp(this, 12), 0, TvTheme.dp(this, 8));
        return tv;
    }

    private TextView makeMutedLine(String text) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(TvTheme.TEXT_MUTED);
        tv.setTextSize(14);
        tv.setPadding(0, TvTheme.dp(this, 3), 0, TvTheme.dp(this, 3));
        return tv;
    }

    private View makeEmptyState(String title, String body, String cta, View.OnClickListener onClick) {
        LinearLayout wrap = new LinearLayout(this);
        wrap.setOrientation(LinearLayout.VERTICAL);
        wrap.setGravity(Gravity.CENTER);
        wrap.setPadding(TvTheme.dp(this, 48), TvTheme.dp(this, 64), TvTheme.dp(this, 48), TvTheme.dp(this, 64));

        TextView t = new TextView(this);
        t.setText(title);
        t.setTextColor(TvTheme.TEXT_PRIMARY);
        t.setTextSize(22);
        t.setTypeface(Typeface.DEFAULT_BOLD);
        wrap.addView(t);

        TextView b = new TextView(this);
        b.setText(body);
        b.setTextColor(TvTheme.TEXT_MUTED);
        b.setTextSize(15);
        b.setGravity(Gravity.CENTER);
        b.setPadding(0, TvTheme.dp(this, 12), 0, TvTheme.dp(this, 20));
        wrap.addView(b);

        if (cta != null && onClick != null) {
            Button btn = makePrimaryButton(cta);
            btn.setOnClickListener(onClick);
            wrap.addView(btn);
        }
        return wrap;
    }

    private static String joinNonEmpty(String sep, String... parts) {
        StringBuilder sb = new StringBuilder();
        for (String p : parts) {
            if (p != null && p.length() > 0) {
                if (sb.length() > 0) sb.append(sep);
                sb.append(p);
            }
        }
        return sb.toString();
    }

    private void toast(String msg) {
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
    }

    // -------------------------------------------------------------------------
    // Legacy API-19 In-App Update Engine (pure android.* + Rust core-ffi)
    // -------------------------------------------------------------------------

    private interface LegacyRoutePickListener {
        void onPick(String route);
    }

    private static String normalizeLegacyRoute(String raw) {
        if (raw == null) return ROUTE_GH_PROXY_COM;
        String s = raw.trim().toLowerCase(Locale.US);
        if (ROUTE_GH_PROXY_NET.equals(s) || "ghproxy.net".equals(s)) return ROUTE_GH_PROXY_NET;
        if (ROUTE_GITHUB_DIRECT.equals(s) || "github".equals(s) || "direct".equals(s)) return ROUTE_GITHUB_DIRECT;
        return ROUTE_GH_PROXY_COM;
    }

    private static String legacyRouteTitle(String route) {
        String r = normalizeLegacyRoute(route);
        if (ROUTE_GH_PROXY_NET.equals(r)) return "ghproxy.net 加速";
        if (ROUTE_GITHUB_DIRECT.equals(r)) return "GitHub 官方直连";
        return "gh-proxy.com 加速（默认）";
    }

    private static String legacyRouteShortName(String route) {
        String r = normalizeLegacyRoute(route);
        if (ROUTE_GH_PROXY_NET.equals(r)) return "ghproxy.net";
        if (ROUTE_GITHUB_DIRECT.equals(r)) return "GitHub";
        return "gh-proxy.com";
    }

    private static String legacyRouteDescription(String route) {
        String r = normalizeLegacyRoute(route);
        if (ROUTE_GH_PROXY_NET.equals(r)) {
            return "失败/超时/断流/校验不通过时自动回退 gh-proxy.com → GitHub";
        }
        if (ROUTE_GITHUB_DIRECT.equals(r)) {
            return "仅直连 GitHub，不走任何第三方镜像";
        }
        return "失败/超时/断流/校验不通过时自动回退 ghproxy.net → GitHub";
    }

    private static String legacyFormatBytes(long bytes) {
        if (bytes <= 0L) return "0 B";
        if (bytes < 1024L) return bytes + " B";
        double kb = bytes / 1024.0;
        if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb);
        double mb = kb / 1024.0;
        if (mb < 1024.0) return String.format(Locale.US, "%.1f MB", mb);
        return String.format(Locale.US, "%.2f GB", mb / 1024.0);
    }

    private static boolean legacyIsTerminalState(String state) {
        return "completed".equals(state) || "failed".equals(state) || "cancelled".equals(state);
    }

    private static String legacyBrowserUrlForRoute(String canonicalAssetUrl, String htmlUrl, String route) {
        String r = normalizeLegacyRoute(route);
        if (canonicalAssetUrl != null && canonicalAssetUrl.length() > 0) {
            if (ROUTE_GH_PROXY_COM.equals(r)) {
                return "https://gh-proxy.com/" + canonicalAssetUrl;
            }
            if (ROUTE_GH_PROXY_NET.equals(r)) {
                return "https://ghproxy.net/" + canonicalAssetUrl;
            }
            return canonicalAssetUrl;
        }
        return htmlUrl != null ? htmlUrl : "";
    }

    private String getLegacyVersionName() {
        try {
            String vn = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
            if (vn != null && vn.length() > 0) return vn;
        } catch (Throwable ignored) {}
        return "26.12.25";
    }

    @SuppressWarnings("deprecation")
    private long getLegacyVersionCode() {
        try {
            return getPackageManager().getPackageInfo(getPackageName(), 0).versionCode;
        } catch (Throwable ignored) {}
        return 0L;
    }

    private LinearLayout buildLegacyRouteSelectorRow(String initialRoute, final TextView descTv, final LegacyRoutePickListener listener) {
        final String[] selected = new String[]{normalizeLegacyRoute(initialRoute)};
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        final List<Button> buttons = new ArrayList<Button>();

        for (int i = 0; i < UPDATE_ROUTES.length; i++) {
            final String route = UPDATE_ROUTES[i];
            boolean active = route.equals(selected[0]);
            Button b = makeChipButton((active ? "● " : "○ ") + legacyRouteTitle(route), active);
            b.setSingleLine(true);
            b.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    if (route.equals(selected[0])) return;
                    selected[0] = route;
                    for (int j = 0; j < UPDATE_ROUTES.length && j < buttons.size(); j++) {
                        String rj = UPDATE_ROUTES[j];
                        boolean a = rj.equals(selected[0]);
                        Button bj = buttons.get(j);
                        bj.setText((a ? "● " : "○ ") + legacyRouteTitle(rj));
                        styleChipButton(bj, a);
                    }
                    if (descTv != null) {
                        descTv.setText(legacyRouteDescription(route));
                    }
                    if (listener != null) {
                        listener.onPick(route);
                    }
                }
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (i > 0) lp.leftMargin = TvTheme.dp(this, 8);
            row.addView(b, lp);
            buttons.add(b);
        }
        row.setTag(buttons);
        return row;
    }

    private void restoreLegacyHeaderStatus() {
        if (headerStatus == null) return;
        if (activeRepoId != null && activeRepoId.length() > 0) {
            headerStatus.setText(activeRepoName + " · " + sites.length() + " 站点 / " + liveSources.length() + " 直播源");
        } else {
            headerStatus.setText("请先在「订阅仓」导入 TVBox 配置地址");
        }
    }

    private void invalidateLegacyUpdateCheck() {
        updateCheckSeq++;
        cachedUpdateData = null;
        lastLegacyUpdateError = null;
        updateCheckInFlight = false;
        if (activeTab == TAB_SETTINGS && !legacyDestroyed) {
            uiHandler.post(new Runnable() {
                @Override
                public void run() {
                    if (activeTab == TAB_SETTINGS && !legacyDestroyed) {
                        renderActiveTab();
                    }
                }
            });
        }
    }

    private void loadLegacyUpdatePrefs() {
        final int initPrefSeq = updatePrefsSeq;
        CoreBridge.updateGetPrefs(new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (legacyDestroyed) return;
                if (ok && env != null && updatePrefsSeq == initPrefSeq) {
                    JSONObject data = env.optJSONObject("data");
                    if (data != null) {
                        updateRoute = normalizeLegacyRoute(data.optString("download_route", ROUTE_GH_PROXY_COM));
                        updateAutoCheck = data.optBoolean("auto_check", true);
                        updateSkippedVersion = data.isNull("skipped_version") ? null : data.optString("skipped_version", null);
                        long lastTs = data.isNull("last_checked_at") ? 0L : data.optLong("last_checked_at", 0L);
                        updateLastCheckedAt = lastTs > 0L ? Long.valueOf(lastTs) : null;
                    }
                }
                initialUpdatePrefsLoaded = true;
                if (activeTab == TAB_SETTINGS) {
                    renderActiveTab();
                }
                long nowSec = System.currentTimeMillis() / 1000L;
                boolean due = updateAutoCheck
                        && (updateLastCheckedAt == null || nowSec < updateLastCheckedAt.longValue()
                        || (nowSec - updateLastCheckedAt.longValue()) >= AUTO_CHECK_THROTTLE_SEC);
                if (!autoCheckAttempted && due) {
                    autoCheckAttempted = true;
                    uiHandler.postDelayed(new Runnable() {
                        @Override
                        public void run() {
                            runLegacySilentUpdateCheck();
                        }
                    }, 3000L);
                }
            }
        });
    }

    private void saveLegacyUpdatePrefs(final String successToast) {
        final int prefSeq = ++updatePrefsSeq;
        try {
            JSONObject obj = new JSONObject();
            obj.put("download_route", normalizeLegacyRoute(updateRoute));
            obj.put("auto_check", updateAutoCheck);
            obj.put("skipped_version", updateSkippedVersion != null ? updateSkippedVersion : JSONObject.NULL);
            obj.put("last_checked_at", updateLastCheckedAt != null ? updateLastCheckedAt : JSONObject.NULL);
            CoreBridge.updateSetPrefs(obj.toString(), new CoreBridge.JsonCallback() {
                @Override
                public void onResult(boolean ok, JSONObject env, String error) {
                    if (legacyDestroyed || updatePrefsSeq != prefSeq) return;
                    if (ok && env != null) {
                        JSONObject data = env.optJSONObject("data");
                        if (data != null) {
                            updateRoute = normalizeLegacyRoute(data.optString("download_route", updateRoute));
                            updateAutoCheck = data.optBoolean("auto_check", updateAutoCheck);
                            updateSkippedVersion = data.isNull("skipped_version") ? null : data.optString("skipped_version", null);
                            long lastTs = data.isNull("last_checked_at") ? 0L : data.optLong("last_checked_at", 0L);
                            updateLastCheckedAt = lastTs > 0L ? Long.valueOf(lastTs) : null;
                        }
                        if (successToast != null && successToast.length() > 0) {
                            toast(successToast);
                        }
                    } else if (!ok && error != null) {
                        toast("保存更新设置失败: " + error);
                    }
                }
            });
        } catch (Throwable ignored) {}
    }

    private void runLegacySilentUpdateCheck() {
        if (legacyDestroyed || !initialUpdatePrefsLoaded || updateCheckInFlight) return;
        final int checkSeq = ++updateCheckSeq;
        final String requestedRoute = normalizeLegacyRoute(updateRoute);
        updateCheckInFlight = true;
        CoreBridge.updateCheck(getLegacyVersionName(), getLegacyVersionCode(), UPDATE_PLATFORM_TV, requestedRoute, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (legacyDestroyed || updateCheckSeq != checkSeq) {
                    return;
                }
                updateCheckInFlight = false;
                if (!requestedRoute.equals(normalizeLegacyRoute(updateRoute))) {
                    if (activeTab == TAB_SETTINGS) renderActiveTab();
                    return;
                }
                JSONObject data = (ok && env != null) ? env.optJSONObject("data") : null;
                if (data != null) {
                    cachedUpdateData = data;
                    lastLegacyUpdateError = null;
                    long ts = data.optLong("checked_at", 0L);
                    if (ts > 0L) {
                        updateLastCheckedAt = Long.valueOf(ts);
                        // H04: Persist cooldown strictly AFTER accepting the check on the active route!
                        saveLegacyUpdatePrefs(null);
                    }
                    if (data.optBoolean("has_update", false) && !data.optBoolean("is_skipped", false)) {
                        if (headerStatus != null) {
                            headerStatus.setText("发现新版本 v" + data.optString("latest_version", "") + "（前往「订阅仓」更新）");
                        }
                    }
                }
                if (activeTab == TAB_SETTINGS) {
                    renderActiveTab();
                }
            }
        });
    }

    private void checkLegacyUpdateManually() {
        if (legacyDestroyed || !initialUpdatePrefsLoaded || updateCheckInFlight) return;
        final int checkSeq = ++updateCheckSeq;
        final String requestedRoute = normalizeLegacyRoute(updateRoute);
        updateCheckInFlight = true;
        cachedUpdateData = null;
        lastLegacyUpdateError = null;
        if (activeTab == TAB_SETTINGS) renderActiveTab();
        CoreBridge.updateCheck(getLegacyVersionName(), getLegacyVersionCode(), UPDATE_PLATFORM_TV, requestedRoute, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (legacyDestroyed || updateCheckSeq != checkSeq) {
                    return;
                }
                updateCheckInFlight = false;
                if (!requestedRoute.equals(normalizeLegacyRoute(updateRoute))) {
                    if (activeTab == TAB_SETTINGS) renderActiveTab();
                    return;
                }
                if (!ok || env == null) {
                    cachedUpdateData = null;
                    lastLegacyUpdateError = (error != null && error.length() > 0) ? error : "网络异常";
                    if (activeTab == TAB_SETTINGS) renderActiveTab();
                    return;
                }
                JSONObject data = env.optJSONObject("data");
                if (data == null) {
                    cachedUpdateData = null;
                    lastLegacyUpdateError = "检查更新返回异常";
                    if (activeTab == TAB_SETTINGS) renderActiveTab();
                    return;
                }
                cachedUpdateData = data;
                lastLegacyUpdateError = null;
                long ts = data.optLong("checked_at", 0L);
                if (ts > 0L) {
                    updateLastCheckedAt = Long.valueOf(ts);
                    // H04: Persist cooldown strictly AFTER accepting the check on the active route!
                    saveLegacyUpdatePrefs(null);
                }
                // M01: Retain inline result inside Settings — NEVER auto-pop a dialog on check success!
                if (activeTab == TAB_SETTINGS) renderActiveTab();
            }
        });
    }

    private void clearScheduledLegacyPoll() {
        if (activeUpdatePollTask != null) {
            uiHandler.removeCallbacks(activeUpdatePollTask);
            activeUpdatePollTask = null;
        }
    }

    private void stopLegacyUpdatePolling(boolean cancelInFlight) {
        updateDialogGen++;
        clearScheduledLegacyPoll();
        long tid = activeUpdateTaskId;
        boolean wasRunning = tid > 0L && !activeUpdateTaskTerminal;
        activeUpdateTaskId = 0L;
        activeUpdateTaskTerminal = true;
        if (cancelInFlight && wasRunning) {
            CoreBridge.updateCancelDownload(tid, null);
        }
    }

    private File resolveLegacyUpdateDir() {
        File ext = getExternalCacheDir();
        if (ext != null) {
            File dir = new File(ext, "updates");
            if (dir.exists() || dir.mkdirs()) {
                return dir;
            }
        }
        File cacheDir = getCacheDir();
        File dir = new File(cacheDir, "updates");
        if (!dir.exists()) {
            //noinspection ResultOfMethodCallIgnored
            dir.mkdirs();
        }
        //noinspection ResultOfMethodCallIgnored
        cacheDir.setExecutable(true, false);
        //noinspection ResultOfMethodCallIgnored
        dir.setExecutable(true, false);
        //noinspection ResultOfMethodCallIgnored
        dir.setReadable(true, false);
        return dir;
    }

    private void installLegacyApk(File apkFile) {
        if (apkFile == null || !apkFile.exists()) {
            toast("安装包文件不存在，请重新下载");
            return;
        }
        try {
            File parent = apkFile.getParentFile();
            if (parent != null) {
                //noinspection ResultOfMethodCallIgnored
                parent.setExecutable(true, false);
                //noinspection ResultOfMethodCallIgnored
                parent.setReadable(true, false);
                File gp = parent.getParentFile();
                if (gp != null) {
                    //noinspection ResultOfMethodCallIgnored
                    gp.setExecutable(true, false);
                }
            }
            //noinspection ResultOfMethodCallIgnored
            apkFile.setReadable(true, false);
            Intent intent = new Intent(Intent.ACTION_VIEW);
            intent.setDataAndType(Uri.fromFile(apkFile), "application/vnd.android.package-archive");
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(intent);
        } catch (Throwable t) {
            toast("拉起系统安装器失败: " + t.getMessage());
        }
    }

    @SuppressWarnings("unchecked")
    private void showLegacyUpdateDialog(final JSONObject data) {
        if (legacyDestroyed || data == null) return;
        if (activeUpdateDialog != null && activeUpdateDialog.isShowing()) {
            try {
                activeUpdateDialog.dismiss();
            } catch (Throwable ignored) {}
        }
        stopLegacyUpdatePolling(true);
        final int myGen = ++updateDialogGen;

        final String curVer = data.optString("current_version", getLegacyVersionName());
        final String latestVer = data.optString("latest_version", "");
        final String latestTag = data.optString("latest_tag", "v" + latestVer);
        final String notes = data.optString("release_notes", "");
        final JSONObject assetObj = data.optJSONObject("asset");
        final String expectedAssetSha = (assetObj != null && !assetObj.isNull("sha256"))
                ? assetObj.optString("sha256", "").trim() : "";
        final boolean canDirect = data.optBoolean("can_direct_download", false)
                && assetObj != null && expectedAssetSha.length() > 0;
        final String canonicalAssetUrl = assetObj != null ? assetObj.optString("download_url", "") : "";
        final String fallbackHtmlUrl = data.optString("html_url", "");

        ScrollView scroll = new ScrollView(this);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setBackgroundColor(TvTheme.BG_SURFACE);
        body.setPadding(TvTheme.dp(this, 18), TvTheme.dp(this, 14), TvTheme.dp(this, 18), TvTheme.dp(this, 14));
        scroll.addView(body);

        TextView headTv = new TextView(this);
        headTv.setText("v" + curVer + "  →  v" + latestVer);
        headTv.setTextColor(TvTheme.ACCENT_AMBER);
        headTv.setTextSize(18);
        headTv.setTypeface(Typeface.DEFAULT_BOLD);
        body.addView(headTv);

        if (assetObj != null) {
            long sz = assetObj.optLong("size", 0L);
            String sha = assetObj.isNull("sha256") ? "" : assetObj.optString("sha256", "");
            String shaShort = sha.length() > 20 ? (sha.substring(0, 12) + "…" + sha.substring(sha.length() - 8)) : sha;
            String infoLine = "安装包：" + assetObj.optString("name", "")
                    + (sz > 0L ? (" (" + legacyFormatBytes(sz) + ")") : "")
                    + (shaShort.length() > 0 ? ("\nSHA-256：" + shaShort) : "");
            body.addView(makeMutedLine(infoLine));
        }

        TextView notesTv = makeMutedLine(notes.trim().length() > 0 ? notes.trim() : "暂无更新说明");
        notesTv.setTextColor(TvTheme.TEXT_PRIMARY);
        notesTv.setPadding(TvTheme.dp(this, 10), TvTheme.dp(this, 8), TvTheme.dp(this, 10), TvTheme.dp(this, 8));
        notesTv.setBackgroundColor(TvTheme.BG_ELEVATED);
        LinearLayout.LayoutParams nlLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        nlLp.topMargin = TvTheme.dp(this, 8);
        body.addView(notesTv, nlLp);

        TextView rTitle = new TextView(this);
        rTitle.setText("安装包下载线路");
        rTitle.setTextColor(TvTheme.TEXT_PRIMARY);
        rTitle.setTextSize(14);
        rTitle.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams rtLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rtLp.topMargin = TvTheme.dp(this, 10);
        body.addView(rTitle, rtLp);

        final String[] selectedRoute = new String[]{normalizeLegacyRoute(updateRoute)};
        final boolean[] isDownloading = new boolean[]{false};
        final boolean[] isCancelling = new boolean[]{false};
        final boolean[] autoInstalled = new boolean[]{false};
        final boolean[] dialogRouteChanged = new boolean[]{false};
        final File[] completedFileRef = new File[]{null};
        final Button[] primaryBtnRef = new Button[1];
        final Button[] skipBtnRef = new Button[1];
        final Button[] browserBtnRef = new Button[1];
        final TextView[] progStatusRef = new TextView[1];
        final LinearLayout[] progBoxRef = new LinearLayout[1];

        final TextView routeDescTv = makeMutedLine(legacyRouteDescription(selectedRoute[0]));
        final LinearLayout routeRow = buildLegacyRouteSelectorRow(selectedRoute[0], routeDescTv, new LegacyRoutePickListener() {
            @Override
            public void onPick(String route) {
                invalidateLegacyUpdateCheck();
                selectedRoute[0] = route;
                updateRoute = route;
                cachedUpdateData = null;
                lastLegacyUpdateError = null;
                saveLegacyUpdatePrefs(null);
                if (activeTab == TAB_SETTINGS) {
                    renderActiveTab();
                }
                if (!isDownloading[0]) {
                    dialogRouteChanged[0] = true;
                    completedFileRef[0] = null;
                    if (skipBtnRef[0] != null) {
                        skipBtnRef[0].setEnabled(false);
                    }
                    if (browserBtnRef[0] != null) {
                        browserBtnRef[0].setVisibility(View.GONE);
                    }
                    if (progBoxRef[0] != null && progStatusRef[0] != null) {
                        progBoxRef[0].setVisibility(View.VISIBLE);
                        progStatusRef[0].setText("线路已切换，请按新线路重新检查更新");
                        progStatusRef[0].setTextColor(TvTheme.ACCENT_AMBER);
                    }
                    if (primaryBtnRef[0] != null) {
                        primaryBtnRef[0].setEnabled(true);
                        primaryBtnRef[0].setText("按新线路重新检查");
                    }
                }
            }
        });
        LinearLayout.LayoutParams rrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rrLp.topMargin = TvTheme.dp(this, 6);
        body.addView(routeRow, rrLp);
        body.addView(routeDescTv);

        final LinearLayout progBox = new LinearLayout(this);
        progBox.setOrientation(LinearLayout.VERTICAL);
        progBox.setBackgroundColor(TvTheme.BG_ELEVATED);
        progBox.setPadding(TvTheme.dp(this, 10), TvTheme.dp(this, 8), TvTheme.dp(this, 10), TvTheme.dp(this, 8));
        progBox.setVisibility(View.GONE);

        final ProgressBar progBar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progBar.setMax(100);
        progBar.setIndeterminate(true);
        progBox.addView(progBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, TvTheme.dp(this, 14)));

        final TextView progMetrics = makeMutedLine("准备下载...");
        progMetrics.setTextColor(TvTheme.TEXT_PRIMARY);
        progBox.addView(progMetrics);

        final TextView progStatus = makeMutedLine("");
        progBox.addView(progStatus);
        progBoxRef[0] = progBox;
        progStatusRef[0] = progStatus;

        LinearLayout.LayoutParams pbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pbLp.topMargin = TvTheme.dp(this, 10);
        body.addView(progBox, pbLp);

        LinearLayout btnBar = new LinearLayout(this);
        btnBar.setOrientation(LinearLayout.HORIZONTAL);
        btnBar.setGravity(Gravity.CENTER_VERTICAL);

        final Button primaryBtn = makePrimaryButton(canDirect ? "立即下载更新" : "前往官方发布页");
        primaryBtnRef[0] = primaryBtn;
        final Button skipBtn = makeChipButton("跳过此版本", false);
        skipBtnRef[0] = skipBtn;
        final Button closeBtn = makeChipButton("关闭", false);
        btnBar.addView(primaryBtn);
        LinearLayout.LayoutParams spLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        spLp.leftMargin = TvTheme.dp(this, 8);
        btnBar.addView(skipBtn, spLp);
        if ((canonicalAssetUrl.length() > 0 || fallbackHtmlUrl.length() > 0) && canDirect) {
            Button brBtn = makeChipButton("浏览器打开", false);
            browserBtnRef[0] = brBtn;
            brBtn.setOnClickListener(new View.OnClickListener() {
                @Override
                public void onClick(View v) {
                    String targetUrl = legacyBrowserUrlForRoute(canonicalAssetUrl, fallbackHtmlUrl, selectedRoute[0]);
                    try {
                        Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(targetUrl));
                        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        startActivity(i);
                    } catch (Throwable t) {
                        toast("无法打开浏览器: " + targetUrl);
                    }
                }
            });
            LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            brLp.leftMargin = TvTheme.dp(this, 8);
            btnBar.addView(brBtn, brLp);
        }
        LinearLayout.LayoutParams clLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clLp.leftMargin = TvTheme.dp(this, 8);
        btnBar.addView(closeBtn, clLp);

        LinearLayout.LayoutParams bbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        bbLp.topMargin = TvTheme.dp(this, 12);
        body.addView(btnBar, bbLp);

        final AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("发现新版本 v" + latestVer)
                .setView(scroll)
                .create();
        activeUpdateDialog = dialog;

        final Runnable setRoutesEnabledOn = new Runnable() {
            @Override
            public void run() {
                List<Button> btns = (List<Button>) routeRow.getTag();
                if (btns != null) {
                    for (int i = 0; i < btns.size(); i++) {
                        btns.get(i).setEnabled(true);
                        btns.get(i).setFocusable(true);
                    }
                }
            }
        };
        final Runnable setRoutesEnabledOff = new Runnable() {
            @Override
            public void run() {
                List<Button> btns = (List<Button>) routeRow.getTag();
                if (btns != null) {
                    for (int i = 0; i < btns.size(); i++) {
                        btns.get(i).setEnabled(false);
                        btns.get(i).setFocusable(false);
                    }
                }
            }
        };

        final Runnable[] pollRunnableRef = new Runnable[1];
        final CoreBridge.JsonCallback applyProgressSnapshot = new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (legacyDestroyed || updateDialogGen != myGen || env == null) return;
                JSONObject p = env.optJSONObject("data");
                if (p == null) return;
                long respTaskId = p.optLong("task_id", 0L);
                if (activeUpdateTaskId <= 0L || respTaskId != activeUpdateTaskId) return;

                String state = p.optString("state", "queued");
                String activeRoute = p.optString("active_route", selectedRoute[0]);
                long dl = p.optLong("downloaded_bytes", 0L);
                long tot = p.optLong("total_bytes", 0L);
                long bps = p.optLong("speed_bytes_per_sec", 0L);
                String statusMsg = p.optString("status_message", "");
                String errMsg = p.isNull("error") ? "" : p.optString("error", "");
                String savedPath = p.isNull("saved_path") ? "" : p.optString("saved_path", "");
                String verifiedSha = p.isNull("verified_sha256") ? "" : p.optString("verified_sha256", "").trim();
                String computedSha = p.isNull("computed_sha256") ? "" : p.optString("computed_sha256", "").trim();
                boolean shaVerified = verifiedSha.length() > 0;

                progBox.setVisibility(View.VISIBLE);
                if ("completed".equals(state)) {
                    progBar.setIndeterminate(false);
                    progBar.setProgress(100);
                    progMetrics.setText("100% · " + legacyFormatBytes(tot > 0L ? tot : dl)
                            + " · 线路：" + legacyRouteShortName(activeRoute));
                    if (shaVerified) {
                        progStatus.setText("下载完成，SHA-256 校验通过");
                        progStatus.setTextColor(TvTheme.ACCENT_CYAN);
                    } else {
                        progStatus.setText("下载完成但缺少官方 SHA-256 校验值"
                                + (computedSha.length() > 0 ? ("（本地摘要：" + computedSha.substring(0, Math.min(12, computedSha.length())) + "…）") : "")
                                + "，已禁止自动安装，请前往 GitHub 官方发布页核验");
                        progStatus.setTextColor(TvTheme.ACCENT_AMBER);
                    }
                } else if ("downloading".equals(state) && tot > 0L) {
                    int pct = (int) Math.min(100L, Math.max(0L, (dl * 100L) / tot));
                    progBar.setIndeterminate(false);
                    progBar.setProgress(pct);
                    progMetrics.setText(pct + "% · " + legacyFormatBytes(dl) + " / " + legacyFormatBytes(tot)
                            + (bps > 0L ? (" · " + legacyFormatBytes(bps) + "/s") : "")
                            + " · 线路：" + legacyRouteShortName(activeRoute));
                    progStatus.setText(statusMsg);
                    progStatus.setTextColor(TvTheme.TEXT_MUTED);
                } else if ("downloading".equals(state)) {
                    progBar.setIndeterminate(true);
                    progMetrics.setText("已下载 " + legacyFormatBytes(dl)
                            + (bps > 0L ? (" · " + legacyFormatBytes(bps) + "/s") : "")
                            + " · 线路：" + legacyRouteShortName(activeRoute));
                    progStatus.setText(statusMsg);
                    progStatus.setTextColor(TvTheme.TEXT_MUTED);
                } else {
                    progBar.setIndeterminate(!"failed".equals(state) && !"cancelled".equals(state));
                    progMetrics.setText("线路：" + legacyRouteShortName(activeRoute) + " · " + statusMsg);
                    progStatus.setText(errMsg.length() > 0 ? errMsg : statusMsg);
                    progStatus.setTextColor("failed".equals(state) ? TvTheme.LIVE_RED : TvTheme.TEXT_MUTED);
                }

                if (legacyIsTerminalState(state)) {
                    isDownloading[0] = false;
                    activeUpdateTaskTerminal = true;
                    clearScheduledLegacyPoll();
                    setRoutesEnabledOn.run();
                    skipBtn.setEnabled(true);
                    if ("completed".equals(state)) {
                        // B02: STRICT gate — NEVER launch OS installer unless SHA-256 verified against trusted metadata!
                        if (shaVerified) {
                            File saved = savedPath.length() > 0 ? new File(savedPath) : null;
                            completedFileRef[0] = saved;
                            primaryBtn.setEnabled(true);
                            primaryBtn.setText("立即安装");
                            primaryBtn.requestFocus();
                            if (!autoInstalled[0] && saved != null && saved.exists()) {
                                autoInstalled[0] = true;
                                installLegacyApk(saved);
                            }
                        } else {
                            completedFileRef[0] = null;
                            primaryBtn.setEnabled(true);
                            primaryBtn.setText("前往发布页");
                        }
                    } else {
                        primaryBtn.setEnabled(true);
                        primaryBtn.setText("重试下载");
                    }
                } else {
                    isDownloading[0] = true;
                    activeUpdateTaskTerminal = false;
                    primaryBtn.setEnabled(true);
                    primaryBtn.setText("取消下载");
                    activeUpdatePollTask = pollRunnableRef[0];
                    uiHandler.postDelayed(pollRunnableRef[0], 250L);
                }
            }
        };

        pollRunnableRef[0] = new Runnable() {
            @Override
            public void run() {
                if (legacyDestroyed || updateDialogGen != myGen
                        || activeUpdateTaskId <= 0L || isCancelling[0]) {
                    return;
                }
                final long polledTaskId = activeUpdateTaskId;
                CoreBridge.updatePollDownload(polledTaskId, new CoreBridge.JsonCallback() {
                    @Override
                    public void onResult(boolean ok, JSONObject env, String error) {
                        if (legacyDestroyed || updateDialogGen != myGen
                                || activeUpdateTaskId != polledTaskId || activeUpdateTaskId <= 0L
                                || isCancelling[0]) {
                            return;
                        }
                        if (!ok || env == null) {
                            if (!activeUpdateTaskTerminal) {
                                activeUpdatePollTask = pollRunnableRef[0];
                                uiHandler.postDelayed(pollRunnableRef[0], 500L);
                            }
                            return;
                        }
                        applyProgressSnapshot.onResult(true, env, null);
                    }
                });
            }
        };

        primaryBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                if (dialogRouteChanged[0] && !isDownloading[0]) {
                    dialog.dismiss();
                    checkLegacyUpdateManually();
                    return;
                }
                if (!canDirect || "前往发布页".equals(String.valueOf(primaryBtn.getText()))
                        || "前往官方发布页".equals(String.valueOf(primaryBtn.getText()))) {
                    String targetUrl = fallbackHtmlUrl.length() > 0
                            ? fallbackHtmlUrl
                            : "https://github.com/EventHorizonXT/Dragonfly/releases";
                    try {
                        Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(targetUrl));
                        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        startActivity(i);
                    } catch (Throwable t) {
                        toast("无法打开浏览器: " + targetUrl);
                    }
                    return;
                }
                if (completedFileRef[0] != null && completedFileRef[0].exists()) {
                    installLegacyApk(completedFileRef[0]);
                    return;
                }
                if (isDownloading[0] && activeUpdateTaskId > 0L) {
                    clearScheduledLegacyPoll();
                    isCancelling[0] = true;
                    primaryBtn.setEnabled(false);
                    progStatus.setText("正在取消下载...");
                    progStatus.setTextColor(TvTheme.TEXT_MUTED);
                    final long cancelId = activeUpdateTaskId;
                    CoreBridge.updateCancelDownload(cancelId, new CoreBridge.JsonCallback() {
                        @Override
                        public void onResult(boolean ok, JSONObject env, String error) {
                            if (legacyDestroyed || updateDialogGen != myGen || activeUpdateTaskId != cancelId) {
                                return;
                            }
                            isCancelling[0] = false;
                            clearScheduledLegacyPoll();
                            if (ok && env != null) {
                                JSONObject p = env.optJSONObject("data");
                                if (p != null && p.optLong("task_id", 0L) == cancelId) {
                                    applyProgressSnapshot.onResult(true, env, null);
                                    return;
                                }
                            }
                            if (!activeUpdateTaskTerminal) {
                                activeUpdatePollTask = pollRunnableRef[0];
                                uiHandler.postDelayed(pollRunnableRef[0], 250L);
                                return;
                            }
                            isDownloading[0] = false;
                            activeUpdateTaskTerminal = true;
                            setRoutesEnabledOn.run();
                            skipBtn.setEnabled(true);
                            primaryBtn.setEnabled(true);
                            primaryBtn.setText("重试下载");
                            progBar.setIndeterminate(false);
                            progStatus.setText(error != null && error.length() > 0 ? ("取消失败: " + error) : "下载已停止");
                            progStatus.setTextColor(TvTheme.TEXT_MUTED);
                        }
                    });
                    return;
                }

                clearScheduledLegacyPoll();
                activeUpdateTaskId = 0L;
                isCancelling[0] = false;
                isDownloading[0] = true;
                activeUpdateTaskTerminal = false;
                autoInstalled[0] = false;
                completedFileRef[0] = null;
                setRoutesEnabledOff.run();
                skipBtn.setEnabled(false);
                primaryBtn.setEnabled(false);
                primaryBtn.setText("启动下载...");
                progBox.setVisibility(View.VISIBLE);
                progBar.setIndeterminate(true);
                progMetrics.setText("正在通过 " + legacyRouteShortName(selectedRoute[0]) + " 下载...");
                progStatus.setText("");

                File destDir = resolveLegacyUpdateDir();
                CoreBridge.updateStartDownload(assetObj.toString(), destDir.getAbsolutePath(), selectedRoute[0], new CoreBridge.JsonCallback() {
                    @Override
                    public void onResult(boolean ok, JSONObject env, String error) {
                        if (legacyDestroyed || updateDialogGen != myGen) {
                            if (ok && env != null) {
                                JSONObject p = env.optJSONObject("data");
                                long orphanTaskId = p != null ? p.optLong("task_id", 0L) : 0L;
                                if (orphanTaskId > 0L) {
                                    CoreBridge.updateCancelDownload(orphanTaskId, null);
                                }
                            }
                            return;
                        }
                        if (!ok || env == null) {
                            isDownloading[0] = false;
                            activeUpdateTaskTerminal = true;
                            setRoutesEnabledOn.run();
                            skipBtn.setEnabled(true);
                            primaryBtn.setEnabled(true);
                            primaryBtn.setText("重试下载");
                            progStatus.setText("启动下载失败: " + (error != null ? error : "未知错误"));
                            progStatus.setTextColor(TvTheme.LIVE_RED);
                            return;
                        }
                        JSONObject p = env.optJSONObject("data");
                        if (p == null) {
                            isDownloading[0] = false;
                            activeUpdateTaskTerminal = true;
                            setRoutesEnabledOn.run();
                            skipBtn.setEnabled(true);
                            primaryBtn.setEnabled(true);
                            primaryBtn.setText("重试下载");
                            return;
                        }
                        clearScheduledLegacyPoll();
                        activeUpdateTaskId = p.optLong("task_id", 0L);
                        applyProgressSnapshot.onResult(true, env, null);
                    }
                });
            }
        });

        skipBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                // H05: Reject Skip after route switch invalidated the captured release tag!
                if (isDownloading[0] || dialogRouteChanged[0]) return;
                updateSkippedVersion = latestTag;
                if (cachedUpdateData != null && latestTag.equals(cachedUpdateData.optString("latest_tag", ""))) {
                    try {
                        cachedUpdateData.put("is_skipped", true);
                    } catch (Throwable ignored) {}
                }
                restoreLegacyHeaderStatus();
                saveLegacyUpdatePrefs("已跳过版本 " + latestTag);
                dialog.dismiss();
            }
        });

        closeBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                dialog.dismiss();
            }
        });

        dialog.setOnDismissListener(new DialogInterface.OnDismissListener() {
            @Override
            public void onDismiss(DialogInterface d) {
                if (activeUpdateDialog == dialog) activeUpdateDialog = null;
                stopLegacyUpdatePolling(true);
                if (activeTab == TAB_SETTINGS && !legacyDestroyed) {
                    renderActiveTab();
                }
            }
        });

        dialog.show();
        primaryBtn.requestFocus();
    }

    @Override
    protected void onDestroy() {
        legacyDestroyed = true;
        stopLegacyUpdatePolling(true);
        if (activeUpdateDialog != null && activeUpdateDialog.isShowing()) {
            try {
                activeUpdateDialog.dismiss();
            } catch (Throwable ignored) {}
        }
        activeUpdateDialog = null;
        uiHandler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }
}
