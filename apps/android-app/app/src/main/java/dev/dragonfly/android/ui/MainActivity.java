package dev.dragonfly.android.ui;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.pm.ActivityInfo;
import android.graphics.Typeface;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextUtils;
import android.text.TextWatcher;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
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

import androidx.appcompat.app.AlertDialog;

import androidx.activity.OnBackPressedCallback;
import androidx.annotation.NonNull;
import androidx.appcompat.app.AppCompatActivity;
import androidx.recyclerview.widget.GridLayoutManager;
import androidx.recyclerview.widget.RecyclerView;
import androidx.swiperefreshlayout.widget.SwipeRefreshLayout;

import com.google.android.material.bottomsheet.BottomSheetDialog;

import org.json.JSONArray;
import org.json.JSONObject;

import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CloudDriveStore;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.JarLoader;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;

/**
 * Dragonfly FongMi-Grade Android Main Activity (OLED Cinema Mobile + 10-foot Android TV):
 * - Bulletproof Android 5–15 Edge-to-Edge WindowInsets (zero status-bar or gesture-pill overlap)
 * - Clean Home Site Switcher Pill (zero overflow/clipping) -> Mobile BottomSheet / TV Dark Dialog
 * - True 2:3 Aspect-Ratio Borderless Cinema Poster Grid with dark frosted single-line badges,
 *   eased multi-stop scrims, tabular numerals, and rich cinema placeholder art
 * - Vector-Icon 5-Tab Bottom Bar on Mobile (zero boxed buttons) & D-Pad Top Bar on TV
 * - Unified Pill Search Bar (IME search action, dynamic clear button, recent search chips)
 * - Swipe-to-refresh, multi-dimensional filters, History/Favorites with thumbnails, Config Center
 */
public class MainActivity extends AppCompatActivity {
    private static final int TAB_HOME = 0;
    private static final int TAB_SEARCH = 1;
    private static final int TAB_LIBRARY = 2;
    private static final int TAB_CONFIG = 3;

    private int activeTab = TAB_HOME;
    private Models.SiteItem currentSite;
    private List<Models.CategoryItem> categories = new ArrayList<>();
    private String activeCategoryId = "";
    private int activePage = 1;
    private boolean loadingMore = false;
    private boolean hasMorePages = true;
    private final HashMap<String, String> activeFilters = new HashMap<>();
    private String lastSearchQuery = "";
    private long lastExitBackAt = 0L;
    private long homeReqSeq = 0L;
    private long searchReqSeq = 0L;
    private final List<String> cachedRecentSearches = new ArrayList<>();
    private String cachedCustomLiveUrl = "";

    private final List<Models.VodItem> homeItems = new ArrayList<>();
    private final List<Models.VodItem> searchItems = new ArrayList<>();

    private LinearLayout homeSitePill;
    private TextView homeSiteLabel;
    private TextView clockView;
    private TextView statusPill;
    private ImageView topQuickActionBtn;
    private FrameLayout contentHost;
    private View cachedHomeView;
    private final List<Button> tvNavButtons = new ArrayList<>();
    private final List<MobileNavSlot> mobileNavSlots = new ArrayList<>();
    private final List<Button> categoryButtons = new ArrayList<>();
    private final List<String> categoryButtonIds = new ArrayList<>();
    private PosterAdapter homeAdapter;
    private PosterAdapter searchAdapter;
    private GridLayoutManager homeLayoutManager;
    private GridLayoutManager searchLayoutManager;
    private SwipeRefreshLayout homeSwipeRefresh;
    private LinearLayout categoryRow;
    private LinearLayout homeContinueSection;
    private LinearLayout homeContinueRow;
    private LinearLayout filterPill;
    private TextView filterPillLabel;
    private ProgressBar homeProgress;
    private TextView searchStatusText;
    private EditText activeSearchInput;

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

    private static final class MobileNavSlot {
        final int tabTarget;
        final Icons.Name icon;
        final FrameLayout pill;
        final ImageView iconView;
        final TextView labelView;

        MobileNavSlot(int tabTarget, Icons.Name icon, FrameLayout pill, ImageView iconView, TextView labelView) {
            this.tabTarget = tabTarget;
            this.icon = icon;
            this.pill = pill;
            this.iconView = iconView;
            this.labelView = labelView;
        }
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Theme.setupEdgeToEdge(this);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        buildShell();
        setupBackNavigation();
        setupLanPushListener();
        bootstrapCore();
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (activeTab == TAB_LIBRARY) {
            renderActiveTab();
        } else if (activeTab == TAB_HOME) {
            refreshHomeContinueWatching();
        }
    }

    @Override
    public void onConfigurationChanged(@NonNull android.content.res.Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        int span = Theme.responsivePosterSpan(this);
        if (homeLayoutManager != null) homeLayoutManager.setSpanCount(span);
        if (searchLayoutManager != null) searchLayoutManager.setSpanCount(span);
    }

    private void setupBackNavigation() {
        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                if (activeTab != TAB_HOME) {
                    switchTab(TAB_HOME);
                    return;
                }
                if (!activeCategoryId.isEmpty()) {
                    activeCategoryId = "";
                    activeFilters.clear();
                    renderCategoryChips();
                    loadCurrentSiteHome();
                    return;
                }
                long now = System.currentTimeMillis();
                if (now - lastExitBackAt < 2000L) {
                    finish();
                } else {
                    lastExitBackAt = now;
                    Toast.makeText(MainActivity.this, "再按一次返回退出 Dragonfly", Toast.LENGTH_SHORT).show();
                }
            }
        });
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
                    lastSearchQuery = keyword;
                    switchTab(TAB_SEARCH);
                    runSearch(keyword);
                });
            }

            @Override
            public void onPushCloudDrive(CloudDriveStore.Config config) {
                new Thread(() -> {
                    CloudDriveStore.get().save(getApplicationContext(), config);
                    JarLoader.get().clear();
                    Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
                    if (repo != null && !repo.spiderJar.isEmpty()) {
                        JarLoader.get().preload(getApplicationContext(), repo.spiderJar);
                    }
                    handler.post(() -> {
                        Toast.makeText(MainActivity.this, "已收到并同步网盘凭据", Toast.LENGTH_SHORT).show();
                        if (activeTab == TAB_CONFIG) renderActiveTab();
                    });
                }).start();
            }
        });
    }

    private void buildShell() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Theme.BG_CANVAS);

        // Top App Bar (Edge-to-Edge status-bar safe!)
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setBackgroundColor(Theme.BG_SURFACE);
        Theme.applyTopInsetPadding(topBar, BuildConfig.IS_TV ? 24 : 14, 10, BuildConfig.IS_TV ? 24 : 14, 10);

        homeSitePill = Theme.makeIconPill(this, Icons.Name.HOME, "配置数据源", Icons.Name.CHEVRON_DOWN, true, !BuildConfig.IS_TV);
        homeSiteLabel = homeSitePill.findViewWithTag("pill_label");
        homeSitePill.setOnClickListener(v -> showHomeSitePicker());

        if (BuildConfig.IS_TV) {
            LinearLayout.LayoutParams hpLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            homeSiteLabel.setMaxWidth(Theme.dp(this, 220));
            topBar.addView(homeSitePill, hpLp);

            // TV 10-foot Horizontal Nav Row
            String[] labels = new String[]{"首页", "直播", "搜索", "历史", "配置"};
            tvNavButtons.clear();
            for (int i = 0; i < labels.length; i++) {
                final int idx = i;
                Button b = Theme.makeChipButton(this, labels[i], i == 0);
                b.setOnClickListener(v -> handleNavIndex(idx));
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.leftMargin = Theme.dp(this, 8);
                topBar.addView(b, lp);
                tvNavButtons.add(b);
            }

            View spacer = new View(this);
            topBar.addView(spacer, new LinearLayout.LayoutParams(0, 1, 1f));

            statusPill = Theme.makeMuted(this, "", 12f);
            statusPill.setSingleLine(true);
            statusPill.setEllipsize(TextUtils.TruncateAt.END);
            statusPill.setMaxWidth(Theme.dp(this, 240));
            Theme.applyTabularNums(statusPill);
            topBar.addView(statusPill);

            clockView = Theme.makeTitle(this, clockFmt.format(new Date()), 17f);
            Theme.applyTabularNums(clockView);
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.leftMargin = Theme.dp(this, 14);
            topBar.addView(clockView, clp);
            handler.post(clockTick);
        } else {
            // Mobile Top App Bar: Flex-bounded Home Site Pill (never clips chevron at 360dp!) + Subtle Status + Search Shortcut
            FrameLayout pillHolder = new FrameLayout(this);
            pillHolder.addView(homeSitePill, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.START | Gravity.CENTER_VERTICAL));
            LinearLayout.LayoutParams hpLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            hpLp.rightMargin = Theme.dp(this, 8);
            topBar.addView(pillHolder, hpLp);

            statusPill = Theme.makeMuted(this, "", 11.5f);
            statusPill.setSingleLine(true);
            statusPill.setEllipsize(TextUtils.TruncateAt.END);
            statusPill.setMaxWidth(Theme.dp(this, 96));
            Theme.applyTabularNums(statusPill);
            LinearLayout.LayoutParams stLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            stLp.rightMargin = Theme.dp(this, 8);
            topBar.addView(statusPill, stLp);

            topQuickActionBtn = Theme.makeIconButton(this, Icons.Name.SEARCH, Theme.TEXT_PRIMARY, Theme.BG_PILL_SUBTLE, "全站搜索");
            topQuickActionBtn.setOnClickListener(v -> switchTab(TAB_SEARCH));
            topBar.addView(topQuickActionBtn, new LinearLayout.LayoutParams(Theme.dp(this, 38), Theme.dp(this, 38)));
        }

        root.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // 1px subtle top divider
        View topHairline = new View(this);
        topHairline.setBackgroundColor(Theme.BORDER_HAIRLINE);
        root.addView(topHairline, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1));

        contentHost = new FrameLayout(this);
        root.addView(contentHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        if (!BuildConfig.IS_TV) {
            View bottomHairline = new View(this);
            bottomHairline.setBackgroundColor(Theme.BORDER_HAIRLINE);
            root.addView(bottomHairline, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1));

            // Sleek Vector-Icon Mobile Bottom Tab Bar (centered max-520dp bar on Android Tablets!)
            FrameLayout bottomHost = new FrameLayout(this);
            bottomHost.setBackgroundColor(Theme.BG_SURFACE);
            Theme.applyBottomInsetPadding(bottomHost, 6, 6, 6, 6, false);

            LinearLayout bottomBar = new LinearLayout(this);
            bottomBar.setOrientation(LinearLayout.HORIZONTAL);

            String[] labels = new String[]{"首页", "直播", "搜索", "历史", "配置"};
            Icons.Name[] icons = new Icons.Name[]{
                    Icons.Name.HOME, Icons.Name.LIVE_TV, Icons.Name.SEARCH, Icons.Name.HISTORY, Icons.Name.SETTINGS
            };
            int[] tabTargets = new int[]{TAB_HOME, -1, TAB_SEARCH, TAB_LIBRARY, TAB_CONFIG};

            mobileNavSlots.clear();
            for (int i = 0; i < labels.length; i++) {
                final int navIdx = i;
                LinearLayout item = new LinearLayout(this);
                item.setOrientation(LinearLayout.VERTICAL);
                item.setGravity(Gravity.CENTER);
                item.setClickable(true);
                item.setFocusable(true);
                item.setMinimumHeight(Theme.dp(this, 50));
                item.setPadding(0, Theme.dp(this, 2), 0, Theme.dp(this, 2));
                Theme.attachPressFeedback(item, 0.93f);

                FrameLayout iconPill = new FrameLayout(this);
                ImageView iv = new ImageView(this);
                iv.setScaleType(ImageView.ScaleType.CENTER);
                iconPill.addView(iv, new FrameLayout.LayoutParams(
                        Theme.dp(this, 20), Theme.dp(this, 20), Gravity.CENTER));
                item.addView(iconPill, new LinearLayout.LayoutParams(Theme.dp(this, 52), Theme.dp(this, 28)));

                TextView lbl = new TextView(this);
                lbl.setText(labels[i]);
                lbl.setTextSize(10.5f);
                lbl.setSingleLine(true);
                lbl.setIncludeFontPadding(false);
                LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                llp.topMargin = Theme.dp(this, 3);
                item.addView(lbl, llp);

                item.setOnClickListener(v -> handleNavIndex(navIdx));
                bottomBar.addView(item, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                mobileNavSlots.add(new MobileNavSlot(tabTargets[i], icons[i], iconPill, iv, lbl));
            }
            int barW = Theme.isTablet(this)
                    ? Math.min(getResources().getDisplayMetrics().widthPixels, Theme.dp(this, 520))
                    : ViewGroup.LayoutParams.MATCH_PARENT;
            bottomHost.addView(bottomBar, new FrameLayout.LayoutParams(
                    barW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL));
            root.addView(bottomHost, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            updateNavHighlight();
        }

        setContentView(root);
        renderActiveTab();
        if (BuildConfig.IS_TV && homeSitePill != null) {
            homeSitePill.requestFocus();
        }
    }

    private void handleNavIndex(int idx) {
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
    }

    private void updateNavHighlight() {
        int navIdx = (activeTab == TAB_HOME) ? 0 : (activeTab == TAB_SEARCH ? 2 : (activeTab == TAB_LIBRARY ? 3 : 4));
        for (int i = 0; i < tvNavButtons.size(); i++) {
            Theme.styleChip(this, tvNavButtons.get(i), i == navIdx);
        }
        for (MobileNavSlot slot : mobileNavSlots) {
            boolean active = (slot.tabTarget == activeTab);
            int color = active ? Theme.ACCENT_AMBER : Theme.TEXT_MUTED;
            slot.iconView.setImageDrawable(Icons.of(this, slot.icon, 20f, color));
            slot.labelView.setTextColor(color);
            slot.labelView.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
            slot.pill.setBackground(active
                    ? Theme.roundedRect(Theme.BG_PILL_ACTIVE, 0, 0f, 14f, this)
                    : null);
        }
        if (topQuickActionBtn != null) {
            topQuickActionBtn.setVisibility(activeTab == TAB_SEARCH ? View.GONE : View.VISIBLE);
        }
    }

    private void bootstrapCore() {
        statusPill.setText("初始化中");
        HybridSpiderService.get().bootstrap(this, new HybridSpiderService.ResultCallback<Models.ActiveRepo>() {
            @Override
            public void onSuccess(Models.ActiveRepo repo) {
                loadLocalPrefsAsync();
                onRepoStateUpdated(true);
            }

            @Override
            public void onError(String message) {
                statusPill.setText("初始化异常");
                Toast.makeText(MainActivity.this, "初始化失败: " + message, Toast.LENGTH_LONG).show();
            }
        });
    }

    private void loadLocalPrefsAsync() {
        new Thread(() -> {
            List<String> rec = loadRecentSearchesSync();
            String live = "";
            boolean bridgeOn = false;
            String bridgePin = "";
            try {
                String raw = CoreBridge.getKvSync("custom_live_url");
                if (raw != null) live = raw.trim();
                String bEn = CoreBridge.getKvSync("lan_bridge_enabled");
                bridgeOn = "1".equals(bEn) || "true".equalsIgnoreCase(bEn);
                String bPin = CoreBridge.getKvSync("lan_bridge_pin");
                if (bPin != null) bridgePin = bPin.trim();
            } catch (Throwable ignored) {
            }
            LocalProxyServer.setLanBridgeConfig(bridgeOn, bridgePin);
            final String finalLive = live;
            handler.post(() -> {
                cachedRecentSearches.clear();
                cachedRecentSearches.addAll(rec);
                cachedCustomLiveUrl = finalLive;
            });
        }).start();
    }

    private void onRepoStateUpdated(boolean loadHome) {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        cachedHomeView = null;
        if (repo == null) {
            currentSite = null;
            categories = new ArrayList<>();
            homeItems.clear();
            homeSiteLabel.setText("未配置源 · 点此导入");
            statusPill.setText("");
            renderActiveTab();
            return;
        }
        statusPill.setText(repo.sites.size() + " 站");
        Models.SiteItem home = HybridSpiderService.get().resolveHomeSite();
        if (home != null) {
            currentSite = home;
            homeSiteLabel.setText(home.name);
            if (loadHome) {
                loadCurrentSiteHome();
            }
        } else {
            currentSite = null;
            homeSiteLabel.setText(repo.name + "（纯直播）");
            renderActiveTab();
        }
    }

    private void switchTab(int tab) {
        activeTab = tab;
        updateNavHighlight();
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
    // Tab 1: Home (Category Strip + Multi-Filter + SwipeRefresh + 2:3 Poster Wall)
    // -------------------------------------------------------------------------

    private void renderHomeTab() {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null) {
            contentHost.addView(buildEmptyState(
                    Icons.Name.FILM,
                    "欢迎使用 Dragonfly",
                    "原生支持饭太硬 / 王二小 / 肥猫 / OK猫 等 TVBox JAR 接口与 M3U 直播源，内置 ExoPlayer 硬解与网页嗅探。",
                    "导入配置源",
                    () -> switchTab(TAB_CONFIG)
            ));
            return;
        }

        if (currentSite == null && !repo.lives.isEmpty()) {
            contentHost.addView(buildEmptyState(
                    Icons.Name.LIVE_TV,
                    "当前为纯电视直播配置",
                    "已解析 " + repo.lives.size() + " 组直播源，可直接进入全屏频道播放。",
                    "打开电视直播",
                    () -> LiveActivity.launch(this)
            ));
            return;
        }

        if (cachedHomeView != null) {
            ViewGroup parent = (ViewGroup) cachedHomeView.getParent();
            if (parent != null) parent.removeView(cachedHomeView);
            contentHost.addView(cachedHomeView);
            if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
            updateCategoryChipStylesInPlace();
            return;
        }

        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setClipChildren(false);
        box.setClipToPadding(false);

        // Category Strip + Filter Pill + Refresh Icon
        LinearLayout catBar = new LinearLayout(this);
        catBar.setOrientation(LinearLayout.HORIZONTAL);
        catBar.setGravity(Gravity.CENTER_VERTICAL);
        int hPad = Theme.dp(this, BuildConfig.IS_TV ? 24 : 12);
        catBar.setPadding(hPad, Theme.dp(this, 10), hPad, Theme.dp(this, 6));

        HorizontalScrollView catScroll = new HorizontalScrollView(this);
        catScroll.setHorizontalScrollBarEnabled(false);
        categoryRow = new LinearLayout(this);
        categoryRow.setOrientation(LinearLayout.HORIZONTAL);
        catScroll.addView(categoryRow);
        catBar.addView(catScroll, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        filterPill = Theme.makeIconPill(this, Icons.Name.FILTER, "筛选", null, !activeFilters.isEmpty());
        filterPillLabel = filterPill.findViewWithTag("pill_label");
        filterPill.setOnClickListener(v -> showFilterPicker());
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.leftMargin = Theme.dp(this, 8);
        catBar.addView(filterPill, flp);

        ImageView refreshBtn = Theme.makeIconButton(this, Icons.Name.REFRESH, Theme.TEXT_SECONDARY, Theme.BG_PILL_SUBTLE, "刷新");
        refreshBtn.setOnClickListener(v -> loadCurrentSiteHome());
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(Theme.dp(this, 36), Theme.dp(this, 36));
        rlp.leftMargin = Theme.dp(this, 6);
        catBar.addView(refreshBtn, rlp);

        box.addView(catBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        renderCategoryChips();

        // Infuse-style Mobile Continue Watching strip (auto-hidden when empty or inside a category)
        if (!BuildConfig.IS_TV) {
            homeContinueSection = new LinearLayout(this);
            homeContinueSection.setOrientation(LinearLayout.VERTICAL);
            homeContinueSection.setVisibility(View.GONE);
            homeContinueSection.setPadding(hPad, Theme.dp(this, 2), hPad, Theme.dp(this, 8));

            LinearLayout cwHeader = new LinearLayout(this);
            cwHeader.setOrientation(LinearLayout.HORIZONTAL);
            cwHeader.setGravity(Gravity.CENTER_VERTICAL);
            cwHeader.addView(Theme.makeTitle(this, "继续观看", 14.5f),
                    new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            TextView allBtn = Theme.makeMuted(this, "全部 ›", 12f);
            allBtn.setTextColor(Theme.ACCENT_AMBER_SOFT);
            allBtn.setOnClickListener(v -> switchTab(TAB_LIBRARY));
            cwHeader.addView(allBtn);
            homeContinueSection.addView(cwHeader);

            HorizontalScrollView cwScroll = new HorizontalScrollView(this);
            cwScroll.setHorizontalScrollBarEnabled(false);
            homeContinueRow = new LinearLayout(this);
            homeContinueRow.setOrientation(LinearLayout.HORIZONTAL);
            cwScroll.addView(homeContinueRow);
            LinearLayout.LayoutParams cwsLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            cwsLp.topMargin = Theme.dp(this, 6);
            homeContinueSection.addView(cwScroll, cwsLp);

            box.addView(homeContinueSection, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            refreshHomeContinueWatching();
        } else {
            homeContinueSection = null;
            homeContinueRow = null;
        }

        FrameLayout gridWrap = new FrameLayout(this);
        gridWrap.setClipChildren(false);
        gridWrap.setClipToPadding(false);
        RecyclerView rv = new RecyclerView(this);
        rv.setClipChildren(false);
        rv.setClipToPadding(false);
        int gPad = Theme.dp(this, BuildConfig.IS_TV ? 18 : 8);
        rv.setPadding(gPad, Theme.dp(this, 4), gPad, Theme.dp(this, 20));
        int span = Theme.responsivePosterSpan(this);
        GridLayoutManager glm = new GridLayoutManager(this, span);
        homeLayoutManager = glm;
        rv.setLayoutManager(glm);
        homeAdapter = new PosterAdapter(homeItems, false);
        rv.setAdapter(homeAdapter);
        rv.addOnScrollListener(new RecyclerView.OnScrollListener() {
            @Override
            public void onScrolled(@NonNull RecyclerView recyclerView, int dx, int dy) {
                if (dy > 0 && !loadingMore && hasMorePages && !activeCategoryId.isEmpty()) {
                    int lastVisible = glm.findLastVisibleItemPosition();
                    if (lastVisible >= homeItems.size() - glm.getSpanCount() * 2) {
                        loadMoreCategoryPage();
                    }
                }
            }
        });

        if (!BuildConfig.IS_TV) {
            homeSwipeRefresh = new SwipeRefreshLayout(this);
            homeSwipeRefresh.setColorSchemeColors(Theme.ACCENT_AMBER);
            homeSwipeRefresh.setProgressBackgroundColorSchemeColor(Theme.BG_ELEVATED);
            homeSwipeRefresh.setOnRefreshListener(() -> {
                if (activeCategoryId.isEmpty()) loadCurrentSiteHome();
                else loadCategoryPage(1, false);
            });
            homeSwipeRefresh.addView(rv, new ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            gridWrap.addView(homeSwipeRefresh, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        } else {
            homeSwipeRefresh = null;
            gridWrap.addView(rv, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        }

        homeProgress = new ProgressBar(this);
        homeProgress.setVisibility(View.GONE);
        gridWrap.addView(homeProgress, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        box.addView(gridWrap, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        cachedHomeView = box;
        contentHost.addView(box);
    }

    private View buildEmptyState(Icons.Name icon, String title, String subtitle, String ctaLabel, Runnable onCta) {
        LinearLayout empty = new LinearLayout(this);
        empty.setOrientation(LinearLayout.VERTICAL);
        empty.setGravity(Gravity.CENTER);
        empty.setPadding(Theme.dp(this, 32), Theme.dp(this, 40), Theme.dp(this, 32), Theme.dp(this, 40));

        FrameLayout emblem = new FrameLayout(this);
        emblem.setBackground(Theme.roundedRect(Theme.BG_PILL_ACTIVE, Theme.BORDER_ACTIVE, 1f, 22f, this));
        ImageView iv = new ImageView(this);
        iv.setImageDrawable(Icons.of(this, icon, 30f, Theme.ACCENT_AMBER));
        emblem.addView(iv, new FrameLayout.LayoutParams(Theme.dp(this, 30), Theme.dp(this, 30), Gravity.CENTER));
        empty.addView(emblem, new LinearLayout.LayoutParams(Theme.dp(this, 68), Theme.dp(this, 68)));

        TextView tv = Theme.makeTitle(this, title, 21f);
        tv.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.topMargin = Theme.dp(this, 18);
        empty.addView(tv, tlp);

        TextView sub = Theme.makeMuted(this, subtitle, 13.5f);
        sub.setGravity(Gravity.CENTER);
        sub.setLineSpacing(Theme.dp(this, 3), 1f);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.topMargin = Theme.dp(this, 8);
        slp.bottomMargin = Theme.dp(this, 22);
        empty.addView(sub, slp);

        Button cta = Theme.makePrimaryButton(this, ctaLabel);
        cta.setOnClickListener(v -> onCta.run());
        empty.addView(cta);
        return empty;
    }

    private void renderCategoryChips() {
        if (categoryRow == null) return;
        categoryRow.removeAllViews();
        categoryButtons.clear();
        categoryButtonIds.clear();

        Button recBtn = Theme.makeChipButton(this, "推荐", activeCategoryId.isEmpty());
        recBtn.setOnClickListener(v -> {
            activeCategoryId = "";
            activeFilters.clear();
            updateCategoryChipStylesInPlace();
            loadCurrentSiteHome();
        });
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.rightMargin = Theme.dp(this, 6);
        categoryRow.addView(recBtn, rlp);
        categoryButtons.add(recBtn);
        categoryButtonIds.add("");

        for (Models.CategoryItem c : categories) {
            boolean selected = c.id.equals(activeCategoryId);
            Button cb = Theme.makeChipButton(this, c.name, selected);
            cb.setOnClickListener(v -> {
                activeCategoryId = c.id;
                activeFilters.clear();
                activePage = 1;
                hasMorePages = true;
                updateCategoryChipStylesInPlace();
                loadCategoryPage(1, false);
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = Theme.dp(this, 6);
            categoryRow.addView(cb, lp);
            categoryButtons.add(cb);
            categoryButtonIds.add(c.id);
        }

        updateFilterPillVisual();
    }

    private void updateCategoryChipStylesInPlace() {
        for (int i = 0; i < categoryButtons.size() && i < categoryButtonIds.size(); i++) {
            boolean selected = categoryButtonIds.get(i).equals(activeCategoryId);
            Theme.styleChip(this, categoryButtons.get(i), selected);
        }
        updateFilterPillVisual();
        refreshHomeContinueWatching();
    }

    private void updateFilterPillVisual() {
        if (filterPill != null) {
            List<Models.FilterGroup> fg = findActiveCategoryFilters();
            boolean hasFilters = fg != null && !fg.isEmpty();
            filterPill.setVisibility(hasFilters ? View.VISIBLE : View.GONE);
            boolean active = !activeFilters.isEmpty();
            filterPill.setBackground(Theme.focusableCardBg(this, Theme.BG_PILL_SUBTLE, active, 18f));
            if (filterPillLabel != null) {
                filterPillLabel.setText(active ? ("筛选·" + activeFilters.size()) : "筛选");
                filterPillLabel.setTextColor(active ? Theme.ACCENT_AMBER : Theme.TEXT_PRIMARY);
            }
        }
    }

    private List<Models.FilterGroup> findActiveCategoryFilters() {
        for (Models.CategoryItem c : categories) {
            if (c.id.equals(activeCategoryId)) return c.filters;
        }
        return null;
    }

    private void showFilterPicker() {
        List<Models.FilterGroup> groups = findActiveCategoryFilters();
        if (groups == null || groups.isEmpty()) {
            Toast.makeText(this, "当前分类暂无筛选项", Toast.LENGTH_SHORT).show();
            return;
        }
        LinearLayout wrapper = new LinearLayout(this);
        wrapper.setOrientation(LinearLayout.VERTICAL);

        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setClipChildren(false);
        box.setClipToPadding(false);

        for (Models.FilterGroup fg : groups) {
            box.addView(Theme.makeTitle(this, fg.name, 13.5f));
            HorizontalScrollView hsv = new HorizontalScrollView(this);
            hsv.setHorizontalScrollBarEnabled(false);
            LinearLayout row = new LinearLayout(this);
            row.setOrientation(LinearLayout.HORIZONTAL);
            List<Button> groupBtns = new ArrayList<>();
            String curVal = activeFilters.get(fg.key);
            for (Models.FilterOption opt : fg.values) {
                boolean active = (curVal == null && opt.value.isEmpty()) || opt.value.equals(curVal);
                Button ob = Theme.makeChipButton(this, opt.name, active);
                groupBtns.add(ob);
                ob.setOnClickListener(v -> {
                    if (opt.value.isEmpty()) activeFilters.remove(fg.key);
                    else activeFilters.put(fg.key, opt.value);
                    for (Button b : groupBtns) Theme.styleChip(this, b, b == ob);
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.rightMargin = Theme.dp(this, 6);
                row.addView(ob, lp);
            }
            hsv.addView(row);
            LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            hlp.topMargin = Theme.dp(this, 6);
            hlp.bottomMargin = Theme.dp(this, 14);
            box.addView(hsv, hlp);
        }
        sv.addView(box);
        wrapper.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 300)));

        LinearLayout footer = new LinearLayout(this);
        footer.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.topMargin = Theme.dp(this, 10);

        Button resetBtn = Theme.makeChipButton(this, "重置", false);
        Button applyBtn = Theme.makePrimaryButton(this, "应用筛选");
        footer.addView(resetBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 2f);
        alp.leftMargin = Theme.dp(this, 10);
        footer.addView(applyBtn, alp);
        wrapper.addView(footer, flp);

        if (BuildConfig.IS_TV) {
            AlertDialog dlg = Theme.makeDarkAlert(this)
                    .setTitle("分类多维筛选")
                    .setView(wrapper)
                    .create();
            resetBtn.setOnClickListener(v -> {
                dlg.dismiss();
                activeFilters.clear();
                activePage = 1;
                hasMorePages = true;
                renderCategoryChips();
                loadCategoryPage(1, false);
            });
            applyBtn.setOnClickListener(v -> {
                dlg.dismiss();
                activePage = 1;
                hasMorePages = true;
                renderCategoryChips();
                loadCategoryPage(1, false);
            });
            dlg.show();
        } else {
            BottomSheetDialog sheet = Theme.makeDarkSheet(this, "分类多维筛选", wrapper);
            resetBtn.setOnClickListener(v -> {
                sheet.dismiss();
                activeFilters.clear();
                activePage = 1;
                hasMorePages = true;
                renderCategoryChips();
                loadCategoryPage(1, false);
            });
            applyBtn.setOnClickListener(v -> {
                sheet.dismiss();
                activePage = 1;
                hasMorePages = true;
                renderCategoryChips();
                loadCategoryPage(1, false);
            });
            sheet.show();
        }
    }

    private void refreshHomeContinueWatching() {
        if (BuildConfig.IS_TV || homeContinueSection == null || homeContinueRow == null) return;
        if (!activeCategoryId.isEmpty()) {
            homeContinueSection.setVisibility(View.GONE);
            return;
        }
        CoreBridge.listHistory(8, 0, (ok, env, err) -> {
            if (isFinishing() || homeContinueSection == null || homeContinueRow == null) return;
            JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
            if (arr == null || arr.length() == 0 || !activeCategoryId.isEmpty()) {
                homeContinueSection.setVisibility(View.GONE);
                return;
            }
            homeContinueRow.removeAllViews();
            for (int i = 0; i < arr.length(); i++) {
                JSONObject h = arr.optJSONObject(i);
                if (h == null) continue;
                String sk = h.optString("site_key", "");
                String vid = h.optString("vod_id", "");
                String title = h.optString("title", "影片");
                String playFlag = h.optString("play_flag", "");
                int epIdx = h.optInt("episode_index", 0);
                String epName = h.optString("episode_name", "");
                long pos = h.optLong("position_ms", 0L);
                long dur = h.optLong("duration_ms", 0L);
                String poster = h.isNull("poster") ? "" : h.optString("poster", "");

                LinearLayout card = new LinearLayout(this);
                card.setOrientation(LinearLayout.VERTICAL);
                card.setClickable(true);
                card.setFocusable(true);
                Theme.attachPressFeedback(card, 0.965f);
                card.setOnClickListener(v ->
                        DetailActivity.launch(this, sk, vid, title, poster, playFlag, epIdx, pos));

                FrameLayout thumbWrap = new FrameLayout(this);
                Theme.clipRounded(thumbWrap, 9f);
                ImageView thumb = new ImageView(this);
                thumb.setScaleType(ImageView.ScaleType.CENTER_CROP);
                ImageHelper.loadPoster(thumb, poster, title);
                thumbWrap.addView(thumb, new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

                View scrim = new View(this);
                scrim.setBackground(Theme.easedScrimBottom());
                thumbWrap.addView(scrim, new FrameLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 36), Gravity.BOTTOM));

                // Progress bar at bottom of landscape resume card
                if (dur > 0) {
                    float ratio = Math.max(0.04f, Math.min(1f, (float) pos / (float) dur));
                    FrameLayout track = new FrameLayout(this);
                    track.setBackgroundColor(0x44FFFFFF);
                    View fill = new View(this);
                    fill.setBackgroundColor(Theme.ACCENT_AMBER);
                    track.addView(fill, new FrameLayout.LayoutParams(
                            Math.round(Theme.dp(this, 146) * ratio), ViewGroup.LayoutParams.MATCH_PARENT));
                    thumbWrap.addView(track, new FrameLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 3), Gravity.BOTTOM));
                }

                card.addView(thumbWrap, new LinearLayout.LayoutParams(Theme.dp(this, 146), Theme.dp(this, 82)));

                TextView tTv = new TextView(this);
                tTv.setText(title);
                tTv.setTextColor(Theme.TEXT_PRIMARY);
                tTv.setTextSize(12f);
                tTv.setTypeface(Typeface.DEFAULT_BOLD);
                tTv.setSingleLine(true);
                tTv.setEllipsize(TextUtils.TruncateAt.END);
                LinearLayout.LayoutParams tLp = new LinearLayout.LayoutParams(
                        Theme.dp(this, 146), ViewGroup.LayoutParams.WRAP_CONTENT);
                tLp.topMargin = Theme.dp(this, 4);
                card.addView(tTv, tLp);

                TextView subTv = Theme.makeMuted(this,
                        (epName.isEmpty() ? "继续" : epName) + " · " + Models.formatDuration(pos), 10.5f);
                subTv.setSingleLine(true);
                subTv.setEllipsize(TextUtils.TruncateAt.END);
                Theme.applyTabularNums(subTv);
                card.addView(subTv, new LinearLayout.LayoutParams(
                        Theme.dp(this, 146), ViewGroup.LayoutParams.WRAP_CONTENT));

                LinearLayout.LayoutParams cLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                cLp.rightMargin = Theme.dp(this, 10);
                homeContinueRow.addView(card, cLp);
            }
            homeContinueSection.setVisibility(View.VISIBLE);
        });
    }

    private void loadCurrentSiteHome() {
        if (currentSite == null) return;
        refreshHomeContinueWatching();
        long seq = ++homeReqSeq;
        activeCategoryId = "";
        activeFilters.clear();
        activePage = 1;
        hasMorePages = true;
        loadingMore = false;
        if (activeTab == TAB_HOME && (cachedHomeView == null || homeProgress == null)) {
            renderActiveTab();
        }
        homeItems.clear();
        if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
        if (homeProgress != null && (homeSwipeRefresh == null || !homeSwipeRefresh.isRefreshing())) {
            homeProgress.setVisibility(View.VISIBLE);
        }
        statusPill.setText("加载中");

        Models.SiteItem targetSite = currentSite;
        HybridSpiderService.get().loadHome(this, targetSite, new HybridSpiderService.ResultCallback<Models.HomeResult>() {
            @Override
            public void onSuccess(Models.HomeResult data) {
                if (isFinishing() || seq != homeReqSeq || currentSite == null || !currentSite.key.equals(targetSite.key)) return;
                if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                if (homeSwipeRefresh != null) homeSwipeRefresh.setRefreshing(false);
                categories = data.categories;
                homeItems.clear();
                homeItems.addAll(data.items);
                statusPill.setText(homeItems.size() + " 部");
                renderCategoryChips();
                if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
            }

            @Override
            public void onError(String message) {
                if (isFinishing() || seq != homeReqSeq) return;
                if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                if (homeSwipeRefresh != null) homeSwipeRefresh.setRefreshing(false);
                homeItems.clear();
                if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
                statusPill.setText("切换首页源");
                Toast.makeText(MainActivity.this, "「" + targetSite.name + "」加载失败，可点击左上角切换首页源", Toast.LENGTH_LONG).show();
            }
        });
    }

    private void loadCategoryPage(int page, boolean append) {
        if (currentSite == null || activeCategoryId.isEmpty()) return;
        final long seq = append ? homeReqSeq : ++homeReqSeq;
        loadingMore = true;
        if (!append) {
            homeItems.clear();
            if (homeAdapter != null) homeAdapter.notifyDataSetChanged();
            if (homeProgress != null && (homeSwipeRefresh == null || !homeSwipeRefresh.isRefreshing())) {
                homeProgress.setVisibility(View.VISIBLE);
            }
        }
        Models.SiteItem targetSite = currentSite;
        String targetCat = activeCategoryId;
        HybridSpiderService.get().loadCategory(this, targetSite, targetCat, page, new HashMap<>(activeFilters),
                new HybridSpiderService.ResultCallback<List<Models.VodItem>>() {
                    @Override
                    public void onSuccess(List<Models.VodItem> data) {
                        if (isFinishing() || seq != homeReqSeq || currentSite == null
                                || !currentSite.key.equals(targetSite.key) || !targetCat.equals(activeCategoryId)) {
                            return;
                        }
                        loadingMore = false;
                        if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                        if (homeSwipeRefresh != null) homeSwipeRefresh.setRefreshing(false);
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
                        int added = homeItems.size() - before;
                        activePage = page;
                        hasMorePages = added > 0;
                        statusPill.setText("P" + page + " · " + homeItems.size() + "部");
                        if (homeAdapter != null) {
                            if (append && added > 0) {
                                homeAdapter.notifyItemRangeInserted(before, added);
                            } else {
                                homeAdapter.notifyDataSetChanged();
                            }
                        }
                    }

                    @Override
                    public void onError(String message) {
                        if (isFinishing() || seq != homeReqSeq) return;
                        loadingMore = false;
                        if (homeProgress != null) homeProgress.setVisibility(View.GONE);
                        if (homeSwipeRefresh != null) homeSwipeRefresh.setRefreshing(false);
                        Toast.makeText(MainActivity.this, "加载分类失败: " + message, Toast.LENGTH_SHORT).show();
                    }
                });
    }

    private void loadMoreCategoryPage() {
        loadCategoryPage(activePage + 1, true);
    }

    /**
     * FongMi Home Site Switcher:
     * Mobile -> sleek drag-to-dismiss Dark BottomSheetDialog
     * TV -> Dark OLED AlertDialog with full D-Pad focus
     */
    private void showHomeSitePicker() {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null || repo.sites.isEmpty()) {
            switchTab(TAB_CONFIG);
            return;
        }

        LinearLayout container = new LinearLayout(this);
        container.setOrientation(LinearLayout.VERTICAL);

        EditText filterEt = Theme.makeInput(this, "搜索站点名称（共 " + repo.sites.size() + " 个站）");
        container.addView(filterEt);

        ScrollView sv = new ScrollView(this);
        LinearLayout listHost = new LinearLayout(this);
        listHost.setOrientation(LinearLayout.VERTICAL);
        sv.addView(listHost);
        LinearLayout.LayoutParams svLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, BuildConfig.IS_TV ? 360 : 380));
        svLp.topMargin = Theme.dp(this, 10);
        container.addView(sv, svLp);

        final android.app.Dialog dialog;
        if (BuildConfig.IS_TV) {
            container.setPadding(Theme.dp(this, 16), Theme.dp(this, 10), Theme.dp(this, 16), Theme.dp(this, 10));
            dialog = Theme.makeDarkAlert(this)
                    .setTitle("切换首页数据源（自动记住）")
                    .setView(container)
                    .setNegativeButton("取消", null)
                    .create();
        } else {
            dialog = Theme.makeDarkSheet(this, "切换首页数据源", container);
        }

        Runnable populate = () -> {
            listHost.removeAllViews();
            String q = filterEt.getText().toString().trim().toLowerCase(Locale.ROOT);
            for (Models.SiteItem s : repo.sites) {
                if (!q.isEmpty() && !s.name.toLowerCase(Locale.ROOT).contains(q)
                        && !s.key.toLowerCase(Locale.ROOT).contains(q)) {
                    continue;
                }
                boolean isCurrent = currentSite != null && currentSite.key.equals(s.key);
                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setFocusable(true);
                row.setClickable(true);
                row.setBackground(Theme.focusableCardBg(this, Theme.BG_ELEVATED, isCurrent, 12f));
                row.setPadding(Theme.dp(this, 14), Theme.dp(this, 11), Theme.dp(this, 12), Theme.dp(this, 11));
                Theme.attachPressFeedback(row, 0.98f);

                TextView nameTv = new TextView(this);
                nameTv.setText(s.name);
                nameTv.setTextColor(isCurrent ? Theme.ACCENT_AMBER : Theme.TEXT_PRIMARY);
                nameTv.setTextSize(14f);
                nameTv.setTypeface(isCurrent ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                nameTv.setSingleLine(true);
                nameTv.setEllipsize(TextUtils.TruncateAt.END);
                row.addView(nameTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

                TextView protoTv = new TextView(this);
                protoTv.setText(s.protocolBadge());
                protoTv.setTextColor(Theme.TEXT_MUTED);
                protoTv.setTextSize(10.5f);
                protoTv.setBackground(Theme.roundedRect(Theme.BG_PILL_SUBTLE, 0, 0f, 6f, this));
                protoTv.setPadding(Theme.dp(this, 7), Theme.dp(this, 2), Theme.dp(this, 7), Theme.dp(this, 2));
                LinearLayout.LayoutParams pLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                pLp.leftMargin = Theme.dp(this, 8);
                row.addView(protoTv, pLp);

                if (isCurrent) {
                    ImageView check = new ImageView(this);
                    check.setImageDrawable(Icons.of(this, Icons.Name.CHECK, 16f, Theme.ACCENT_AMBER));
                    LinearLayout.LayoutParams cLp = new LinearLayout.LayoutParams(Theme.dp(this, 16), Theme.dp(this, 16));
                    cLp.leftMargin = Theme.dp(this, 8);
                    row.addView(check, cLp);
                }

                row.setOnClickListener(v -> {
                    dialog.dismiss();
                    currentSite = s;
                    HybridSpiderService.get().setHomeSite(s);
                    homeSiteLabel.setText(s.name);
                    Toast.makeText(this, "已设为首页源：" + s.name, Toast.LENGTH_SHORT).show();
                    if (activeTab != TAB_HOME) switchTab(TAB_HOME);
                    loadCurrentSiteHome();
                });

                LinearLayout.LayoutParams rLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rLp.bottomMargin = Theme.dp(this, 6);
                listHost.addView(row, rLp);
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
    // Tab 2: Unified Pill Search Bar + Recent Search Chips + Clean Poster Wall
    // -------------------------------------------------------------------------

    private void renderSearchTab() {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setClipChildren(false);
        box.setClipToPadding(false);
        int hPad = Theme.dp(this, BuildConfig.IS_TV ? 24 : 12);

        // Sleek Unified Search Pill
        LinearLayout searchWrap = new LinearLayout(this);
        searchWrap.setOrientation(LinearLayout.HORIZONTAL);
        searchWrap.setGravity(Gravity.CENTER_VERTICAL);
        searchWrap.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_SUBTLE, 0.8f, 24f, this));
        searchWrap.setPadding(Theme.dp(this, 14), Theme.dp(this, 4), Theme.dp(this, 5), Theme.dp(this, 4));
        searchWrap.setMinimumHeight(Theme.dp(this, 46));

        ImageView searchIcon = new ImageView(this);
        searchIcon.setImageDrawable(Icons.of(this, Icons.Name.SEARCH, 18f, Theme.TEXT_MUTED));
        LinearLayout.LayoutParams siLp = new LinearLayout.LayoutParams(Theme.dp(this, 18), Theme.dp(this, 18));
        siLp.rightMargin = Theme.dp(this, 8);
        searchWrap.addView(searchIcon, siLp);

        EditText kwEt = new EditText(this);
        activeSearchInput = kwEt;
        kwEt.setHint("搜索全站片名、演员...");
        kwEt.setHintTextColor(Theme.TEXT_MUTED);
        kwEt.setTextColor(Theme.TEXT_PRIMARY);
        kwEt.setTextSize(15f);
        kwEt.setSingleLine(true);
        kwEt.setBackground(null);
        kwEt.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        kwEt.setPadding(0, Theme.dp(this, 8), Theme.dp(this, 6), Theme.dp(this, 8));
        if (!lastSearchQuery.isEmpty()) {
            kwEt.setText(lastSearchQuery);
            kwEt.setSelection(lastSearchQuery.length());
        }
        searchWrap.addView(kwEt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        ImageView clearBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_MUTED, 0x00000000, "清空");
        clearBtn.setVisibility(lastSearchQuery.isEmpty() ? View.GONE : View.VISIBLE);
        clearBtn.setOnClickListener(v -> {
            kwEt.setText("");
            lastSearchQuery = "";
            clearBtn.setVisibility(View.GONE);
        });
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 32), Theme.dp(this, 32));
        clp.rightMargin = Theme.dp(this, 4);
        searchWrap.addView(clearBtn, clp);

        Button goBtn = Theme.makePrimaryButton(this, "搜索");
        goBtn.setTextSize(13.5f);
        goBtn.setMinHeight(Theme.dp(this, 36));
        goBtn.setMinimumHeight(Theme.dp(this, 36));
        goBtn.setPadding(Theme.dp(this, 16), Theme.dp(this, 6), Theme.dp(this, 16), Theme.dp(this, 6));
        goBtn.setOnClickListener(v -> {
            hideKeyboard(kwEt);
            runSearch(kwEt.getText().toString().trim());
        });
        searchWrap.addView(goBtn);

        kwEt.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                clearBtn.setVisibility(s.length() > 0 ? View.VISIBLE : View.GONE);
            }
            @Override public void afterTextChanged(Editable s) {}
        });
        kwEt.setOnEditorActionListener((v, actionId, event) -> {
            if (actionId == EditorInfo.IME_ACTION_SEARCH) {
                hideKeyboard(kwEt);
                runSearch(kwEt.getText().toString().trim());
                return true;
            }
            return false;
        });

        LinearLayout.LayoutParams swLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        swLp.setMargins(hPad, Theme.dp(this, 12), hPad, Theme.dp(this, 6));
        box.addView(searchWrap, swLp);

        // Recent Search Chips (cached off main thread + Clear history button)
        if (!cachedRecentSearches.isEmpty()) {
            HorizontalScrollView recScroll = new HorizontalScrollView(this);
            recScroll.setHorizontalScrollBarEnabled(false);
            LinearLayout recRow = new LinearLayout(this);
            recRow.setOrientation(LinearLayout.HORIZONTAL);
            recRow.setPadding(hPad, Theme.dp(this, 2), hPad, Theme.dp(this, 4));
            for (String kw : cachedRecentSearches) {
                Button rb = Theme.makeChipButton(this, kw, false);
                rb.setTextSize(12f);
                rb.setMinHeight(Theme.dp(this, 30));
                rb.setPadding(Theme.dp(this, 11), Theme.dp(this, 4), Theme.dp(this, 11), Theme.dp(this, 4));
                rb.setOnClickListener(v -> {
                    kwEt.setText(kw);
                    kwEt.setSelection(kw.length());
                    hideKeyboard(kwEt);
                    runSearch(kw);
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.rightMargin = Theme.dp(this, 6);
                recRow.addView(rb, lp);
            }
            Button clearRecBtn = Theme.makeChipButton(this, "清空", false);
            clearRecBtn.setTextSize(11.5f);
            clearRecBtn.setTextColor(Theme.ACCENT_RED);
            clearRecBtn.setMinHeight(Theme.dp(this, 30));
            clearRecBtn.setPadding(Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4));
            clearRecBtn.setOnClickListener(v -> {
                cachedRecentSearches.clear();
                new Thread(() -> CoreBridge.setKvSync("android_recent_searches", "")).start();
                renderActiveTab();
            });
            recRow.addView(clearRecBtn);
            recScroll.addView(recRow);
            box.addView(recScroll);
        }

        // Compact Status Line (tabular numerals)
        searchStatusText = Theme.makeMuted(this,
                searchItems.isEmpty() ? "全站并发检索当前仓库所有可用站点" : ("共找到 " + searchItems.size() + " 条结果"),
                12f);
        Theme.applyTabularNums(searchStatusText);
        LinearLayout.LayoutParams stLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        stLp.setMargins(hPad + Theme.dp(this, 2), Theme.dp(this, 4), hPad, Theme.dp(this, 6));
        box.addView(searchStatusText, stLp);

        RecyclerView rv = new RecyclerView(this);
        rv.setClipToPadding(false);
        int gPad = Theme.dp(this, BuildConfig.IS_TV ? 18 : 8);
        rv.setPadding(gPad, Theme.dp(this, 2), gPad, Theme.dp(this, 20));
        searchLayoutManager = new GridLayoutManager(this, Theme.responsivePosterSpan(this));
        rv.setLayoutManager(searchLayoutManager);
        searchAdapter = new PosterAdapter(searchItems, true);
        rv.setAdapter(searchAdapter);
        box.addView(rv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        contentHost.addView(box);
    }

    private void hideKeyboard(View v) {
        try {
            InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (imm != null) imm.hideSoftInputFromWindow(v.getWindowToken(), 0);
        } catch (Throwable ignored) {
        }
    }

    private List<String> loadRecentSearchesSync() {
        List<String> out = new ArrayList<>();
        try {
            String raw = CoreBridge.getKvSync("android_recent_searches");
            if (raw != null && !raw.trim().isEmpty()) {
                for (String p : raw.split("\n")) {
                    String t = p.trim();
                    if (!t.isEmpty() && !out.contains(t)) out.add(t);
                }
            }
        } catch (Throwable ignored) {
        }
        return out;
    }

    private void saveRecentSearch(String kw) {
        if (kw == null || kw.trim().isEmpty()) return;
        String clean = kw.trim();
        cachedRecentSearches.remove(clean);
        cachedRecentSearches.add(0, clean);
        while (cachedRecentSearches.size() > 8) {
            cachedRecentSearches.remove(cachedRecentSearches.size() - 1);
        }
        List<String> snapshot = new ArrayList<>(cachedRecentSearches);
        new Thread(() -> {
            try {
                StringBuilder sb = new StringBuilder();
                for (int i = 0; i < snapshot.size(); i++) {
                    if (i > 0) sb.append('\n');
                    sb.append(snapshot.get(i));
                }
                CoreBridge.setKvSync("android_recent_searches", sb.toString());
            } catch (Throwable ignored) {
            }
        }).start();
    }

    private void runSearch(String keyword) {
        if (keyword == null || keyword.trim().isEmpty()) {
            Toast.makeText(this, "请先输入搜索关键词", Toast.LENGTH_SHORT).show();
            return;
        }
        final long seq = ++searchReqSeq;
        lastSearchQuery = keyword.trim();
        saveRecentSearch(lastSearchQuery);
        if (activeSearchInput != null && !lastSearchQuery.equals(activeSearchInput.getText().toString())) {
            activeSearchInput.setText(lastSearchQuery);
        }
        searchItems.clear();
        if (searchAdapter != null) searchAdapter.notifyDataSetChanged();
        if (searchStatusText != null) searchStatusText.setText("正在全站搜索「" + lastSearchQuery + "」...");

        HybridSpiderService.get().searchAllSites(this, lastSearchQuery, null, false, new HybridSpiderService.SearchStreamCallback() {
            @Override
            public void onBatch(List<Models.VodItem> newItems, int doneSites, int totalSites) {
                if (isFinishing() || seq != searchReqSeq) return;
                int start = searchItems.size();
                searchItems.addAll(newItems);
                if (searchAdapter != null) searchAdapter.notifyItemRangeInserted(start, newItems.size());
                if (searchStatusText != null) {
                    searchStatusText.setText("搜索中 " + doneSites + "/" + totalSites + " 站 · 已找到 " + searchItems.size() + " 条");
                }
            }

            @Override
            public void onComplete(int totalItems, int doneSites, int totalSites) {
                if (isFinishing() || seq != searchReqSeq) return;
                if (searchStatusText != null) {
                    if (searchItems.isEmpty()) {
                        searchStatusText.setText("未找到「" + lastSearchQuery + "」相关结果，可尝试简化片名或更换订阅仓");
                    } else {
                        searchStatusText.setText("搜索完成 · 共 " + searchItems.size() + " 条（" + totalSites + " 站）");
                    }
                }
            }
        });
    }

    // -------------------------------------------------------------------------
    // Tab 3: Watch History & Favorites (Structured Poster Rows)
    // -------------------------------------------------------------------------

    private void renderLibraryTab() {
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setClipChildren(false);
        box.setClipToPadding(false);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 24 : 14);
        box.setPadding(pad, Theme.dp(this, 14), pad, Theme.dp(this, 28));

        LinearLayout histHeader = new LinearLayout(this);
        histHeader.setOrientation(LinearLayout.HORIZONTAL);
        histHeader.setGravity(Gravity.CENTER_VERTICAL);
        histHeader.addView(Theme.makeTitle(this, "观看历史", 17f),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        Button clearHistBtn = Theme.makeChipButton(this, "清空历史", false);
        clearHistBtn.setTextSize(11.5f);
        clearHistBtn.setTextColor(Theme.ACCENT_RED);
        clearHistBtn.setMinHeight(Theme.dp(this, 30));
        clearHistBtn.setPadding(Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4));
        clearHistBtn.setOnClickListener(v -> Theme.makeDarkAlert(this)
                .setTitle("清空观看历史")
                .setMessage("确定清空全部观看记录吗？")
                .setPositiveButton("清空", (d, w) -> CoreBridge.clearHistory((ok, env, err) -> {
                    Toast.makeText(this, ok ? "已清空观看历史" : ("清空失败: " + err), Toast.LENGTH_SHORT).show();
                    if (activeTab == TAB_LIBRARY) renderActiveTab();
                }))
                .setNegativeButton("取消", null)
                .show());
        histHeader.addView(clearHistBtn);
        box.addView(histHeader);

        LinearLayout histList = new LinearLayout(this);
        histList.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 10);
        hlp.bottomMargin = Theme.dp(this, 22);
        box.addView(histList, hlp);

        box.addView(Theme.makeTitle(this, "我的收藏", 17f));
        LinearLayout favList = new LinearLayout(this);
        favList.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.topMargin = Theme.dp(this, 10);
        box.addView(favList, flp);

        CoreBridge.listHistory(30, 0, (ok, env, err) -> {
            histList.removeAllViews();
            JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
            if (arr == null || arr.length() == 0) {
                clearHistBtn.setVisibility(View.GONE);
                histList.addView(Theme.makeMuted(this, "暂无观看记录，播放影片后自动同步续播进度。", 13f));
                return;
            }
            clearHistBtn.setVisibility(View.VISIBLE);
            for (int i = 0; i < arr.length(); i++) {
                JSONObject h = arr.optJSONObject(i);
                if (h == null) continue;
                String sk = h.optString("site_key", "");
                String vid = h.optString("vod_id", "");
                String title = h.optString("title", "影片");
                String playFlag = h.optString("play_flag", "");
                int epIdx = h.optInt("episode_index", 0);
                String epName = h.optString("episode_name", "");
                long pos = h.optLong("position_ms", 0L);
                String poster = h.isNull("poster") ? "" : h.optString("poster", "");
                String sub = (epName.isEmpty() ? "继续观看" : epName) + "  ·  " + Models.formatDuration(pos);
                histList.addView(makeMediaRow(title, sub, poster,
                        () -> DetailActivity.launch(this, sk, vid, title, poster, playFlag, epIdx, pos),
                        () -> CoreBridge.deleteHistory(sk, vid, (dok, denv, derr) -> {
                            Toast.makeText(this, dok ? "已删除记录" : ("删除失败: " + derr), Toast.LENGTH_SHORT).show();
                            if (activeTab == TAB_LIBRARY) renderActiveTab();
                        })));
            }
        });

        CoreBridge.listFavorites(30, 0, (ok, env, err) -> {
            favList.removeAllViews();
            JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
            if (arr == null || arr.length() == 0) {
                favList.addView(Theme.makeMuted(this, "暂无收藏影片，可在详情页点击收藏按钮添加。", 13f));
                return;
            }
            for (int i = 0; i < arr.length(); i++) {
                JSONObject f = arr.optJSONObject(i);
                if (f == null) continue;
                String sk = f.optString("site_key", "");
                String vid = f.optString("vod_id", "");
                String title = f.optString("title", "收藏");
                String poster = f.isNull("poster") ? "" : f.optString("poster", "");
                String remarks = f.optString("remarks", "已收藏");
                favList.addView(makeMediaRow(title, remarks.isEmpty() ? "已收藏" : remarks, poster,
                        () -> DetailActivity.launch(this, sk, vid, title, poster, 0L),
                        () -> {
                            try {
                                JSONObject payload = new JSONObject();
                                payload.put("id", sk + "::" + vid);
                                payload.put("site_key", sk);
                                payload.put("vod_id", vid);
                                payload.put("title", title);
                                payload.put("created_at", System.currentTimeMillis() / 1000L);
                                CoreBridge.toggleFavorite(payload.toString(), (tok, tenv, terr) -> {
                                    Toast.makeText(this, tok ? "已移除收藏" : ("操作失败: " + terr), Toast.LENGTH_SHORT).show();
                                    if (activeTab == TAB_LIBRARY) renderActiveTab();
                                });
                            } catch (Throwable ignored) {
                            }
                        }));
            }
        });

        sv.addView(box);
        contentHost.addView(sv);
    }

    private View makeMediaRow(String title, String subtitle, String poster, Runnable onClick, Runnable onDelete) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setFocusable(true);
        row.setClickable(true);
        row.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, false, 12f));
        row.setPadding(Theme.dp(this, 10), Theme.dp(this, 8), Theme.dp(this, 10), Theme.dp(this, 8));
        Theme.attachPressFeedback(row, 0.98f);
        row.setOnClickListener(v -> onClick.run());

        ImageView thumb = new ImageView(this);
        thumb.setScaleType(ImageView.ScaleType.CENTER_CROP);
        Theme.clipRounded(thumb, 7f);
        ImageHelper.loadPoster(thumb, poster, title);
        LinearLayout.LayoutParams tLp = new LinearLayout.LayoutParams(Theme.dp(this, 42), Theme.dp(this, 58));
        tLp.rightMargin = Theme.dp(this, 12);
        row.addView(thumb, tLp);

        LinearLayout col = new LinearLayout(this);
        col.setOrientation(LinearLayout.VERTICAL);
        TextView t = Theme.makeTitle(this, title, 14.5f);
        t.setSingleLine(true);
        t.setEllipsize(TextUtils.TruncateAt.END);
        TextView s = Theme.makeMuted(this, subtitle, 12f);
        s.setSingleLine(true);
        s.setEllipsize(TextUtils.TruncateAt.END);
        Theme.applyTabularNums(s);
        LinearLayout.LayoutParams sLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        sLp.topMargin = Theme.dp(this, 3);
        col.addView(t);
        col.addView(s, sLp);
        row.addView(col, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        ImageView playIv = new ImageView(this);
        playIv.setImageDrawable(Icons.of(this, Icons.Name.PLAY, 16f, Theme.ACCENT_AMBER));
        LinearLayout.LayoutParams pLp = new LinearLayout.LayoutParams(Theme.dp(this, 16), Theme.dp(this, 16));
        pLp.rightMargin = Theme.dp(this, 8);
        row.addView(playIv, pLp);

        if (onDelete != null) {
            ImageView delIv = Theme.makeIconButton(this, Icons.Name.TRASH, Theme.TEXT_MUTED, Theme.BG_PILL_SUBTLE, "删除");
            delIv.setOnClickListener(v -> onDelete.run());
            row.addView(delIv, new LinearLayout.LayoutParams(Theme.dp(this, 32), Theme.dp(this, 32)));
        }

        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.bottomMargin = Theme.dp(this, 8);
        row.setLayoutParams(lp);
        return row;
    }

    // -------------------------------------------------------------------------
    // Tab 4: Config Center (Grouped OLED Cards)
    // -------------------------------------------------------------------------

    private void renderConfigTab() {
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setClipChildren(false);
        box.setClipToPadding(false);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 24 : 14);
        box.setPadding(pad, Theme.dp(this, 14), pad, Theme.dp(this, 28));

        // Section 1: Import Card
        LinearLayout importCard = makeSectionCard("导入点播接口", "支持饭太硬 / 王二小 / 肥猫 / OK猫 等 TVBox JAR 接口、多仓及 M3U 地址");
        EditText nameEt = Theme.makeInput(this, "自定义名称（选填，例如：饭太硬）");
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        nlp.topMargin = Theme.dp(this, 12);
        importCard.addView(nameEt, nlp);

        EditText urlEt = Theme.makeInput(this, "粘贴配置地址（http:// 或 https://）");
        LinearLayout.LayoutParams ulp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ulp.topMargin = Theme.dp(this, 8);
        importCard.addView(urlEt, ulp);

        Button importBtn = Theme.makePrimaryButton(this, "导入并立即启用");
        importBtn.setOnClickListener(v -> {
            String u = urlEt.getText().toString().trim();
            String n = nameEt.getText().toString().trim();
            if (u.isEmpty()) {
                Toast.makeText(this, "请输入配置地址", Toast.LENGTH_SHORT).show();
                return;
            }
            hideKeyboard(urlEt);
            importRepo(u, n);
        });
        LinearLayout.LayoutParams ibLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ibLp.topMargin = Theme.dp(this, 10);
        importCard.addView(importBtn, ibLp);
        box.addView(importCard);

        // Section 1.5: Cloud-Drive Pre-Configuration (Quark / UC / Ali / 115 / Baidu / TianYi / 123 / Bili)
        CloudDriveStore.Config cloudCfg = CloudDriveStore.get().getCached();
        int cloudCount = cloudCfg.configuredCount();
        LinearLayout cloudCard = makeSectionCard(
                "网盘账号预配置（夸克 / UC / 阿里 / 115 等）",
                cloudCount > 0
                        ? ("已提前配置 " + cloudCount + " 项凭据，自动同步给玩偶/聚剧等网盘爬虫与 /file/tokenm.json")
                        : "提前填入夸克、UC、阿里云盘、115 等 Cookie/Token，看 4K 网盘源免反复扫码");

        HorizontalScrollView chipScroll = new HorizontalScrollView(this);
        chipScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout statusRow = new LinearLayout(this);
        statusRow.setOrientation(LinearLayout.HORIZONTAL);
        addCloudBadge(statusRow, "夸克", !cloudCfg.quarkCookie.isEmpty());
        addCloudBadge(statusRow, "UC", !cloudCfg.ucCookie.isEmpty());
        addCloudBadge(statusRow, "阿里", !cloudCfg.aliToken.isEmpty() || !cloudCfg.aliOpenToken.isEmpty());
        addCloudBadge(statusRow, "115", !cloudCfg.cookie115.isEmpty());
        addCloudBadge(statusRow, "百度", !cloudCfg.baiduCookie.isEmpty());
        addCloudBadge(statusRow, "天翼", !cloudCfg.tianyiCookie.isEmpty());
        addCloudBadge(statusRow, "123", !cloudCfg.cookie123.isEmpty());
        addCloudBadge(statusRow, "B站", !cloudCfg.biliCookie.isEmpty());
        chipScroll.addView(statusRow);
        LinearLayout.LayoutParams srLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        srLp.topMargin = Theme.dp(this, 10);
        cloudCard.addView(chipScroll, srLp);

        Button editCloudBtn = Theme.makeChipButton(this, cloudCount > 0 ? "管理 / 修改网盘 Cookie" : "立即配置夸克 / UC 等网盘", true);
        editCloudBtn.setOnClickListener(v -> showCloudDriveEditor());
        LinearLayout.LayoutParams ecLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ecLp.topMargin = Theme.dp(this, 10);
        cloudCard.addView(editCloudBtn, ecLp);

        LinearLayout.LayoutParams ccLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ccLp.topMargin = Theme.dp(this, 14);
        box.addView(cloudCard, ccLp);

        // Section 2: Saved Repos
        List<Models.RepoRecordItem> repos = HybridSpiderService.get().getSavedRepos();
        Models.ActiveRepo active = HybridSpiderService.get().getActiveRepo();
        TextView savedHdr = Theme.makeTitle(this, "已保存配置（" + repos.size() + "）", 15.5f);
        LinearLayout.LayoutParams shLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        shLp.topMargin = Theme.dp(this, 20);
        shLp.bottomMargin = Theme.dp(this, 8);
        box.addView(savedHdr, shLp);

        if (repos.isEmpty()) {
            box.addView(Theme.makeMuted(this, "暂无已保存配置，请在上方粘贴接口地址导入。", 13f));
        } else {
            for (Models.RepoRecordItem r : repos) {
                boolean isCurrent = active != null && r.id.equals(active.id);
                LinearLayout row = new LinearLayout(this);
                row.setOrientation(LinearLayout.VERTICAL);
                row.setBackground(Theme.roundedRect(
                        Theme.BG_SURFACE,
                        isCurrent ? Theme.BORDER_ACTIVE : Theme.BORDER_HAIRLINE,
                        isCurrent ? 1f : 0.75f,
                        14f,
                        this));
                row.setPadding(Theme.dp(this, 14), Theme.dp(this, 12), Theme.dp(this, 14), Theme.dp(this, 12));

                LinearLayout topRow = new LinearLayout(this);
                topRow.setOrientation(LinearLayout.HORIZONTAL);
                topRow.setGravity(Gravity.CENTER_VERTICAL);
                TextView rt = Theme.makeTitle(this, r.name, 15f);
                rt.setSingleLine(true);
                rt.setEllipsize(TextUtils.TruncateAt.END);
                topRow.addView(rt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                if (isCurrent) {
                    TextView pill = new TextView(this);
                    pill.setText("使用中");
                    pill.setTextColor(Theme.ACCENT_AMBER);
                    pill.setTextSize(10.5f);
                    pill.setTypeface(Typeface.DEFAULT_BOLD);
                    pill.setBackground(Theme.roundedRect(Theme.BG_PILL_ACTIVE, Theme.BORDER_ACTIVE, 0.6f, 10f, this));
                    pill.setPadding(Theme.dp(this, 8), Theme.dp(this, 2), Theme.dp(this, 8), Theme.dp(this, 2));
                    topRow.addView(pill);
                }
                row.addView(topRow);

                TextView ru = Theme.makeMuted(this, r.url, 11.5f);
                ru.setSingleLine(true);
                ru.setEllipsize(TextUtils.TruncateAt.MIDDLE);
                LinearLayout.LayoutParams ruLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                ruLp.topMargin = Theme.dp(this, 3);
                row.addView(ru, ruLp);

                HorizontalScrollView actScroll = new HorizontalScrollView(this);
                actScroll.setHorizontalScrollBarEnabled(false);
                LinearLayout btnBar = new LinearLayout(this);
                btnBar.setOrientation(LinearLayout.HORIZONTAL);

                if (!isCurrent) {
                    Button useBtn = Theme.makeChipButton(this, "启用", true);
                    useBtn.setOnClickListener(v -> activateSavedRepo(r.id, r.name));
                    addSmallMargin(btnBar, useBtn);
                }
                Button renameBtn = Theme.makeChipButton(this, "改名", false);
                renameBtn.setOnClickListener(v -> showRenameDialog(r));
                addSmallMargin(btnBar, renameBtn);

                Button refreshBtn = Theme.makeChipButton(this, "刷新", false);
                refreshBtn.setOnClickListener(v -> importRepo(r.url, r.name, false, true));
                addSmallMargin(btnBar, refreshBtn);

                Button delBtn = Theme.makeChipButton(this, "删除", false);
                delBtn.setTextColor(Theme.ACCENT_RED);
                delBtn.setOnClickListener(v -> deleteSavedRepo(r));
                addSmallMargin(btnBar, delBtn);

                actScroll.addView(btnBar);
                LinearLayout.LayoutParams bbLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                bbLp.topMargin = Theme.dp(this, 10);
                row.addView(actScroll, bbLp);

                LinearLayout.LayoutParams itemLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                itemLp.bottomMargin = Theme.dp(this, 8);
                box.addView(row, itemLp);
            }
        }

        // Section 3: Standalone Live IPTV
        LinearLayout liveCard = makeSectionCard("独立直播源", "优先级高于点播仓内置直播，留空则恢复使用仓库内置源");
        LinearLayout liveRow = new LinearLayout(this);
        liveRow.setOrientation(LinearLayout.HORIZONTAL);
        liveRow.setGravity(Gravity.CENTER_VERTICAL);
        EditText liveEt = Theme.makeInput(this, "M3U / TXT 直播源地址");
        if (!cachedCustomLiveUrl.isEmpty()) liveEt.setText(cachedCustomLiveUrl);
        Button saveLiveBtn = Theme.makeChipButton(this, "保存", true);
        saveLiveBtn.setOnClickListener(v -> {
            String u = extractFirstUrl(liveEt.getText().toString().trim());
            cachedCustomLiveUrl = u;
            new Thread(() -> CoreBridge.setKvSync("custom_live_url", u)).start();
            hideKeyboard(liveEt);
            Toast.makeText(this, u.isEmpty() ? "已恢复使用仓库内置直播源" : "已保存独立直播源", Toast.LENGTH_SHORT).show();
        });
        LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        llp.rightMargin = Theme.dp(this, 8);
        liveRow.addView(liveEt, llp);
        liveRow.addView(saveLiveBtn);
        LinearLayout.LayoutParams lrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lrLp.topMargin = Theme.dp(this, 10);
        liveCard.addView(liveRow, lrLp);
        LinearLayout.LayoutParams lcLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lcLp.topMargin = Theme.dp(this, 14);
        box.addView(liveCard, lcLp);

        // Section 4: Android LAN T4 Spider Bridge (for Mac / Windows / iOS Dragonfly clients)
        boolean bridgeOn = LocalProxyServer.isLanBridgeEnabled();
        String bridgeUrl = LocalProxyServer.getLanBaseUrl(this);
        LinearLayout bridgeCard = makeSectionCard(
                "局域网安卓爬虫桥（供 Mac / Win / iOS 调用）",
                bridgeOn
                        ? ("运行中 · 同局域网桌面/iOS 端填入下方地址即可运行本机全部 JAR 爬虫")
                        : "开启后，同一 Wi-Fi 下的 Mac / Windows / iOS 版 Dragonfly 可直接调用本机 TVBox JAR 源");

        LinearLayout bAddrRow = new LinearLayout(this);
        bAddrRow.setOrientation(LinearLayout.HORIZONTAL);
        bAddrRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView bUrlTv = new TextView(this);
        bUrlTv.setText(bridgeUrl);
        bUrlTv.setTextColor(bridgeOn ? Theme.ACCENT_GREEN : Theme.TEXT_MUTED);
        bUrlTv.setTextSize(13f);
        bUrlTv.setTypeface(Typeface.MONOSPACE);
        bUrlTv.setSingleLine(true);
        bUrlTv.setEllipsize(TextUtils.TruncateAt.END);
        bAddrRow.addView(bUrlTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        Button copyBridgeBtn = Theme.makeChipButton(this, "复制地址", false);
        copyBridgeBtn.setOnClickListener(v -> {
            try {
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("Dragonfly LAN Bridge", bridgeUrl));
                    Toast.makeText(this, "已复制爬虫桥地址：" + bridgeUrl, Toast.LENGTH_SHORT).show();
                }
            } catch (Throwable ignored) {
            }
        });
        LinearLayout.LayoutParams cbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        cbLp.leftMargin = Theme.dp(this, 8);
        bAddrRow.addView(copyBridgeBtn, cbLp);
        LinearLayout.LayoutParams baLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        baLp.topMargin = Theme.dp(this, 8);
        bridgeCard.addView(bAddrRow, baLp);

        LinearLayout bCtrlRow = new LinearLayout(this);
        bCtrlRow.setOrientation(LinearLayout.HORIZONTAL);
        bCtrlRow.setGravity(Gravity.CENTER_VERTICAL);
        EditText pinEt = Theme.makeInput(this, "安全 PIN 码（可选，推荐 4–6 位）");
        pinEt.setText(LocalProxyServer.getLanBridgePin());
        Button toggleBridgeBtn = Theme.makeChipButton(this, bridgeOn ? "关闭桥接" : "开启桥接", !bridgeOn);
        if (bridgeOn) toggleBridgeBtn.setTextColor(Theme.ACCENT_RED);
        toggleBridgeBtn.setOnClickListener(v -> {
            boolean nextEnabled = !LocalProxyServer.isLanBridgeEnabled();
            String pin = pinEt.getText().toString().trim();
            LocalProxyServer.setLanBridgeConfig(nextEnabled, pin);
            hideKeyboard(pinEt);
            new Thread(() -> {
                CoreBridge.setKvSync("lan_bridge_enabled", nextEnabled ? "1" : "0");
                CoreBridge.setKvSync("lan_bridge_pin", pin);
            }).start();
            Toast.makeText(this, nextEnabled ? "已开启局域网安卓爬虫桥" : "已关闭局域网安卓爬虫桥", Toast.LENGTH_SHORT).show();
            renderActiveTab();
        });
        LinearLayout.LayoutParams pEtLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        pEtLp.rightMargin = Theme.dp(this, 8);
        bCtrlRow.addView(pinEt, pEtLp);
        bCtrlRow.addView(toggleBridgeBtn);
        LinearLayout.LayoutParams bcrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        bcrLp.topMargin = Theme.dp(this, 8);
        bridgeCard.addView(bCtrlRow, bcrLp);

        LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        brLp.topMargin = Theme.dp(this, 14);
        box.addView(bridgeCard, brLp);

        // Section 5: LAN Push & Engine Info
        LinearLayout infoCard = makeSectionCard("局域网推送与内核", "手机或电脑浏览器访问下方地址，可直接推送配置、搜片词及夸克/UC 网盘 Cookie");
        String lanUrl = LocalProxyServer.getLanBaseUrl(this);
        LinearLayout lanRow = new LinearLayout(this);
        lanRow.setOrientation(LinearLayout.HORIZONTAL);
        lanRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView lanTv = new TextView(this);
        lanTv.setText(lanUrl);
        lanTv.setTextColor(Theme.ACCENT_CYAN);
        lanTv.setTextSize(13.5f);
        lanTv.setTypeface(Typeface.MONOSPACE);
        lanTv.setSingleLine(true);
        lanTv.setEllipsize(TextUtils.TruncateAt.END);
        lanRow.addView(lanTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        Button copyLanBtn = Theme.makeChipButton(this, "复制地址", false);
        copyLanBtn.setOnClickListener(v -> {
            try {
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("Dragonfly LAN Push", lanUrl));
                    Toast.makeText(this, "已复制推送地址：" + lanUrl, Toast.LENGTH_SHORT).show();
                }
            } catch (Throwable ignored) {
            }
        });
        LinearLayout.LayoutParams cpyLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        cpyLp.leftMargin = Theme.dp(this, 8);
        lanRow.addView(copyLanBtn, cpyLp);

        LinearLayout.LayoutParams lanLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lanLp.topMargin = Theme.dp(this, 8);
        infoCard.addView(lanRow, lanLp);

        TextView verTv = Theme.makeMuted(this,
                "Dragonfly " + BuildConfig.VERSION_NAME + " · Media3 ExoPlayer 1.5.1 · TVBox JAR · Rust Core",
                11.5f);
        LinearLayout.LayoutParams vLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        vLp.topMargin = Theme.dp(this, 6);
        infoCard.addView(verTv, vLp);

        LinearLayout.LayoutParams icLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        icLp.topMargin = Theme.dp(this, 14);
        box.addView(infoCard, icLp);

        sv.addView(box);
        contentHost.addView(sv);
    }

    private void addCloudBadge(LinearLayout row, String name, boolean configured) {
        TextView tv = new TextView(this);
        tv.setText(configured ? (name + " ✓") : name);
        tv.setTextSize(11.5f);
        tv.setTypeface(configured ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
        tv.setTextColor(configured ? Theme.ACCENT_GREEN : Theme.TEXT_MUTED);
        tv.setBackground(Theme.roundedRect(
                configured ? 0x2234D399 : Theme.BG_PILL_SUBTLE,
                configured ? 0x6634D399 : Theme.BORDER_HAIRLINE,
                0.7f,
                12f,
                this));
        tv.setPadding(Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 6);
        row.addView(tv, lp);
    }

    private void showCloudDriveEditor() {
        CloudDriveStore.Config cur = CloudDriveStore.get().getCached();
        LinearLayout wrapper = new LinearLayout(this);
        wrapper.setOrientation(LinearLayout.VERTICAL);

        if (BuildConfig.IS_TV) {
            LinearLayout tvTip = new LinearLayout(this);
            tvTip.setOrientation(LinearLayout.VERTICAL);
            tvTip.setBackground(Theme.roundedRect(Theme.BG_PILL_ACTIVE, Theme.BORDER_ACTIVE, 0.8f, 12f, this));
            tvTip.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 12), Theme.dp(this, 10));
            TextView tipTitle = Theme.makeTitle(this, "电视端推荐用手机推送网盘 Cookie（免遥控器输入）", 13.5f);
            tipTitle.setTextColor(Theme.ACCENT_AMBER);
            tvTip.addView(tipTitle);
            String lanUrl = LocalProxyServer.getLanBaseUrl(this);
            TextView tipSub = Theme.makeMuted(this, "同一 Wi-Fi 下手机浏览器访问：" + lanUrl + " 即可粘贴并一键同步夸克 / UC / 阿里凭据", 12f);
            tipSub.setTextColor(Theme.TEXT_PRIMARY);
            tvTip.addView(tipSub);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.bottomMargin = Theme.dp(this, 10);
            wrapper.addView(tvTip, tlp);
        }

        ScrollView sv = new ScrollView(this);
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);

        EditText quarkEt = addCloudField(form, "夸克网盘 Cookie（最常用，含 __pus / __kp）", cur.quarkCookie);
        EditText ucEt = addCloudField(form, "UC 网盘 Cookie（含 __pus / kps）", cur.ucCookie);
        EditText aliEt = addCloudField(form, "阿里云盘 32位 Refresh Token", cur.aliToken);
        EditText aliOpenEt = addCloudField(form, "阿里云盘 Open Token（280位，选填）", cur.aliOpenToken);
        EditText c115Et = addCloudField(form, "115 网盘 Cookie（UID / CID / SEID）", cur.cookie115);
        EditText baiduEt = addCloudField(form, "百度网盘 Cookie（BDUSS）", cur.baiduCookie);
        EditText tianyiEt = addCloudField(form, "天翼云盘 Cookie", cur.tianyiCookie);
        EditText c123Et = addCloudField(form, "123 云盘 Cookie / Token", cur.cookie123);
        EditText biliEt = addCloudField(form, "哔哩哔哩 Cookie（解锁高画质）", cur.biliCookie);

        sv.addView(form);
        wrapper.addView(sv, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, BuildConfig.IS_TV ? 280 : 340)));

        LinearLayout footer = new LinearLayout(this);
        footer.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.topMargin = Theme.dp(this, 10);

        Button clearBtn = Theme.makeChipButton(this, "清空全部", false);
        clearBtn.setTextColor(Theme.ACCENT_RED);
        Button saveBtn = Theme.makePrimaryButton(this, "保存并同步到爬虫");
        footer.addView(clearBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 2f);
        slp.leftMargin = Theme.dp(this, 10);
        footer.addView(saveBtn, slp);
        wrapper.addView(footer, flp);

        final android.app.Dialog dialog;
        if (BuildConfig.IS_TV) {
            wrapper.setPadding(Theme.dp(this, 16), Theme.dp(this, 10), Theme.dp(this, 16), Theme.dp(this, 10));
            dialog = Theme.makeDarkAlert(this)
                    .setTitle("网盘账号预配置")
                    .setView(wrapper)
                    .create();
        } else {
            dialog = Theme.makeDarkSheet(this, "网盘账号预配置", wrapper);
        }

        clearBtn.setOnClickListener(v -> {
            quarkEt.setText("");
            ucEt.setText("");
            aliEt.setText("");
            aliOpenEt.setText("");
            c115Et.setText("");
            baiduEt.setText("");
            tianyiEt.setText("");
            c123Et.setText("");
            biliEt.setText("");
        });

        saveBtn.setOnClickListener(v -> {
            CloudDriveStore.Config next = new CloudDriveStore.Config();
            next.quarkCookie = quarkEt.getText().toString().trim();
            next.ucCookie = ucEt.getText().toString().trim();
            next.aliToken = aliEt.getText().toString().trim();
            next.aliOpenToken = aliOpenEt.getText().toString().trim();
            next.cookie115 = c115Et.getText().toString().trim();
            next.baiduCookie = baiduEt.getText().toString().trim();
            next.tianyiCookie = tianyiEt.getText().toString().trim();
            next.cookie123 = c123Et.getText().toString().trim();
            next.biliCookie = biliEt.getText().toString().trim();
            dialog.dismiss();
            new Thread(() -> {
                CloudDriveStore.get().save(getApplicationContext(), next);
                JarLoader.get().clear();
                Models.ActiveRepo active = HybridSpiderService.get().getActiveRepo();
                if (active != null && !active.spiderJar.isEmpty()) {
                    JarLoader.get().preload(getApplicationContext(), active.spiderJar);
                }
                handler.post(() -> {
                    Toast.makeText(this, "已保存 " + next.configuredCount() + " 项网盘凭据并热同步到爬虫", Toast.LENGTH_SHORT).show();
                    if (activeTab == TAB_CONFIG) renderActiveTab();
                });
            }).start();
        });

        dialog.show();
    }

    private EditText addCloudField(LinearLayout parent, String label, String initialValue) {
        TextView lbl = Theme.makeMuted(this, label, 12f);
        lbl.setTextColor(Theme.TEXT_SECONDARY);
        LinearLayout.LayoutParams lLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lLp.topMargin = Theme.dp(this, 8);
        parent.addView(lbl, lLp);

        EditText et = Theme.makeInput(this, "粘贴 " + label.split("（")[0]);
        et.setSingleLine(false);
        et.setMaxLines(3);
        et.setText(initialValue != null ? initialValue : "");
        LinearLayout.LayoutParams eLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        eLp.topMargin = Theme.dp(this, 4);
        parent.addView(et, eLp);
        return et;
    }

    private LinearLayout makeSectionCard(String title, String subtitle) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(Theme.roundedRect(Theme.BG_SURFACE, Theme.BORDER_HAIRLINE, 0.75f, 14f, this));
        card.setPadding(Theme.dp(this, 14), Theme.dp(this, 14), Theme.dp(this, 14), Theme.dp(this, 14));
        card.addView(Theme.makeTitle(this, title, 15.5f));
        TextView sub = Theme.makeMuted(this, subtitle, 12f);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.topMargin = Theme.dp(this, 3);
        card.addView(sub, slp);
        return card;
    }

    private void addSmallMargin(LinearLayout row, View child) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 8);
        row.addView(child, lp);
    }

    private static String extractFirstUrl(String raw) {
        if (raw == null) return "";
        String trimmed = raw.trim();
        if (trimmed.isEmpty()) return "";
        java.util.regex.Matcher m = java.util.regex.Pattern.compile("https?://[^\\s\"'<>，。；]+").matcher(trimmed);
        if (m.find()) return m.group();
        return trimmed;
    }

    private void importRepo(String url, String customName) {
        importRepo(url, customName, true, false);
    }

    private void importRepo(String rawUrl, String customName, boolean switchToHome, boolean forceJarRefresh) {
        String url = extractFirstUrl(rawUrl);
        statusPill.setText("导入中");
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
            Toast.makeText(this, switchToHome ? "配置导入成功，正在加载首页..." : "配置已刷新，正在同步最新插件...", Toast.LENGTH_SHORT).show();
            new Thread(() -> {
                try {
                    HybridSpiderService.get().refreshStateSync(getApplicationContext());
                    if (forceJarRefresh) {
                        Models.ActiveRepo active = HybridSpiderService.get().getActiveRepo();
                        if (active != null && !active.spiderJar.isEmpty()) {
                            try {
                                JarLoader.get().getLoader(getApplicationContext(), active.spiderJar, true);
                            } catch (Throwable ignored) {
                            }
                        }
                    }
                    handler.post(() -> {
                        if (switchToHome) {
                            switchTab(TAB_HOME);
                            onRepoStateUpdated(true);
                        } else {
                            onRepoStateUpdated(false);
                            if (activeTab == TAB_CONFIG) renderActiveTab();
                        }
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
        Theme.makeDarkAlert(this)
                .setTitle("选择要激活的子仓")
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
        FrameLayout wrap = new FrameLayout(this);
        wrap.setPadding(Theme.dp(this, 18), Theme.dp(this, 10), Theme.dp(this, 18), Theme.dp(this, 4));
        EditText et = Theme.makeInput(this, "输入新的配置名称");
        et.setText(repo.name);
        wrap.addView(et);
        Theme.makeDarkAlert(this)
                .setTitle("重命名配置")
                .setView(wrap)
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
        Theme.makeDarkAlert(this)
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
    // True 2:3 Aspect-Ratio Borderless Cinema Poster Adapter
    // -------------------------------------------------------------------------

    private static final class AspectPosterLayout extends FrameLayout {
        AspectPosterLayout(Context ctx) {
            super(ctx);
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int w = MeasureSpec.getSize(widthMeasureSpec);
            int h = Math.round(w * 1.44f);
            super.onMeasure(
                    MeasureSpec.makeMeasureSpec(w, MeasureSpec.EXACTLY),
                    MeasureSpec.makeMeasureSpec(h, MeasureSpec.EXACTLY)
            );
        }
    }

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
            final View bottomScrim;
            final TextView badgeBottom;
            final TextView title;

            VH(LinearLayout itemRoot, ImageView cover, TextView badgeTop, View bottomScrim, TextView badgeBottom, TextView title) {
                super(itemRoot);
                this.cover = cover;
                this.badgeTop = badgeTop;
                this.bottomScrim = bottomScrim;
                this.badgeBottom = badgeBottom;
                this.title = title;
            }
        }

        @NonNull
        @Override
        public VH onCreateViewHolder(@NonNull ViewGroup parent, int viewType) {
            Context ctx = parent.getContext();
            LinearLayout card = new LinearLayout(ctx);
            card.setOrientation(LinearLayout.VERTICAL);
            card.setFocusable(true);
            card.setClickable(true);
            RecyclerView.LayoutParams clp = new RecyclerView.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            int hm = Theme.dp(ctx, BuildConfig.IS_TV ? 7 : 5);
            int vm = Theme.dp(ctx, BuildConfig.IS_TV ? 8 : 6);
            clp.setMargins(hm, vm, hm, vm);
            card.setLayoutParams(clp);
            if (BuildConfig.IS_TV) {
                Theme.applyFocusScale(card, 1.045f);
            } else {
                Theme.attachPressFeedback(card, 0.965f);
            }

            // True 2:3 clipped rounded poster frame
            AspectPosterLayout imgFrame = new AspectPosterLayout(ctx);
            Theme.clipRounded(imgFrame, 10f);

            ImageView cover = new ImageView(ctx);
            cover.setScaleType(ImageView.ScaleType.CENTER_CROP);
            imgFrame.addView(cover, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            // Smooth eased bottom gradient scrim (zero harsh black box!)
            View bottomScrim = new View(ctx);
            bottomScrim.setBackground(Theme.easedScrimBottom());
            imgFrame.addView(bottomScrim, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(ctx, 44), Gravity.BOTTOM));

            // Compact single-line dark frosted site badge (never wraps into 2 lines over faces!)
            TextView badgeTop = new TextView(ctx);
            badgeTop.setTextSize(9.5f);
            badgeTop.setTextColor(Theme.TEXT_PRIMARY);
            badgeTop.setTypeface(Typeface.DEFAULT_BOLD);
            badgeTop.setSingleLine(true);
            badgeTop.setEllipsize(TextUtils.TruncateAt.END);
            badgeTop.setIncludeFontPadding(false);
            badgeTop.setBackground(Theme.roundedRect(0xC40A0D14, 0x30FFFFFF, 0.6f, 6f, ctx));
            badgeTop.setPadding(Theme.dp(ctx, 6), Theme.dp(ctx, 3), Theme.dp(ctx, 6), Theme.dp(ctx, 3));
            FrameLayout.LayoutParams btLp = new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.START);
            int bm = Theme.dp(ctx, 6);
            btLp.setMargins(bm, bm, bm, 0);
            imgFrame.addView(badgeTop, btLp);

            // Crisp single-line remark / rating over eased scrim
            TextView badgeBottom = new TextView(ctx);
            badgeBottom.setTextSize(10f);
            badgeBottom.setTextColor(Theme.TEXT_PRIMARY);
            badgeBottom.setTypeface(Typeface.DEFAULT_BOLD);
            badgeBottom.setSingleLine(true);
            badgeBottom.setEllipsize(TextUtils.TruncateAt.END);
            badgeBottom.setIncludeFontPadding(false);
            Theme.applyTabularNums(badgeBottom);
            badgeBottom.setPadding(Theme.dp(ctx, 7), Theme.dp(ctx, 4), Theme.dp(ctx, 7), Theme.dp(ctx, 5));
            imgFrame.addView(badgeBottom, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

            // Subtle hairline / TV D-Pad focus ring overlay
            View ringOverlay = new View(ctx);
            ringOverlay.setDuplicateParentStateEnabled(true);
            ringOverlay.setBackground(Theme.posterFocusOverlay(ctx, 10f));
            imgFrame.addView(ringOverlay, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            card.addView(imgFrame, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            TextView title = new TextView(ctx);
            title.setTextColor(Theme.TEXT_PRIMARY);
            title.setTextSize(BuildConfig.IS_TV ? 13.5f : 12.5f);
            title.setMaxLines(2);
            title.setMinLines(2);
            title.setEllipsize(TextUtils.TruncateAt.END);
            title.setLineSpacing(Theme.dp(ctx, 1.5f), 1f);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.topMargin = Theme.dp(ctx, 6);
            tlp.leftMargin = Theme.dp(ctx, 1);
            tlp.rightMargin = Theme.dp(ctx, 1);
            card.addView(title, tlp);

            return new VH(card, cover, badgeTop, bottomScrim, badgeBottom, title);
        }

        @Override
        public void onBindViewHolder(@NonNull VH holder, int position) {
            Models.VodItem item = data.get(position);
            holder.title.setText(item.title);
            ImageHelper.loadPoster(holder.cover, item.poster, item.title);
            if (showSiteBadge && !item.siteName.isEmpty()) {
                holder.badgeTop.setText(Theme.cleanCompactSiteLabel(item.siteName));
                holder.badgeTop.setVisibility(View.VISIBLE);
            } else {
                holder.badgeTop.setVisibility(View.GONE);
            }
            if (!item.remarks.isEmpty()) {
                holder.badgeBottom.setText(item.remarks);
                boolean looksLikeScore = item.remarks.matches("^\\d(\\.\\d)?$");
                holder.badgeBottom.setTextColor(looksLikeScore ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
                holder.badgeBottom.setVisibility(View.VISIBLE);
                holder.bottomScrim.setVisibility(View.VISIBLE);
            } else {
                holder.badgeBottom.setVisibility(View.GONE);
                holder.bottomScrim.setVisibility(View.GONE);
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
