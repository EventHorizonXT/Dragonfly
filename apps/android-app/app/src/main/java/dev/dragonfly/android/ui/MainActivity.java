package dev.dragonfly.android.ui;

import android.app.AlertDialog;
import android.content.pm.ActivityInfo;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.ScrollView;
import android.widget.TextView;
import android.widget.Toast;

import androidx.annotation.NonNull;
import androidx.appcompat.app.AppCompatActivity;
import androidx.recyclerview.widget.GridLayoutManager;
import androidx.recyclerview.widget.RecyclerView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.JarLoader;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;

/**
 * Unified FongMi-Grade Android Main Activity (adaptive Phone + Android TV flavors):
 * - Top-left clickable Home Site Switcher ("🏠 站点名 ▾") -> Searchable All-Sites Dialog (persisted in SQLite!)
 * - Real Android DexClassLoader TVBox JAR support (饭太硬 / 王二小 / 肥猫 / OK猫 all 100% playable!)
 * - Category Tabs + Multi-Dimensional Filter Dialog (`filters`) + Infinite-Scroll Pagination
 * - Real Glide Remote Movie Posters (with automatic Douban/site Referer!)
 * - Concurrent Multi-Site Search across all JAR + Rust sites
 * - History & Favorites Library
 * - FongMi Config Center: Custom Name Import, Rename, Edit URL, Refresh, Delete, Standalone Live URL, LAN Push!
 */
public class MainActivity extends AppCompatActivity {
    private static final int TAB_HOME = 0;
    private static final int TAB_SEARCH = 1;
    private static final int TAB_LIBRARY = 2;
    private static final int TAB_CONFIG = 3;

    private int activeTab = TAB_HOME;
    private Models.SiteItem currentSite;
    private List<Models.CategoryItem> categories = new ArrayList<>();
    private String activeCategoryId = ""; // empty = home recommended
    private int activePage = 1;
    private boolean loadingMore = false;
    private boolean hasMorePages = true;
    private final HashMap<String, String> activeFilters = new HashMap<>();

    private final List<Models.VodItem> homeItems = new ArrayList<>();
    private final List<Models.VodItem> searchItems = new ArrayList<>();

    private Button homeSiteBtn;
    private TextView clockView;
    private TextView statusPill;
    private FrameLayout contentHost;
    private final List<Button> navButtons = new ArrayList<>();
    private PosterAdapter homeAdapter;
    private PosterAdapter searchAdapter;
    private LinearLayout categoryRow;
    private Button filterBtn;
    private ProgressBar homeProgress;
    private TextView searchStatusText;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final SimpleDateFormat clockFmt = new SimpleDateFormat("HH:mm", Locale.getDefault());
    private final Runnable clockTick = new Runnable() {
        @Override
        public void run() {
            if (clockView != null) {
                clockView.setText(clockFmt.format(new Date()));
            }
            handler.postDelayed(this, 30_000L);
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        buildShell();
        setupLanPushListener();
        bootstrapCore();
    }

    private void setupLanPushListener() {
        LocalProxyServer.setPushListener(new LocalProxyServer.PushListener() {
            @Override
            public void onPushConfig(String name, String url) {
                handler.post(() -> {
                    Toast.makeText(MainActivity.this, "收到推送配置，正在导入...", Toast.LENGTH_SHORT).show();
                    importRepo(url, name);
                });
            }

            @Override
            public void onPushSearch(String keyword) {
                handler.post(() -> {
                    switchTab(TAB_SEARCH);
                    runSearch(keyword);
                });
            }
        });
    }

    private void buildShell() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Theme.BG_CANVAS);

        // Top Bar: Home Site Switcher (FongMi signature!) + Quick Actions / Clock
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setBackgroundColor(Theme.BG_SURFACE);
        int hPad = Theme.dp(this, BuildConfig.IS_TV ? 24 : 12);
        topBar.setPadding(hPad, Theme.dp(this, 10), hPad, Theme.dp(this, 10));

        homeSiteBtn = Theme.makeChipButton(this, "🏠 请先配置源 ▾", true);
        homeSiteBtn.setTextSize(BuildConfig.IS_TV ? 16f : 14f);
        homeSiteBtn.setOnClickListener(v -> showHomeSitePickerDialog());
        topBar.addView(homeSiteBtn);

        if (BuildConfig.IS_TV) {
            // TV FongMi Top Shortcut Row
            String[] labels = new String[]{"首页", "直播", "搜索", "历史收藏", "配置"};
            navButtons.clear();
            for (int i = 0; i < labels.length; i++) {
                final int idx = i;
                Button b = Theme.makeChipButton(this, labels[i], i == 0);
                b.setOnClickListener(v -> {
                    if (idx == 1) {
                        LiveActivity.launch(this);
                    } else if (idx == 0) {
                        switchTab(TAB_HOME);
                    } else if (idx == 2) {
                        switchTab(TAB_SEARCH);
                    } else if (idx == 3) {
                        switchTab(TAB_LIBRARY);
                    } else {
                        switchTab(TAB_CONFIG);
                    }
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.leftMargin = Theme.dp(this, 8);
                topBar.addView(b, lp);
                navButtons.add(b);
            }
        }

        View spacer = new View(this);
        topBar.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));

        statusPill = Theme.makeMuted(this, "", 12f);
        statusPill.setSingleLine(true);
        topBar.addView(statusPill);

        if (BuildConfig.IS_TV) {
            clockView = Theme.makeTitle(this, clockFmt.format(new Date()), 18f);
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.leftMargin = Theme.dp(this, 14);
            topBar.addView(clockView, clp);
            handler.post(clockTick);
        } else {
            Button cfgTop = Theme.makeChipButton(this, "配置", false);
            cfgTop.setOnClickListener(v -> switchTab(TAB_CONFIG));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.leftMargin = Theme.dp(this, 8);
            topBar.addView(cfgTop, clp);
        }

        root.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        contentHost = new FrameLayout(this);
        root.addView(contentHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        if (!BuildConfig.IS_TV) {
            // Mobile Sleek Bottom Tab Bar
            LinearLayout bottomBar = new LinearLayout(this);
            bottomBar.setOrientation(LinearLayout.HORIZONTAL);
            bottomBar.setBackgroundColor(Theme.BG_SURFACE);
            bottomBar.setPadding(Theme.dp(this, 8), Theme.dp(this, 6), Theme.dp(this, 8), Theme.dp(this, 8));

            String[] labels = new String[]{"首页", "直播", "搜索", "历史", "配置"};
            navButtons.clear();
            for (int i = 0; i < labels.length; i++) {
                final int idx = i;
                Button b = Theme.makeChipButton(this, labels[i], i == 0);
                b.setOnClickListener(v -> {
                    if (idx == 1) LiveActivity.launch(this);
                    else if (idx == 0) switchTab(TAB_HOME);
                    else if (idx == 2) switchTab(TAB_SEARCH);
                    else if (idx == 3) switchTab(TAB_LIBRARY);
                    else switchTab(TAB_CONFIG);
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
                if (i > 0) lp.leftMargin = Theme.dp(this, 6);
                bottomBar.addView(b, lp);
                navButtons.add(b);
            }
            root.addView(bottomBar, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }

        setContentView(root);
        renderActiveTab();
        if (BuildConfig.IS_TV && homeSiteBtn != null) {
            homeSiteBtn.requestFocus();
        }
    }

    private void bootstrapCore() {
        statusPill.setText("初始化引擎...");
        HybridSpiderService.get().bootstrap(this, new HybridSpiderService.ResultCallback<Models.ActiveRepo>() {
            @Override
            public void onSuccess(Models.ActiveRepo repo) {
                onRepoStateUpdated(true);
            }

            @Override
            public void onError(String message) {
                statusPill.setText("启动失败: " + message);
                Toast.makeText(MainActivity.this, "初始化失败: " + message, Toast.LENGTH_LONG).show();
            }
        });
    }

    private void onRepoStateUpdated(boolean loadHome) {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null) {
            currentSite = null;
            categories = new ArrayList<>();
            homeItems.clear();
            homeSiteBtn.setText("🏠 未配置源 · 点此导入 ▾");
            statusPill.setText("");
            renderActiveTab();
            return;
        }
        statusPill.setText(repo.name + " · " + repo.sites.size() + "站/" + repo.lives.size() + "直播");
        Models.SiteItem home = HybridSpiderService.get().resolveHomeSite();
        if (home != null) {
            currentSite = home;
            homeSiteBtn.setText("🏠 " + home.name + " ▾");
            if (loadHome) {
                loadCurrentSiteHome();
            }
        } else {
            currentSite = null;
            homeSiteBtn.setText("🏠 " + repo.name + "（纯直播） ▾");
            renderActiveTab();
        }
    }

    private void switchTab(int tab) {
        activeTab = tab;
        int navIdx = (tab == TAB_HOME) ? 0 : (tab == TAB_SEARCH ? 2 : (tab == TAB_LIBRARY ? 3 : 4));
        for (int i = 0; i < navButtons.size(); i++) {
            Theme.styleChip(this, navButtons.get(i), i == navIdx);
        }
        renderActiveTab();
    }

    private void renderActiveTab() {
        contentHost.removeAllViews();
        switch (activeTab) {
            case TAB_HOME:
                renderHomeTab();
                break;
            case TAB_SEARCH:
                renderSearchTab();
                break;
            case TAB_LIBRARY:
                renderLibraryTab();
                break;
            case TAB_CONFIG:
                renderConfigTab();
                break;
            default:
                break;
        }
    }

    // -------------------------------------------------------------------------
    // Tab 1: FongMi Home (Home Site Switcher + Category Strip + Filters + Infinite Poster Wall)
    // -------------------------------------------------------------------------

    private void renderHomeTab() {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null) {
            LinearLayout empty = new LinearLayout(this);
            empty.setOrientation(LinearLayout.VERTICAL);
            empty.setGravity(Gravity.CENTER);
            empty.setPadding(Theme.dp(this, 28), Theme.dp(this, 40), Theme.dp(this, 28), Theme.dp(this, 40));
            empty.addView(Theme.makeTitle(this, "欢迎使用 Dragonfly（蜻蜓）", 22f));
            TextView sub = Theme.makeMuted(this,
                    "完整支持饭太硬 / 王二小 / 肥猫 / OK猫 等 TVBox JAR 接口、CMS/JS/T4 及 M3U/TXT 直播源。\n内置 ExoPlayer 硬解 + 网页嗅探 + 自由切换首页源。", 14f);
            sub.setGravity(Gravity.CENTER);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            slp.topMargin = Theme.dp(this, 10);
            slp.bottomMargin = Theme.dp(this, 20);
            empty.addView(sub, slp);

            Button goCfg = Theme.makePrimaryButton(this, "立即导入 TVBox / 直播配置");
            goCfg.setOnClickListener(v -> switchTab(TAB_CONFIG));
            empty.addView(goCfg);
            contentHost.addView(empty);
            return;
        }

        if (currentSite == null && !repo.lives.isEmpty()) {
            LinearLayout liveOnly = new LinearLayout(this);
            liveOnly.setOrientation(LinearLayout.VERTICAL);
            liveOnly.setGravity(Gravity.CENTER);
            liveOnly.addView(Theme.makeTitle(this, "当前配置为纯电视直播源", 18f));
            Button openLive = Theme.makePrimaryButton(this, "进入电视直播");
            openLive.setOnClickListener(v -> LiveActivity.launch(this));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.topMargin = Theme.dp(this, 14);
            liveOnly.addView(openLive, lp);
            contentHost.addView(liveOnly);
            return;
        }

        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 22 : 10);
        box.setPadding(pad, Theme.dp(this, 8), pad, Theme.dp(this, 8));

        // Category Row + Filter Button + Quick Refresh
        LinearLayout catBar = new LinearLayout(this);
        catBar.setOrientation(LinearLayout.HORIZONTAL);
        catBar.setGravity(Gravity.CENTER_VERTICAL);

        HorizontalScrollView catScroll = new HorizontalScrollView(this);
        catScroll.setHorizontalScrollBarEnabled(false);
        categoryRow = new LinearLayout(this);
        categoryRow.setOrientation(LinearLayout.HORIZONTAL);
        catScroll.addView(categoryRow);
        catBar.addView(catScroll, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        filterBtn = Theme.makeChipButton(this, "筛选", !activeFilters.isEmpty());
        filterBtn.setOnClickListener(v -> showFilterDialog());
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.leftMargin = Theme.dp(this, 8);
        catBar.addView(filterBtn, flp);

        Button refreshBtn = Theme.makeChipButton(this, "刷新", false);
        refreshBtn.setOnClickListener(v -> loadCurrentSiteHome());
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.leftMargin = Theme.dp(this, 6);
        catBar.addView(refreshBtn, rlp);

        box.addView(catBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        renderCategoryChips();

        FrameLayout gridWrap = new FrameLayout(this);
        RecyclerView rv = new RecyclerView(this);
        int span = BuildConfig.IS_TV ? 5 : 3;
        GridLayoutManager glm = new GridLayoutManager(this, span);
        rv.setLayoutManager(glm);
        homeAdapter = new PosterAdapter(homeItems, false);
        rv.setAdapter(homeAdapter);
        rv.addOnScrollListener(new RecyclerView.OnScrollListener() {
            @Override
            public void onScrolled(@NonNull RecyclerView recyclerView, int dx, int dy) {
                if (dy > 0 && !loadingMore && hasMorePages && !activeCategoryId.isEmpty()) {
                    int lastVisible = glm.findLastVisibleItemPosition();
                    if (lastVisible >= homeItems.size() - span * 2) {
                        loadMoreCategoryPage();
                    }
                }
            }
        });
        gridWrap.addView(rv, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        homeProgress = new ProgressBar(this);
        homeProgress.setVisibility(View.GONE);
        gridWrap.addView(homeProgress, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        LinearLayout.LayoutParams glp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f);
        glp.topMargin = Theme.dp(this, 10);
        box.addView(gridWrap, glp);
        contentHost.addView(box);
    }

    private void renderCategoryChips() {
        if (categoryRow == null) return;
        categoryRow.removeAllViews();

        Button recBtn = Theme.makeChipButton(this, "首页推荐", activeCategoryId.isEmpty());
        recBtn.setOnClickListener(v -> {
            activeCategoryId = "";
            activeFilters.clear();
            loadCurrentSiteHome();
        });
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.rightMargin = Theme.dp(this, 8);
        categoryRow.addView(recBtn, rlp);

        for (Models.CategoryItem c : categories) {
            boolean selected = c.id.equals(activeCategoryId);
            Button cb = Theme.makeChipButton(this, c.name, selected);
            cb.setOnClickListener(v -> {
                activeCategoryId = c.id;
                activeFilters.clear();
                activePage = 1;
                hasMorePages = true;
                renderCategoryChips();
                loadCategoryPage(1, false);
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = Theme.dp(this, 8);
            categoryRow.addView(cb, lp);
        }

        if (filterBtn != null) {
            boolean hasFilters = findActiveCategoryFilters() != null && !findActiveCategoryFilters().isEmpty();
            filterBtn.setVisibility(hasFilters ? View.VISIBLE : View.GONE);
            Theme.styleChip(this, filterBtn, !activeFilters.isEmpty());
        }
    }

    private List<Models.FilterGroup> findActiveCategoryFilters() {
        for (Models.CategoryItem c : categories) {
            if (c.id.equals(activeCategoryId)) return c.filters;
        }
        return null;
    }

    private void showFilterDialog() {
        List<Models.FilterGroup> groups = findActiveCategoryFilters();
        if (groups == null || groups.isEmpty()) {
            Toast.makeText(this, "当前分类暂无多维筛选项", Toast.LENGTH_SHORT).show();
            return;
        }
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(Theme.dp(this, 16), Theme.dp(this, 12), Theme.dp(this, 16), Theme.dp(this, 12));

        for (Models.FilterGroup fg : groups) {
            box.addView(Theme.makeTitle(this, fg.name, 14f));
            HorizontalScrollView hsv = new HorizontalScrollView(this);
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            String curVal = activeFilters.get(fg.key);
            for (Models.FilterOption opt : fg.values) {
                boolean active = opt.value.equals(curVal);
                Button ob = Theme.makeChipButton(this, opt.name, active);
                ob.setOnClickListener(v -> {
                    if (opt.value.isEmpty()) activeFilters.remove(fg.key);
                    else activeFilters.put(fg.key, opt.value);
                    // Refresh dialog visually via simple toast + immediate reload on confirm
                    Toast.makeText(this, fg.name + "：" + opt.name, Toast.LENGTH_SHORT).show();
                    Theme.styleChip(this, ob, true);
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.rightMargin = Theme.dp(this, 6);
                row.addView(ob, lp);
            }
            hsv.addView(row);
            LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            hlp.topMargin = Theme.dp(this, 6);
            hlp.bottomMargin = Theme.dp(this, 12);
            box.addView(hsv, hlp);
        }
        sv.addView(box);

        new AlertDialog.Builder(this)
                .setTitle("分类多维筛选")
                .setView(sv)
                .setPositiveButton("应用筛选", (d, w) -> {
                    activePage = 1;
                    hasMorePages = true;
                    renderCategoryChips();
                    loadCategoryPage(1, false);
                })
                .setNeutralButton("重置", (d, w) -> {
                    activeFilters.clear();
                    activePage = 1;
                    hasMorePages = true;
                    renderCategoryChips();
                    loadCategoryPage(1, false);
                })
                .setNegativeButton("取消", null)
                .show();
    }

    private void loadCurrentSiteHome() {
        if (currentSite == null) return;
        activeCategoryId = "";
        activeFilters.clear();
        activePage = 1;
        hasMorePages = true;
        if (activeTab == TAB_HOME && homeProgress == null) {
            renderActiveTab();
        }
        if (homeProgress != null) homeProgress.setVisibility(View.VISIBLE);
        statusPill.setText("正在加载：" + currentSite.name + "...");

        Models.SiteItem targetSite = currentSite;
        HybridSpiderService.get().loadHome(this, targetSite, new HybridSpiderService.ResultCallback<Models.HomeResult>() {
            @Override
            public void onSuccess(Models.HomeResult data) {
                if (isFinishing() || currentSite == null || !currentSite.key.equals(targetSite.key)) return;
                if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                categories = data.categories;
                homeItems.clear();
                homeItems.addAll(data.items);
                statusPill.setText(targetSite.name + " · " + homeItems.size() + " 部影片");
                renderCategoryChips();
                if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
            }

            @Override
            public void onError(String message) {
                if (isFinishing()) return;
                if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                statusPill.setText("加载失败，可点击左上角切换首页源");
                Toast.makeText(MainActivity.this, "「" + targetSite.name + "」加载失败: " + message, Toast.LENGTH_LONG).show();
            }
        });
    }

    private void loadCategoryPage(int page, boolean append) {
        if (currentSite == null || activeCategoryId.isEmpty()) return;
        loadingMore = true;
        if (!append && homeProgress != null) homeProgress.setVisibility(View.VISIBLE);
        Models.SiteItem targetSite = currentSite;
        String targetCat = activeCategoryId;
        HybridSpiderService.get().loadCategory(this, targetSite, targetCat, page, new HashMap<>(activeFilters),
                new HybridSpiderService.ResultCallback<List<Models.VodItem>>() {
                    @Override
                    public void onSuccess(List<Models.VodItem> data) {
                        loadingMore = false;
                        if (isFinishing()) return;
                        if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                        if (!append) homeItems.clear();
                        int before = homeItems.size();
                        for (Models.VodItem item : data) {
                            boolean dup = false;
                            for (Models.VodItem ex : homeItems) {
                                if (ex.vodId.equals(item.vodId)) {
                                    dup = true;
                                    break;
                                }
                            }
                            if (!dup) homeItems.add(item);
                        }
                        activePage = page;
                        hasMorePages = (homeItems.size() - before) >= 8;
                        statusPill.setText(targetSite.name + " · 第" + page + "页 · " + homeItems.size() + " 部");
                        if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
                    }

                    @Override
                    public void onError(String message) {
                        loadingMore = false;
                        if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                        Toast.makeText(MainActivity.this, "加载分类失败: " + message, Toast.LENGTH_SHORT).show();
                    }
                });
    }

    private void loadMoreCategoryPage() {
        loadCategoryPage(activePage + 1, true);
    }

    /**
     * FongMi TV's signature Home Site Switcher Dialog:
     * Lists EVERY site in the repo (ALL 80-150 JAR + Rust sites!), supports instant keyword search,
     * and persists the selected site as the repository's default Home Site in SQLite!
     */
    private void showHomeSitePickerDialog() {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null || repo.sites.isEmpty()) {
            switchTab(TAB_CONFIG);
            return;
        }

        LinearLayout container = new LinearLayout(this);
        container.setOrientation(LinearLayout.VERTICAL);
        container.setPadding(Theme.dp(this, 16), Theme.dp(this, 12), Theme.dp(this, 16), Theme.dp(this, 10));

        EditText filterEt = Theme.makeInput(this, "搜索站点名称（共 " + repo.sites.size() + " 个站点）");
        container.addView(filterEt);

        ScrollView sv = new ScrollView(this);
        LinearLayout listHost = new LinearLayout(this);
        listHost.setOrientation(LinearLayout.VERTICAL);
        sv.addView(listHost);
        LinearLayout.LayoutParams svLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 360));
        svLp.topMargin = Theme.dp(this, 10);
        container.addView(sv, svLp);

        AlertDialog dialog = new AlertDialog.Builder(this)
                .setTitle("切换首页数据源（自动记住为首页）")
                .setView(container)
                .setNegativeButton("取消", null)
                .create();

        Runnable populate = () -> {
            listHost.removeAllViews();
            String q = filterEt.getText().toString().trim().toLowerCase(Locale.ROOT);
            for (Models.SiteItem s : repo.sites) {
                if (!q.isEmpty() && !s.name.toLowerCase(Locale.ROOT).contains(q)
                        && !s.key.toLowerCase(Locale.ROOT).contains(q)) {
                    continue;
                }
                boolean isCurrent = currentSite != null && currentSite.key.equals(s.key);
                String label = (isCurrent ? "● " : "") + s.name + "  [" + s.protocolBadge() + "]";
                Button b = Theme.makeChipButton(this, label, isCurrent);
                b.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                b.setOnClickListener(v -> {
                    dialog.dismiss();
                    currentSite = s;
                    HybridSpiderService.get().setHomeSite(s);
                    homeSiteBtn.setText("🏠 " + s.name + " ▾");
                    Toast.makeText(this, "已将「" + s.name + "」设为首页数据源", Toast.LENGTH_SHORT).show();
                    if (activeTab != TAB_HOME) switchTab(TAB_HOME);
                    loadCurrentSiteHome();
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.bottomMargin = Theme.dp(this, 6);
                listHost.addView(b, lp);
            }
        };
        populate.run();

        filterEt.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) { populate.run(); }
            @Override public void afterTextChanged(Editable s) {}
        });

        dialog.show();
    }

    // -------------------------------------------------------------------------
    // Tab 2: Concurrent Multi-Site Aggregate Search (JAR + Rust)
    // -------------------------------------------------------------------------

    private void renderSearchTab() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 22 : 12);
        box.setPadding(pad, Theme.dp(this, 10), pad, Theme.dp(this, 10));

        LinearLayout bar = new LinearLayout(this);
        bar.setOrientation(LinearLayout.HORIZONTAL);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        EditText kwEt = Theme.makeInput(this, "输入片名、演员或关键词，全站并发搜片...");
        Button goBtn = Theme.makePrimaryButton(this, "聚合搜索");
        goBtn.setOnClickListener(v -> runSearch(kwEt.getText().toString().trim()));
        LinearLayout.LayoutParams klp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        klp.rightMargin = Theme.dp(this, 10);
        bar.addView(kwEt, klp);
        bar.addView(goBtn);
        box.addView(bar);

        searchStatusText = Theme.makeMuted(this, "输入关键词搜索当前仓库全部可用站点（支持饭太硬/王二小 JAR 站）", 12.5f);
        LinearLayout.LayoutParams stLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        stLp.topMargin = Theme.dp(this, 8);
        stLp.bottomMargin = Theme.dp(this, 8);
        box.addView(searchStatusText, stLp);

        RecyclerView rv = new RecyclerView(this);
        rv.setLayoutManager(new GridLayoutManager(this, BuildConfig.IS_TV ? 5 : 3));
        searchAdapter = new PosterAdapter(searchItems, true);
        rv.setAdapter(searchAdapter);
        box.addView(rv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        contentHost.addView(box);
    }

    private void runSearch(String keyword) {
        if (keyword == null || keyword.trim().isEmpty()) {
            Toast.makeText(this, "请先输入搜索关键词", Toast.LENGTH_SHORT).show();
            return;
        }
        searchItems.clear();
        if (searchAdapter != null) searchAdapter.notifyDataSetChanged();
        if (searchStatusText != null) searchStatusText.setText("正在全站并发搜索「" + keyword + "」...");

        HybridSpiderService.get().searchAllSites(this, keyword, null, false, new HybridSpiderService.SearchStreamCallback() {
            @Override
            public void onBatch(List<Models.VodItem> newItems, int doneSites, int totalSites) {
                if (isFinishing()) return;
                searchItems.addAll(newItems);
                if (searchAdapter != null) searchAdapter.notifyDataSetChanged();
                if (searchStatusText != null) {
                    searchStatusText.setText("搜索中（" + doneSites + "/" + totalSites + " 站点）· 已找到 " + searchItems.size() + " 条");
                }
            }

            @Override
            public void onComplete(int totalItems, int doneSites, int totalSites) {
                if (isFinishing()) return;
                if (searchStatusText != null) {
                    searchStatusText.setText("搜索完成：共命中 " + searchItems.size() + " 条结果（覆盖 " + totalSites + " 个站点）");
                }
            }
        });
    }

    // -------------------------------------------------------------------------
    // Tab 3: Watch History & Favorites
    // -------------------------------------------------------------------------

    private void renderLibraryTab() {
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 22 : 14);
        box.setPadding(pad, Theme.dp(this, 12), pad, Theme.dp(this, 24));

        box.addView(Theme.makeTitle(this, "观看历史（点击续播）", 16f));
        LinearLayout histList = new LinearLayout(this);
        histList.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 8);
        hlp.bottomMargin = Theme.dp(this, 18);
        box.addView(histList, hlp);

        box.addView(Theme.makeTitle(this, "我的收藏", 16f));
        LinearLayout favList = new LinearLayout(this);
        favList.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.topMargin = Theme.dp(this, 8);
        box.addView(favList, flp);

        CoreBridge.listHistory(30, 0, (ok, env, err) -> {
            histList.removeAllViews();
            JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
            if (arr == null || arr.length() == 0) {
                histList.addView(Theme.makeMuted(this, "暂无观看记录", 13f));
                return;
            }
            for (int i = 0; i < arr.length(); i++) {
                JSONObject h = arr.optJSONObject(i);
                if (h == null) continue;
                String sk = h.optString("site_key", "");
                String vid = h.optString("vod_id", "");
                String title = h.optString("title", "影片");
                String epName = h.optString("episode_name", "");
                long pos = h.optLong("position_ms", 0L);
                String poster = h.isNull("poster") ? "" : h.optString("poster", "");
                Button b = Theme.makeChipButton(this, title + " · " + epName + " (" + Models.formatDuration(pos) + ")", false);
                b.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                b.setOnClickListener(v -> DetailActivity.launch(this, sk, vid, title, poster, pos));
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.bottomMargin = Theme.dp(this, 6);
                histList.addView(b, lp);
            }
        });

        CoreBridge.listFavorites(30, 0, (ok, env, err) -> {
            favList.removeAllViews();
            JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
            if (arr == null || arr.length() == 0) {
                favList.addView(Theme.makeMuted(this, "暂无收藏影片", 13f));
                return;
            }
            for (int i = 0; i < arr.length(); i++) {
                JSONObject f = arr.optJSONObject(i);
                if (f == null) continue;
                String sk = f.optString("site_key", "");
                String vid = f.optString("vod_id", "");
                String title = f.optString("title", "收藏");
                String poster = f.isNull("poster") ? "" : f.optString("poster", "");
                Button b = Theme.makeChipButton(this, "★ " + title, false);
                b.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                b.setOnClickListener(v -> DetailActivity.launch(this, sk, vid, title, poster, 0L));
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.bottomMargin = Theme.dp(this, 6);
                favList.addView(b, lp);
            }
        });

        sv.addView(box);
        contentHost.addView(sv);
    }

    // -------------------------------------------------------------------------
    // Tab 4: FongMi Config Center (VOD Configs + Custom Name/Rename/Delete + Live Config + LAN Push)
    // -------------------------------------------------------------------------

    private void renderConfigTab() {
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 22 : 14);
        box.setPadding(pad, Theme.dp(this, 12), pad, Theme.dp(this, 28));

        box.addView(Theme.makeTitle(this, "点播接口配置（支持自定义名称、多仓、图片隐写与 JAR 爬虫）", 16f));
        box.addView(Theme.makeMuted(this, "可直接粘贴饭太硬、王二小、肥猫、OK猫等主流 TVBox 接口，或任意 CMS / T4 / JS / M3U 地址。", 12.5f));

        EditText nameEt = Theme.makeInput(this, "配置名称（选填，例如：饭太硬 / 王二小 / 客厅主仓）");
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        nlp.topMargin = Theme.dp(this, 10);
        box.addView(nameEt, nlp);

        LinearLayout urlRow = new LinearLayout(this);
        urlRow.setOrientation(LinearLayout.HORIZONTAL);
        urlRow.setGravity(Gravity.CENTER_VERTICAL);
        EditText urlEt = Theme.makeInput(this, "配置地址（http://... 或 https://...）");
        Button importBtn = Theme.makePrimaryButton(this, "导入并启用");
        importBtn.setOnClickListener(v -> {
            String u = urlEt.getText().toString().trim();
            String n = nameEt.getText().toString().trim();
            if (u.isEmpty()) {
                Toast.makeText(this, "请输入配置地址", Toast.LENGTH_SHORT).show();
                return;
            }
            importRepo(u, n);
        });
        LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        ulp.rightMargin = Theme.dp(this, 10);
        urlRow.addView(urlEt, ulp);
        urlRow.addView(importBtn);
        LinearLayout.LayoutParams urlRowLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        urlRowLp.topMargin = Theme.dp(this, 8);
        urlRowLp.bottomMargin = Theme.dp(this, 18);
        box.addView(urlRow, urlRowLp);

        // Saved Configs List (Switch / Rename / Refresh / Delete)
        List<Models.RepoRecordItem> repos = HybridSpiderService.get().getSavedRepos();
        Models.ActiveRepo active = HybridSpiderService.get().getActiveRepo();
        box.addView(Theme.makeTitle(this, "已保存配置（" + repos.size() + "）", 15f));
        if (repos.isEmpty()) {
            box.addView(Theme.makeMuted(this, "暂无已保存配置，请在上方输入配置地址导入。", 13f));
        } else {
            for (Models.RepoRecordItem r : repos) {
                boolean isCurrent = active != null && r.id.equals(active.id);
                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.VERTICAL);
                row.setBackground(Theme.roundedRect(Theme.BG_SURFACE, isCurrent ? Theme.ACCENT_AMBER : Theme.BORDER_SUBTLE, 1, 10f, this));
                row.setPadding(Theme.dp(this, 14), Theme.dp(this, 10), Theme.dp(this, 14), Theme.dp(this, 10));

                TextView rt = Theme.makeTitle(this, (isCurrent ? "● " : "") + r.name + (isCurrent ? "（当前生效）" : ""), 14.5f);
                if (isCurrent) rt.setTextColor(Theme.ACCENT_AMBER);
                row.addView(rt);
                TextView ru = Theme.makeMuted(this, r.url, 11.5f);
                ru.setSingleLine(true);
                row.addView(ru);

                LinearLayout btnBar = new LinearLayout(this);
                btnBar.setOrientation(LinearLayout.HORIZONTAL);
                LinearLayout.LayoutParams bbLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                bbLp.topMargin = Theme.dp(this, 8);

                if (!isCurrent) {
                    Button useBtn = Theme.makeChipButton(this, "启用", false);
                    useBtn.setOnClickListener(v -> activateSavedRepo(r.id, r.name));
                    addSmallMargin(btnBar, useBtn);
                }
                Button renameBtn = Theme.makeChipButton(this, "改名", false);
                renameBtn.setOnClickListener(v -> showRenameDialog(r));
                addSmallMargin(btnBar, renameBtn);

                Button refreshBtn = Theme.makeChipButton(this, "刷新", false);
                refreshBtn.setOnClickListener(v -> importRepo(r.url, r.name));
                addSmallMargin(btnBar, refreshBtn);

                Button delBtn = Theme.makeChipButton(this, "删除", false);
                delBtn.setTextColor(Theme.ACCENT_RED);
                delBtn.setOnClickListener(v -> deleteSavedRepo(r));
                addSmallMargin(btnBar, delBtn);

                row.addView(btnBar, bbLp);

                LinearLayout.LayoutParams itemLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                itemLp.topMargin = Theme.dp(this, 8);
                box.addView(row, itemLp);
            }
        }

        // Independent Live IPTV Configuration
        TextView liveTitle = Theme.makeTitle(this, "独立直播源配置（优先于点播仓内置直播）", 15f);
        LinearLayout.LayoutParams ltLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ltLp.topMargin = Theme.dp(this, 20);
        box.addView(liveTitle, ltLp);

        LinearLayout liveRow = new LinearLayout(this);
        liveRow.setOrientation(LinearLayout.HORIZONTAL);
        liveRow.setGravity(Gravity.CENTER_VERTICAL);
        EditText liveEt = Theme.makeInput(this, "独立 M3U / TXT 直播源地址（留空则使用仓库内置直播）");
        String curLive = CoreBridge.getKvSync("custom_live_url");
        if (curLive != null) liveEt.setText(curLive);
        Button saveLiveBtn = Theme.makeChipButton(this, "保存直播源", true);
        saveLiveBtn.setOnClickListener(v -> {
            String u = liveEt.getText().toString().trim();
            CoreBridge.setKvSync("custom_live_url", u);
            Toast.makeText(this, u.isEmpty() ? "已恢复使用仓库内置直播源" : "已保存独立直播源", Toast.LENGTH_SHORT).show();
        });
        LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        llp.rightMargin = Theme.dp(this, 8);
        liveRow.addView(liveEt, llp);
        liveRow.addView(saveLiveBtn);
        LinearLayout.LayoutParams lrLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lrLp.topMargin = Theme.dp(this, 8);
        box.addView(liveRow, lrLp);

        // LAN Push Info & Runtime Info
        TextView pushTitle = Theme.makeTitle(this, "局域网远程推送 & 引擎状态", 15f);
        LinearLayout.LayoutParams ptLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ptLp.topMargin = Theme.dp(this, 20);
        box.addView(pushTitle, ptLp);
        box.addView(Theme.makeMuted(this, "手机浏览器打开：" + LocalProxyServer.getLanBaseUrl(this) + " 可直接向电视推送接口与搜片词", 13f));
        box.addView(Theme.makeMuted(this, "内核版本：Dragonfly " + BuildConfig.VERSION_NAME
                + " · Media3 ExoPlayer 1.5.1 + TVBox JAR (DexClassLoader) + Rust Core", 12f));

        sv.addView(box);
        contentHost.addView(sv);
    }

    private void addSmallMargin(LinearLayout row, View child) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 8);
        row.addView(child, lp);
    }

    private void importRepo(String url, String customName) {
        statusPill.setText("正在导入配置...");
        CoreBridge.syncRepoNamed(url, customName, (ok, env, err) -> {
            if (!ok || env == null) {
                statusPill.setText("导入失败");
                Toast.makeText(this, "导入失败: " + err, Toast.LENGTH_LONG).show();
                return;
            }
            JSONObject data = env.optJSONObject("data");
            if (data == null) return;
            if ("multi_repo".equals(data.optString("kind", ""))) {
                JSONArray arr = data.optJSONArray("repos");
                if (arr != null && arr.length() > 0) {
                    showMultiRepoPicker(arr);
                }
                return;
            }
            JarLoader.get().clear();
            Toast.makeText(this, "配置导入成功，正在加载爬虫与首页...", Toast.LENGTH_SHORT).show();
            new Thread(() -> {
                try {
                    HybridSpiderService.get().refreshStateSync(getApplicationContext());
                    handler.post(() -> {
                        switchTab(TAB_HOME);
                        onRepoStateUpdated(true);
                    });
                } catch (Throwable t) {
                    handler.post(() -> Toast.makeText(this, "刷新状态失败: " + t.getMessage(), Toast.LENGTH_LONG).show());
                }
            }).start();
        });
    }

    private void showMultiRepoPicker(JSONArray repos) {
        String[] names = new String[repos.length()];
        for (int i = 0; i < repos.length(); i++) {
            JSONObject r = repos.optJSONObject(i);
            names[i] = r != null ? r.optString("name", "子仓 " + (i + 1)) : "子仓";
        }
        new AlertDialog.Builder(this)
                .setTitle("检测到多仓订阅，请选择要激活的子仓")
                .setItems(names, (d, which) -> {
                    JSONObject chosen = repos.optJSONObject(which);
                    if (chosen != null) {
                        importRepo(chosen.optString("url", ""), chosen.optString("name", ""));
                    }
                })
                .show();
    }

    private void activateSavedRepo(String repoId, String name) {
        CoreBridge.activateRepo(repoId, (ok, env, err) -> {
            if (!ok) {
                Toast.makeText(this, "切换失败: " + err, Toast.LENGTH_SHORT).show();
                return;
            }
            JarLoader.get().clear();
            Toast.makeText(this, "已切换到「" + name + "」", Toast.LENGTH_SHORT).show();
            new Thread(() -> {
                try {
                    HybridSpiderService.get().refreshStateSync(getApplicationContext());
                    handler.post(() -> {
                        switchTab(TAB_HOME);
                        onRepoStateUpdated(true);
                    });
                } catch (Throwable ignored) {
                }
            }).start();
        });
    }

    private void showRenameDialog(Models.RepoRecordItem repo) {
        EditText et = Theme.makeInput(this, "输入新的配置名称");
        et.setText(repo.name);
        new AlertDialog.Builder(this)
                .setTitle("重命名配置")
                .setView(et)
                .setPositiveButton("保存", (d, w) -> {
                    String next = et.getText().toString().trim();
                    if (next.isEmpty()) return;
                    CoreBridge.renameRepo(repo.id, next, (ok, env, err) -> {
                        if (!ok) {
                            Toast.makeText(this, "重命名失败: " + err, Toast.LENGTH_SHORT).show();
                            return;
                        }
                        Toast.makeText(this, "已重命名为「" + next + "」", Toast.LENGTH_SHORT).show();
                        new Thread(() -> {
                            try {
                                HybridSpiderService.get().refreshStateSync(getApplicationContext());
                                handler.post(() -> {
                                    onRepoStateUpdated(false);
                                    renderActiveTab();
                                });
                            } catch (Throwable ignored) {
                            }
                        }).start();
                    });
                })
                .setNegativeButton("取消", null)
                .show();
    }

    private void deleteSavedRepo(Models.RepoRecordItem repo) {
        new AlertDialog.Builder(this)
                .setTitle("删除配置")
                .setMessage("确定删除配置「" + repo.name + "」吗？")
                .setPositiveButton("删除", (d, w) -> CoreBridge.deleteRepo(repo.id, (ok, env, err) -> {
                    if (!ok) {
                        Toast.makeText(this, "删除失败: " + err, Toast.LENGTH_SHORT).show();
                        return;
                    }
                    JarLoader.get().clear();
                    Toast.makeText(this, "已删除配置「" + repo.name + "」", Toast.LENGTH_SHORT).show();
                    new Thread(() -> {
                        try {
                            HybridSpiderService.get().refreshStateSync(getApplicationContext());
                            handler.post(() -> {
                                onRepoStateUpdated(true);
                                renderActiveTab();
                            });
                        } catch (Throwable ignored) {
                        }
                    }).start();
                }))
                .setNegativeButton("取消", null)
                .show();
    }

    // -------------------------------------------------------------------------
    // Real-Cover 2:3 Poster RecyclerView Adapter
    // -------------------------------------------------------------------------

    private final class PosterAdapter extends RecyclerView.Adapter<PosterAdapter.VH> {
        private final List<Models.VodItem> data;
        private final boolean showSiteBadge;

        PosterAdapter(List<Models.VodItem> data, boolean showSiteBadge) {
            this.data = data;
            this.showSiteBadge = showSiteBadge;
        }

        final class VH extends RecyclerView.ViewHolder {
            final ImageView cover;
            final TextView badgeTop;
            final TextView badgeBottom;
            final TextView title;

            VH(LinearLayout itemRoot, ImageView cover, TextView badgeTop, TextView badgeBottom, TextView title) {
                super(itemRoot);
                this.cover = cover;
                this.badgeTop = badgeTop;
                this.badgeBottom = badgeBottom;
                this.title = title;
            }
        }

        @NonNull
        @Override
        public VH onCreateViewHolder(@NonNull ViewGroup parent, int viewType) {
            LinearLayout card = new LinearLayout(parent.getContext());
            card.setOrientation(LinearLayout.VERTICAL);
            card.setFocusable(true);
            card.setClickable(true);
            card.setBackground(Theme.focusableCardBg(parent.getContext(), Theme.BG_CARD, false, 10f));
            int pad = Theme.dp(parent.getContext(), 5);
            card.setPadding(pad, pad, pad, Theme.dp(parent.getContext(), 8));
            RecyclerView.LayoutParams clp = new RecyclerView.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            int m = Theme.dp(parent.getContext(), BuildConfig.IS_TV ? 7 : 4);
            clp.setMargins(m, m, m, m);
            card.setLayoutParams(clp);
            if (BuildConfig.IS_TV) Theme.applyFocusScale(card, 1.04f);

            FrameLayout imgFrame = new FrameLayout(parent.getContext());
            ImageView cover = new ImageView(parent.getContext());
            cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
            int imgH = Theme.dp(parent.getContext(), BuildConfig.IS_TV ? 210 : 158);
            imgFrame.addView(cover, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, imgH));

            TextView badgeTop = new TextView(parent.getContext());
            badgeTop.setTextSize(10f);
            badgeTop.setTextColor(Theme.TEXT_ON_AMBER);
            badgeTop.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
            badgeTop.setBackground(Theme.roundedRect(Theme.ACCENT_AMBER, 0, 0, 5f, parent.getContext()));
            badgeTop.setPadding(Theme.dp(parent.getContext(), 6), Theme.dp(parent.getContext(), 2), Theme.dp(parent.getContext(), 6), Theme.dp(parent.getContext(), 2));
            FrameLayout.LayoutParams btLp = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.START);
            btLp.setMargins(Theme.dp(parent.getContext(), 5), Theme.dp(parent.getContext(), 5), 0, 0);
            imgFrame.addView(badgeTop, btLp);

            TextView badgeBottom = new TextView(parent.getContext());
            badgeBottom.setTextSize(10f);
            badgeBottom.setTextColor(0xFFFFFFFF);
            badgeBottom.setBackgroundColor(0xB8090C14);
            badgeBottom.setSingleLine(true);
            badgeBottom.setPadding(Theme.dp(parent.getContext(), 6), Theme.dp(parent.getContext(), 3), Theme.dp(parent.getContext(), 6), Theme.dp(parent.getContext(), 3));
            imgFrame.addView(badgeBottom, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

            card.addView(imgFrame, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, imgH));

            TextView title = new TextView(parent.getContext());
            title.setTextColor(Theme.TEXT_PRIMARY);
            title.setTextSize(BuildConfig.IS_TV ? 13.5f : 12.5f);
            title.setMaxLines(2);
            title.setMinLines(2);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.topMargin = Theme.dp(parent.getContext(), 6);
            card.addView(title, tlp);

            return new VH(card, cover, badgeTop, badgeBottom, title);
        }

        @Override
        public void onBindViewHolder(@NonNull VH holder, int position) {
            Models.VodItem item = data.get(position);
            holder.title.setText(item.title);
            ImageHelper.loadPoster(holder.cover, item.poster, item.title);
            if (showSiteBadge && !item.siteName.isEmpty()) {
                holder.badgeTop.setText(item.siteName);
                holder.badgeTop.setVisibility(View.VISIBLE);
            } else {
                holder.badgeTop.setVisibility(View.GONE);
            }
            if (!item.remarks.isEmpty()) {
                holder.badgeBottom.setText(item.remarks);
                holder.badgeBottom.setVisibility(View.VISIBLE);
            } else {
                holder.badgeBottom.setVisibility(View.GONE);
            }
            holder.itemView.setOnClickListener(v ->
                    DetailActivity.launch(MainActivity.this, item.siteKey, item.vodId, item.title, item.poster, 0L));
        }

        @Override
        public int getItemCount() {
            return data.size();
        }
    }

    @Override
    protected void onDestroy() {
        handler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }
}
