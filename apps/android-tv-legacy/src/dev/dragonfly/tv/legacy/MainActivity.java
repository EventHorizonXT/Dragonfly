package dev.dragonfly.tv.legacy;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.DialogInterface;
import android.content.Intent;
import android.graphics.Typeface;
import android.os.Bundle;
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
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;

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

    // Detail overlay state
    private ScrollView detailOverlay;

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

        // Top 10-foot TV navigation bar
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setBackgroundColor(TvTheme.BG_SURFACE);
        topBar.setPadding(TvTheme.dp(this, 24), TvTheme.dp(this, 12), TvTheme.dp(this, 24), TvTheme.dp(this, 12));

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
        contentHost.setPadding(TvTheme.dp(this, 24), TvTheme.dp(this, 14), TvTheme.dp(this, 24), TvTheme.dp(this, 14));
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
        String dataDir = getFilesDir().getAbsolutePath();
        headerStatus.setText("正在启动 Rust 核心...");
        CoreBridge.initApp(dataDir, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                if (!ok) {
                    headerStatus.setText("核心启动失败: " + error);
                    toast("核心初始化失败: " + error);
                    return;
                }
                refreshCoreState(true);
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

        searchBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                String kw = kwInput.getText().toString().trim();
                if (kw.length() == 0) {
                    toast("请输入搜索关键词");
                    return;
                }
                headerStatus.setText("正在聚合搜索「" + kw + "」...");
                CoreBridge.searchJson(kw, 1, new CoreBridge.JsonCallback() {
                    @Override
                    public void onResult(boolean ok, JSONObject env, String error) {
                        if (!ok || env == null) {
                            toast("搜索失败: " + error);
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
                    }
                });
            }
        });

        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ilp.rightMargin = TvTheme.dp(this, 12);
        row.addView(kwInput, ilp);
        row.addView(searchBtn);
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.bottomMargin = TvTheme.dp(this, 14);
        box.addView(row, rlp);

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

    private void renderLibraryTab() {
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

        CoreBridge.listHistory(20, 0, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                historyBox.removeAllViews();
                JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
                if (arr == null || arr.length() == 0) {
                    historyBox.addView(makeMutedLine("暂无观看记录"));
                    return;
                }
                for (int i = 0; i < arr.length(); i++) {
                    final JSONObject h = arr.optJSONObject(i);
                    if (h == null) continue;
                    String label = h.optString("title", "影片") + " · " + h.optString("episode_name", "")
                            + "  (" + (h.optLong("position_ms", 0) / 1000) + "s)";
                    Button b = makeChipButton(label, false);
                    b.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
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
            }
        });

        CoreBridge.listFavorites(30, 0, new CoreBridge.JsonCallback() {
            @Override
            public void onResult(boolean ok, JSONObject env, String error) {
                favBox.removeAllViews();
                JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
                if (arr == null || arr.length() == 0) {
                    favBox.addView(makeMutedLine("暂无收藏影片"));
                    return;
                }
                for (int i = 0; i < arr.length(); i++) {
                    final JSONObject f = arr.optJSONObject(i);
                    if (f == null) continue;
                    Button b = makeChipButton("★ " + f.optString("title", "收藏"), false);
                    b.setGravity(Gravity.LEFT | Gravity.CENTER_VERTICAL);
                    b.setOnClickListener(new View.OnClickListener() {
                        @Override
                        public void onClick(View v) { openDetail(f); }
                    });
                    LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    lp.bottomMargin = TvTheme.dp(MainActivity.this, 8);
                    favBox.addView(b, lp);
                }
            }
        });

        sv.addView(box);
        contentHost.addView(sv);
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
                                        toast("切换失败: " + error);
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
                        CoreBridge.deleteRepo(rid, new CoreBridge.JsonCallback() {
                            @Override
                            public void onResult(boolean ok, JSONObject env, String error) {
                                if (!ok) {
                                    toast("删除失败: " + error);
                                    return;
                                }
                                toast("已删除配置「" + rname + "」");
                                refreshCoreState(true);
                            }
                        });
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

        LinearLayout.LayoutParams envTitleLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        envTitleLp.topMargin = TvTheme.dp(this, 18);
        TextView envTitle = makeSectionTitle("当前运行环境");
        box.addView(envTitle, envTitleLp);
        String verName = "26.12.23";
        try {
            verName = getPackageManager().getPackageInfo(getPackageName(), 0).versionName;
        } catch (Throwable ignored) {}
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
                                    toast("重命名失败: " + error);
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
                    toast("导入失败: " + error);
                    headerStatus.setText("导入失败: " + error);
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
                    toast("详情加载失败: " + error);
                    return;
                }
                JSONObject detail = env.optJSONObject("data");
                if (detail != null) {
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
    }

    private void showDetailOverlay(final JSONObject detail, final String preferredFlag,
                                   final int preferredEp, final long resumeMs) {
        detailOverlay.removeAllViews();
        final JSONObject sum = detail.optJSONObject("summary");
        final String siteKey = sum != null ? sum.optString("site_key", "") : "";
        final String vodId = sum != null ? sum.optString("vod_id", "") : "";
        final String title = sum != null ? sum.optString("title", "未命名") : "未命名";
        final String poster = sum != null ? sum.optString("poster", "") : "";

        LinearLayout page = new LinearLayout(this);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setPadding(TvTheme.dp(this, 32), TvTheme.dp(this, 24), TvTheme.dp(this, 32), TvTheme.dp(this, 24));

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
                    toast("解析失败: " + error);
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
}
