package dev.dragonfly.android.ui;

import android.Manifest;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentValues;
import android.content.Context;
import android.content.DialogInterface;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.provider.MediaStore;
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
import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.annotation.NonNull;
import androidx.appcompat.app.AppCompatActivity;
import androidx.core.content.ContextCompat;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.recyclerview.widget.GridLayoutManager;
import androidx.recyclerview.widget.LinearLayoutManager;
import androidx.recyclerview.widget.RecyclerView;
import androidx.swiperefreshlayout.widget.SwipeRefreshLayout;

import com.google.android.material.bottomsheet.BottomSheetDialog;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.OutputStream;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Date;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

import okhttp3.Call;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.AppUpdater;
import dev.dragonfly.android.core.CloudDriveStore;
import dev.dragonfly.android.core.CloudQrLogin;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.JarLoader;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.player.ExoPlayerHolder;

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
    private String cachedCustomLiveName = "";
    private String cachedCustomLiveUrl = "";
    private EditText settingsCustomLiveEtRef;
    private boolean settingsCustomLiveDirty = false;
    private boolean suppressingCustomLiveWatcher = false;

    private final List<Models.VodItem> homeItems = new ArrayList<>();
    private final List<Models.VodItem> searchItems = new ArrayList<>();

    private LinearLayout homeSitePill;
    private TextView homeSiteLabel;
    private TextView clockView;
    private TextView statusPill;
    private Button bootstrapRetryBtn;
    private ImageView topQuickActionBtn;
    private FrameLayout contentHost;
    private View cachedHomeView;
    private View cachedSearchView;
    private LinearLayout searchRecentRowRef;
    private HorizontalScrollView searchRecentScrollRef;
    private ProgressBar searchProgress;
    private FrameLayout bottomHostRef;
    private View bottomHairlineRef;
    private LinearLayout bottomBarRef;
    private int librarySegment = 0; // 0 = 观看历史, 1 = 我的收藏
    private LinearLayout libraryHistListRef;
    private LinearLayout libraryFavListRef;
    private Button libraryClearHistBtnRef;
    private final List<Button> tvNavButtons = new ArrayList<>();
    private final List<MobileNavSlot> mobileNavSlots = new ArrayList<>();
    private final List<Button> categoryButtons = new ArrayList<>();
    private final List<String> categoryButtonIds = new ArrayList<>();
    private PosterAdapter homeAdapter;
    private PosterAdapter searchAdapter;
    private GridLayoutManager homeLayoutManager;
    private GridLayoutManager searchLayoutManager;
    private final ExecutorService qrExecutor = Executors.newCachedThreadPool();
    private final ExecutorService updateExecutor = Executors.newSingleThreadExecutor();
    private final ExecutorService updatePrefsExecutor = Executors.newSingleThreadExecutor();
    private boolean bootstrapFailed = false;
    private final AtomicReference<Future<?>> activeQrFuture = new AtomicReference<>(null);
    private final AtomicReference<Call> activeQrCall = new AtomicReference<>(null);
    private final AtomicInteger qrSessionGen = new AtomicInteger(0);
    private final AtomicInteger updateDialogGen = new AtomicInteger(0);
    private final AtomicInteger updateCheckSeq = new AtomicInteger(0);
    private final AtomicInteger updatePrefsSeq = new AtomicInteger(0);
    private final AtomicInteger customLiveSeq = new AtomicInteger(0);
    private final AtomicInteger lanBridgeSeq = new AtomicInteger(0);
    private final AtomicBoolean activityDestroyed = new AtomicBoolean(false);
    private final Object qrCommitLock = new Object();
    private AlertDialog activeQrDialog;
    private AlertDialog activeUpdateDialog;
    private AppUpdater.UpdateCheckInfo activeUpdateDialogInfo;
    private Runnable activeQrLayoutUpdater;
    // R2-01 + R2-02: Single shared update download controller across Settings inline card & Details dialog
    // (eliminates duplicate jobs, preserves Settings scroll/focus/inputs via in-place widget patching,
    //  and enforces one single OS installer handoff decision).
    private final AtomicInteger sharedUpdateGen = new AtomicInteger(0);
    private Runnable sharedUpdatePollRunnable;
    private volatile long sharedUpdateTaskId = 0L;
    private volatile boolean sharedUpdateTaskTerminal = true;
    private boolean sharedUpdateCancelling = false;
    private boolean sharedUpdatePendingCancel = false;
    private boolean sharedUpdateAutoInstalled = false;
    private AppUpdater.UpdateProgressInfo sharedUpdateProgress;
    private AppUpdater.UpdateCheckInfo sharedUpdateTargetInfo;
    private Runnable activeDialogProgressObserver;
    // Stable in-place view refs inside Settings update & LAN bridge cards (never rebuilds Settings ScrollView!)
    private LinearLayout settingsUpdateCardHostRef;
    private TextView settingsLanSubtitleRef;
    private TextView settingsLanUrlTvRef;
    private EditText settingsLanPinEtRef;
    private Button settingsLanRevealPinBtnRef;
    private Button settingsLanSavePinBtnRef;
    private Button settingsLanClearPinBtnRef;
    private Button settingsLanToggleBtnRef;
    private Button settingsLanRetryBtnRef;
    private boolean settingsLanCommitInFlight = false;
    private boolean lanBridgeLoadFailed = false;
    private boolean settingsLanPinExternalConflict = false;
    private Button settingsLiveAutoPlayBtnRef;
    private boolean settingsLanPinDirty = false;
    /** R6-HIG-06: PIN version observed when user started editing draft (distinguishes real external PIN changes from self KEEP toggle). */
    private long settingsLanPinDraftBaseVersion = 0L;
    private boolean settingsLanSelfPinCommitPending = false;
    private boolean suppressingLanPinWatcher = false;
    private boolean initialLocalPrefsLoaded = false;
    private RouteSelectorHolder inlineRouteSelectorRef;
    private LinearLayout inlineProgCardRef;
    private TextView inlineRouteBadgeRef;
    private TextView inlineSpeedTvRef;
    private ProgressBar inlineProgBarRef;
    private TextView inlineMetricsTvRef;
    private TextView inlineLogTvRef;
    private Button inlineTaskActionBtnRef;
    private Button inlineStartDownloadBtnRef;
    private AppUpdater.UpdatePrefs cachedUpdatePrefs = AppUpdater.UpdatePrefs.defaults();
    private AppUpdater.UpdateCheckInfo cachedUpdateCheck;
    private String lastUpdateCheckError;
    private boolean initialUpdatePrefsLoaded = false;
    private boolean updateCheckInFlight = false;
    private boolean autoUpdateCheckAttempted = false;
    private boolean autoUpdateBannerDismissed = false;
    private File pendingInstallApkFile;
    private static final String STATE_PENDING_INSTALL_APK = "state_pending_install_apk";
    private static final String UPDATE_PREFS_STORE = "dragonfly_update_runtime";
    private static final String KEY_PENDING_INSTALL_APK = "dragonfly_update_pending_apk";
    private ActivityResultLauncher<Intent> installPermissionLauncher;
    private LinearLayout updateBannerRef;
    private TextView updateBannerTextRef;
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
        final View container;
        final int tabTarget;
        final Icons.Name icon;
        final FrameLayout pill;
        final ImageView iconView;
        final TextView labelView;

        MobileNavSlot(View container, int tabTarget, Icons.Name icon, FrameLayout pill, ImageView iconView, TextView labelView) {
            this.container = container;
            this.tabTarget = tabTarget;
            this.icon = icon;
            this.pill = pill;
            this.iconView = iconView;
            this.labelView = labelView;
        }
    }

    // HIG-30 / HIG-31: Library pagination & cached items preserved on error
    private int historyPageLimit = 30;
    private int favoritesPageLimit = 30;
    private final List<JSONObject> cachedHistoryItems = new ArrayList<>();
    private final List<JSONObject> cachedFavoriteItems = new ArrayList<>();
    private boolean libraryLoadingHistory = false;
    private boolean libraryLoadingFavorites = false;
    private String libraryHistoryError = null;
    private String libraryFavoritesError = null;
    private boolean settingsLanPinRevealed = false;
    private final Runnable remaskSettingsPinTask = () -> {
        settingsLanPinRevealed = false;
        if (settingsLanPinEtRef != null) {
            settingsLanPinEtRef.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                    | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
            settingsLanPinEtRef.setTypeface(Typeface.DEFAULT);
            if (!settingsLanPinDirty) {
                suppressingLanPinWatcher = true;
                settingsLanPinEtRef.setText("");
                suppressingLanPinWatcher = false;
            }
        }
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        installPermissionLauncher = registerForActivityResult(
                new ActivityResultContracts.StartActivityForResult(),
                result -> {
                    File pending = loadValidatedPendingInstallApk(null);
                    clearPendingInstallApk();
                    if (pending == null || activityDestroyed.get()) return;
                    if (!AppUpdater.needsUnknownSourcesPermission(this)) {
                        launchApkInstaller(pending);
                    } else {
                        Toast.makeText(this, "尚未授予「安装未知应用」权限，请开启后重试安装", Toast.LENGTH_LONG).show();
                    }
                });
        Theme.setupEdgeToEdge(this);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        buildShell();
        setupBackNavigation();
        setupLanPushListener();
        bootstrapCore();
        resumePendingApkInstallIfReady(savedInstanceState);
    }

    @Override
    protected void onSaveInstanceState(@NonNull Bundle outState) {
        super.onSaveInstanceState(outState);
        if (pendingInstallApkFile != null) {
            outState.putString(STATE_PENDING_INSTALL_APK, pendingInstallApkFile.getAbsolutePath());
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        // R4-01 + R8-01: Always sync unified custom live source AND live autoplay preference in place
        // on return from LiveActivity (protecting unsaved Settings drafts without rebuilding the tab!).
        refreshCustomLiveSourceAsync();
        syncLiveAutoPlayBtnInPlace();
        if (initialLocalPrefsLoaded && activeTab == TAB_CONFIG) {
            syncLanBridgeCardInPlace();
        }
        if (activeTab == TAB_LIBRARY) {
            refreshLibraryListsInPlace();
        } else if (activeTab == TAB_HOME) {
            refreshHomeContinueWatching();
        }
    }

    private void refreshCustomLiveSourceAsync() {
        final int reqSeq = customLiveSeq.incrementAndGet();
        CoreBridge.loadCustomLiveSourceAsync(src -> {
            if (activityDestroyed.get() || src == null || customLiveSeq.get() != reqSeq) return;
            cachedCustomLiveName = src.name;
            cachedCustomLiveUrl = src.url;
            if (activeTab == TAB_CONFIG && settingsCustomLiveEtRef != null && !settingsCustomLiveDirty) {
                String currentText = settingsCustomLiveEtRef.getText().toString();
                if (!currentText.equals(src.url)) {
                    suppressingCustomLiveWatcher = true;
                    settingsCustomLiveEtRef.setText(src.url);
                    suppressingCustomLiveWatcher = false;
                }
            }
        });
    }

    @Override
    public void onConfigurationChanged(@NonNull android.content.res.Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        int span = Theme.responsivePosterSpan(this);
        if (homeLayoutManager != null) homeLayoutManager.setSpanCount(span);
        if (searchLayoutManager != null) searchLayoutManager.setSpanCount(span);
        updateResponsiveChromeMetrics();
        if (activeQrLayoutUpdater != null) {
            activeQrLayoutUpdater.run();
        }
    }

    private void updateResponsiveChromeMetrics() {
        if (BuildConfig.IS_TV) return;
        int screenW = getResources().getDisplayMetrics().widthPixels;
        boolean wide = Theme.isTablet(this) || Theme.screenWidthDp(this) >= 600;
        if (homeSitePill != null) {
            ViewGroup.LayoutParams lp = homeSitePill.getLayoutParams();
            if (lp != null) {
                lp.width = wide ? Math.min(Theme.dp(this, 300), Math.round(screenW * 0.45f)) : ViewGroup.LayoutParams.MATCH_PARENT;
                homeSitePill.setLayoutParams(lp);
            }
        }
        if (bottomBarRef != null) {
            ViewGroup.LayoutParams lp = bottomBarRef.getLayoutParams();
            if (lp != null) {
                lp.width = wide ? Math.min(screenW, Theme.dp(this, 520)) : ViewGroup.LayoutParams.MATCH_PARENT;
                bottomBarRef.setLayoutParams(lp);
            }
        }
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
            public boolean onPushCloudDrive(CloudDriveStore.Config config, boolean replaceAll) {
                // HIG-62: Execute persistence synchronously on the proxy worker thread so the HTTP
                // response accurately reflects save success or failure (never claims success early!).
                boolean saved = CloudDriveStore.get().mergeAndSave(getApplicationContext(), config, replaceAll);
                if (!saved) {
                    handler.post(() -> {
                        if (!activityDestroyed.get()) {
                            Toast.makeText(MainActivity.this, "保存推送网盘凭据失败，请重试", Toast.LENGTH_LONG).show();
                        }
                    });
                    return false;
                }
                JarLoader.get().clear();
                Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
                if (repo != null && !repo.spiderJar.isEmpty()) {
                    JarLoader.get().preload(getApplicationContext(), repo.spiderJar);
                }
                handler.post(() -> {
                    if (activityDestroyed.get()) return;
                    Toast.makeText(MainActivity.this, "已收到并同步网盘凭据", Toast.LENGTH_SHORT).show();
                    if (activeTab == TAB_CONFIG) renderActiveTab();
                });
                return true;
            }
        });
        // R4-HIG-05 + R6-HIG-06: Keep Native Settings LAN bridge card in sync whenever state commits:
        // only flag external PIN conflict when `pinVersion` actually changed externally (never when
        // Native toggled `enabled` with KEEP, and never on our own PIN commit!).
        LocalProxyServer.setLanBridgeStateListener(nextState -> handler.post(() -> {
            if (activityDestroyed.get()) return;
            lanBridgeLoadFailed = false;
            boolean pinChangedSinceDraft = nextState != null
                    && nextState.pinVersion != settingsLanPinDraftBaseVersion;
            if (!settingsLanPinDirty) {
                if (nextState != null) {
                    settingsLanPinDraftBaseVersion = nextState.pinVersion;
                }
                if (pinChangedSinceDraft) {
                    handler.removeCallbacks(remaskSettingsPinTask);
                    remaskSettingsPinTask.run();
                    if (settingsLanRevealPinBtnRef != null) {
                        settingsLanRevealPinBtnRef.setText("显示");
                    }
                }
            } else if (pinChangedSinceDraft && !settingsLanSelfPinCommitPending) {
                settingsLanPinExternalConflict = true;
            }
            if (initialLocalPrefsLoaded && activeTab == TAB_CONFIG) {
                syncLanBridgeCardInPlace();
            }
        }));
    }

    private void buildShell() {
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Theme.BG_CANVAS);

        // Top App Bar (Edge-to-Edge status-bar safe + HIG-15 5% TV overscan safe!)
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setBackgroundColor(Theme.BG_SURFACE);
        int topPadH = BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 14;
        int topPadV = BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 10;
        Theme.applyTopInsetPadding(topBar, topPadH, topPadV, topPadH, 10);

        homeSitePill = Theme.makeIconPill(this, Icons.Name.HOME, "配置数据源", Icons.Name.CHEVRON_DOWN, true, !BuildConfig.IS_TV);
        homeSiteLabel = homeSitePill.findViewWithTag("pill_label");
        homeSitePill.setOnClickListener(v -> showHomeSitePicker());

        if (BuildConfig.IS_TV) {
            LinearLayout.LayoutParams hpLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            homeSiteLabel.setMaxWidth(Theme.dp(this, 220));
            topBar.addView(homeSitePill, hpLp);

            // TV 10-foot Horizontal Nav Row (HIG-82: "片库" accurately reflects History + Favorites)
            String[] labels = new String[]{"首页", "直播", "搜索", "片库", "配置"};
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

            // R5-HIG-05: Dedicated 48dp focusable Button retry control when bootstrap fails
            bootstrapRetryBtn = Theme.makeChipButton(this, "重试初始化", true);
            bootstrapRetryBtn.setVisibility(View.GONE);
            bootstrapRetryBtn.setOnClickListener(v -> bootstrapCore());
            LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            brLp.leftMargin = Theme.dp(this, 8);
            topBar.addView(bootstrapRetryBtn, brLp);

            clockView = Theme.makeTitle(this, clockFmt.format(new Date()), 17f);
            Theme.applyTabularNums(clockView);
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            clp.leftMargin = Theme.dp(this, 14);
            topBar.addView(clockView, clp);
            handler.post(clockTick);
        } else {
            // Mobile Top App Bar: Bounded Home Site Pill (capped on tablets, never clips chevron at 360dp!)
            FrameLayout pillHolder = new FrameLayout(this);
            boolean wideInit = Theme.isTablet(this) || Theme.screenWidthDp(this) >= 600;
            int pillW = wideInit
                    ? Math.min(Theme.dp(this, 300), Math.round(getResources().getDisplayMetrics().widthPixels * 0.45f))
                    : ViewGroup.LayoutParams.MATCH_PARENT;
            pillHolder.addView(homeSitePill, new FrameLayout.LayoutParams(
                    pillW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.START | Gravity.CENTER_VERTICAL));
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

            // R5-HIG-05: Dedicated 48dp focusable Button retry control when bootstrap fails
            bootstrapRetryBtn = Theme.makeChipButton(this, "重试", true);
            bootstrapRetryBtn.setVisibility(View.GONE);
            bootstrapRetryBtn.setOnClickListener(v -> bootstrapCore());
            LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            brLp.rightMargin = Theme.dp(this, 8);
            topBar.addView(bootstrapRetryBtn, brLp);

            topQuickActionBtn = Theme.makeIconButton(this, Icons.Name.SEARCH, Theme.TEXT_PRIMARY, Theme.BG_PILL_SUBTLE, "全站搜索");
            topQuickActionBtn.setOnClickListener(v -> switchTab(TAB_SEARCH));
            topBar.addView(topQuickActionBtn, new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48)));
        }

        root.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // 1px subtle top divider
        View topHairline = new View(this);
        topHairline.setBackgroundColor(Theme.BORDER_HAIRLINE);
        root.addView(topHairline, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1));

        // Non-intrusive dismissible update banner (shown only when silent auto-check finds a non-skipped release)
        updateBannerRef = new LinearLayout(this);
        updateBannerRef.setOrientation(LinearLayout.HORIZONTAL);
        updateBannerRef.setGravity(Gravity.CENTER_VERTICAL);
        updateBannerRef.setBackgroundColor(0xFF132238);
        int bPadH = Theme.dp(this, BuildConfig.IS_TV ? 24 : 14);
        updateBannerRef.setPadding(bPadH, Theme.dp(this, 6), bPadH, Theme.dp(this, 6));
        updateBannerRef.setVisibility(View.GONE);

        updateBannerTextRef = Theme.makeTitle(this, "", 12.5f);
        updateBannerTextRef.setTextColor(Theme.ACCENT_AMBER_SOFT);
        updateBannerTextRef.setSingleLine(true);
        updateBannerTextRef.setEllipsize(TextUtils.TruncateAt.END);
        updateBannerRef.addView(updateBannerTextRef, new LinearLayout.LayoutParams(
                0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        Button bannerViewBtn = Theme.makeChipButton(this, "查看更新", true);
        bannerViewBtn.setOnClickListener(v -> {
            if (cachedUpdateCheck != null) {
                showUpdateDialog(cachedUpdateCheck);
            }
        });
        LinearLayout.LayoutParams bvLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        bvLp.leftMargin = Theme.dp(this, 8);
        updateBannerRef.addView(bannerViewBtn, bvLp);

        Button bannerDismissBtn = Theme.makeChipButton(this, "稍后", false);
        bannerDismissBtn.setOnClickListener(v -> {
            autoUpdateBannerDismissed = true;
            refreshUpdateBanner();
        });
        LinearLayout.LayoutParams bdLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        bdLp.leftMargin = Theme.dp(this, 6);
        updateBannerRef.addView(bannerDismissBtn, bdLp);
        root.addView(updateBannerRef, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        contentHost = new FrameLayout(this);
        // HIG-35: Consume horizontal display cutouts / system bars + bottom IME inset on middle content!
        if (!BuildConfig.IS_TV) {
            Theme.applyContentInsetsPadding(contentHost, 0, 0, 0, 0, true);
        } else {
            int tvH = Theme.tvSafeHDp(this);
            int tvB = Theme.tvSafeVDp(this);
            contentHost.setPadding(Theme.dp(this, tvH - 24), 0, Theme.dp(this, tvH - 24), Theme.dp(this, tvB));
        }
        root.addView(contentHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        if (!BuildConfig.IS_TV) {
            View bottomHairline = new View(this);
            bottomHairlineRef = bottomHairline;
            bottomHairline.setBackgroundColor(Theme.BORDER_HAIRLINE);
            root.addView(bottomHairline, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1));

            // Sleek Vector-Icon Mobile Bottom Tab Bar (centered max-520dp bar on Tablets, auto-hides when IME is open!)
            FrameLayout bottomHost = new FrameLayout(this);
            bottomHostRef = bottomHost;
            bottomHost.setBackgroundColor(Theme.BG_SURFACE);
            Theme.applyBottomInsetPadding(bottomHost, 6, 6, 6, 6, false);

            LinearLayout bottomBar = new LinearLayout(this);
            bottomBarRef = bottomBar;
            bottomBar.setOrientation(LinearLayout.HORIZONTAL);

            // HIG-82: "片库" covers History + Favorites; "直播" explicitly signals full-screen player entry
            String[] labels = new String[]{"首页", "直播 ↗", "搜索", "片库", "配置"};
            String[] a11yDescs = new String[]{"首页", "打开全屏电视直播", "全站搜索", "片库，观看历史与收藏", "配置与设置"};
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
                item.setContentDescription(a11yDescs[i]);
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
                lbl.setTextSize(11f);
                lbl.setSingleLine(true);
                lbl.setIncludeFontPadding(false);
                LinearLayout.LayoutParams llp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                llp.topMargin = Theme.dp(this, 3);
                item.addView(lbl, llp);

                item.setOnClickListener(v -> handleNavIndex(navIdx));
                bottomBar.addView(item, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
                mobileNavSlots.add(new MobileNavSlot(item, tabTargets[i], icons[i], iconPill, iv, lbl));
            }
            boolean wideBar = Theme.isTablet(this) || Theme.screenWidthDp(this) >= 600;
            int barW = wideBar
                    ? Math.min(getResources().getDisplayMetrics().widthPixels, Theme.dp(this, 520))
                    : ViewGroup.LayoutParams.MATCH_PARENT;
            bottomHost.addView(bottomBar, new FrameLayout.LayoutParams(
                    barW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL));
            root.addView(bottomHost, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            updateNavHighlight();

            // Apple HIG Keyboard Avoidance: hide bottom tab bar whenever the soft keyboard is visible!
            ViewCompat.setOnApplyWindowInsetsListener(root, (v, insets) -> {
                boolean imeVisible = insets.isVisible(WindowInsetsCompat.Type.ime());
                int vis = imeVisible ? View.GONE : View.VISIBLE;
                if (bottomHostRef != null && bottomHostRef.getVisibility() != vis) {
                    bottomHostRef.setVisibility(vis);
                }
                if (bottomHairlineRef != null && bottomHairlineRef.getVisibility() != vis) {
                    bottomHairlineRef.setVisibility(vis);
                }
                return insets;
            });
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
            // HIG-79: Expose selection state to TalkBack / Accessibility services
            slot.container.setSelected(active);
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
        bootstrapFailed = false;
        statusPill.setText("初始化中");
        statusPill.setTextColor(Theme.TEXT_MUTED);
        if (bootstrapRetryBtn != null) {
            bootstrapRetryBtn.setVisibility(View.GONE);
        }
        HybridSpiderService.get().bootstrap(this, new HybridSpiderService.ResultCallback<Models.ActiveRepo>() {
            @Override
            public void onSuccess(Models.ActiveRepo repo) {
                bootstrapFailed = false;
                statusPill.setTextColor(Theme.TEXT_MUTED);
                if (bootstrapRetryBtn != null) {
                    bootstrapRetryBtn.setVisibility(View.GONE);
                }
                loadLocalPrefsAsync();
                onRepoStateUpdated(true);
            }

            @Override
            public void onError(String message) {
                bootstrapFailed = true;
                // HIG-40 + R5-HIG-05: Humanize startup error cleanly, present ONE calm error dialog
                // (no duplicate simultaneous toast), and reveal a 48dp focusable Retry Button if user taps "稍后".
                String friendly = Theme.humanizeError(message, "应用初始化失败，请检查存储空间或网络后重试");
                statusPill.setText("初始化未完成");
                statusPill.setTextColor(Theme.ACCENT_RED);
                if (bootstrapRetryBtn != null) {
                    bootstrapRetryBtn.setVisibility(View.VISIBLE);
                }
                if (!activityDestroyed.get() && !isFinishing()) {
                    Theme.makeDarkAlert(MainActivity.this)
                            .setTitle("初始化未完成")
                            .setMessage(friendly)
                            .setNegativeButton("稍后", (d, w) -> {
                                if (BuildConfig.IS_TV && bootstrapRetryBtn != null) {
                                    bootstrapRetryBtn.requestFocus();
                                }
                            })
                            .setPositiveButton("立即重试", (d, w) -> bootstrapCore())
                            .show();
                }
                // R5-01: Still release initial update prefs gate so Settings Update Check cannot stay permanently disabled
                loadLocalPrefsAsync();
            }
        });
    }

    private void loadLocalPrefsAsync() {
        final int initCustomLiveSeq = customLiveSeq.get();
        new Thread(() -> {
            List<String> rec = loadRecentSearchesSync();
            String liveName = "";
            String live = "";
            boolean bridgeOk = false;
            try {
                // R4-01 + H16: Load from the single unified CustomLiveSource record shared with LiveActivity!
                Models.CustomLiveSource customLive = CoreBridge.loadCustomLiveSourceSync();
                if (customLive != null) {
                    liveName = customLive.name;
                    live = customLive.url;
                }
                // R4-HIG-05 + R5-HIG-03: Load LAN bridge state atomically with error distinction (fail-closed!)
                LocalProxyServer.LanBridgeLoadResult bridgeRes = LocalProxyServer.loadLanBridgeStateResultSync();
                bridgeOk = bridgeRes != null && bridgeRes.ok;
            } catch (Throwable ignored) {
            }
            final int initPrefSeq = updatePrefsSeq.get();
            AppUpdater.UpdatePrefs loadedUpdatePrefs = AppUpdater.UpdatePrefs.defaults();
            try {
                JSONObject prefsEnv = CoreBridge.updateGetPrefsSync();
                if (prefsEnv != null && prefsEnv.optBoolean("ok", false)) {
                    loadedUpdatePrefs = AppUpdater.UpdatePrefs.fromJson(prefsEnv.optJSONObject("data"));
                }
            } catch (Throwable ignored) {
            }
            final String finalLiveName = liveName;
            final String finalLive = live;
            final boolean finalBridgeOk = bridgeOk;
            final AppUpdater.UpdatePrefs finalUpdatePrefs = loadedUpdatePrefs;
            handler.post(() -> {
                if (activityDestroyed.get()) return;
                cachedRecentSearches.clear();
                cachedRecentSearches.addAll(rec);
                if (customLiveSeq.get() == initCustomLiveSeq) {
                    cachedCustomLiveName = finalLiveName;
                    cachedCustomLiveUrl = finalLive;
                    if (activeTab == TAB_CONFIG && settingsCustomLiveEtRef != null && !settingsCustomLiveDirty) {
                        String currentText = settingsCustomLiveEtRef.getText().toString();
                        if (!currentText.equals(finalLive)) {
                            suppressingCustomLiveWatcher = true;
                            settingsCustomLiveEtRef.setText(finalLive);
                            suppressingCustomLiveWatcher = false;
                        }
                    }
                }
                if (updatePrefsSeq.get() == initPrefSeq) {
                    cachedUpdatePrefs = finalUpdatePrefs;
                }
                lanBridgeLoadFailed = !finalBridgeOk;
                initialLocalPrefsLoaded = true;
                initialUpdatePrefsLoaded = true;
                if (activeTab == TAB_CONFIG) {
                    syncLanBridgeCardInPlace();
                    refreshUpdateCardInPlace();
                }
                if (!autoUpdateCheckAttempted
                        && AppUpdater.shouldRunAutoCheck(cachedUpdatePrefs, System.currentTimeMillis() / 1000L)) {
                    autoUpdateCheckAttempted = true;
                    handler.postDelayed(this::runSilentAutoUpdateCheck, 2500L);
                }
            });
        }).start();
    }

    private void retryLoadLanBridgeState() {
        if (settingsLanCommitInFlight) return;
        settingsLanCommitInFlight = true;
        syncLanBridgeCardInPlace();
        new Thread(() -> {
            LocalProxyServer.LanBridgeLoadResult res = LocalProxyServer.loadLanBridgeStateResultSync();
            final boolean ok = res != null && res.ok;
            handler.post(() -> {
                if (activityDestroyed.get()) return;
                settingsLanCommitInFlight = false;
                lanBridgeLoadFailed = !ok;
                if (!ok) {
                    Toast.makeText(this, "读取局域网桥接配置仍失败，服务继续安全关闭", Toast.LENGTH_LONG).show();
                } else {
                    Toast.makeText(this, "已恢复局域网桥接配置", Toast.LENGTH_SHORT).show();
                }
                syncLanBridgeCardInPlace();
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
        if (tab != TAB_CONFIG) {
            settingsCustomLiveEtRef = null;
            settingsCustomLiveDirty = false;
            settingsUpdateCardHostRef = null;
            settingsLanSubtitleRef = null;
            settingsLanUrlTvRef = null;
            settingsLanPinEtRef = null;
            settingsLanSavePinBtnRef = null;
            settingsLanClearPinBtnRef = null;
            settingsLanToggleBtnRef = null;
            settingsLiveAutoPlayBtnRef = null;
            settingsLanPinDirty = false;
        }
        updateNavHighlight();
        renderActiveTab();
        if (tab == TAB_CONFIG) {
            refreshCustomLiveSourceAsync();
        }
    }

    /** R8-01: Syncs the Settings Live Auto-Play toggle IN PLACE from SharedPreferences on resume
     *  and click so changes made inside LiveActivity never show stale state or invert the saved value! */
    private void syncLiveAutoPlayBtnInPlace() {
        if (activityDestroyed.get() || activeTab != TAB_CONFIG || settingsLiveAutoPlayBtnRef == null) {
            return;
        }
        boolean enabled = ExoPlayerHolder.loadLiveAutoPlay(this);
        settingsLiveAutoPlayBtnRef.setText("进入直播页自动播放：" + (enabled ? "开启" : "关闭"));
        Theme.styleChip(this, settingsLiveAutoPlayBtnRef, enabled);
    }

    /** R7-01: Gates LAN bridge controls until initial local prefs load, then patches subtitle, URL color,
     *  toggle label, and untouched PIN field IN PLACE without tearing down Settings or wiping drafts! */
    private void syncLanBridgeCardInPlace() {
        if (activityDestroyed.get() || activeTab != TAB_CONFIG) return;
        if (!initialLocalPrefsLoaded) {
            if (settingsLanSubtitleRef != null) {
                settingsLanSubtitleRef.setText("正在读取局域网桥接设置...");
            }
            if (settingsLanPinEtRef != null) {
                settingsLanPinEtRef.setEnabled(false);
            }
            if (settingsLanSavePinBtnRef != null) {
                settingsLanSavePinBtnRef.setEnabled(false);
            }
            if (settingsLanClearPinBtnRef != null) {
                settingsLanClearPinBtnRef.setEnabled(false);
                settingsLanClearPinBtnRef.setVisibility(View.GONE);
            }
            if (settingsLanToggleBtnRef != null) {
                settingsLanToggleBtnRef.setEnabled(false);
                settingsLanToggleBtnRef.setText("读取中...");
            }
            if (settingsLanRetryBtnRef != null) {
                settingsLanRetryBtnRef.setVisibility(View.GONE);
            }
            return;
        }
        // R5-HIG-03 (P0): Fail closed and block mutations when persisted LAN bridge state could not be read!
        if (lanBridgeLoadFailed || !LocalProxyServer.isLanBridgeStateReady()) {
            if (settingsLanSubtitleRef != null) {
                settingsLanSubtitleRef.setText("读取局域网桥接配置失败（桥接已安全保持关闭），请点击下方重试");
            }
            if (settingsLanPinEtRef != null) {
                settingsLanPinEtRef.setEnabled(false);
            }
            if (settingsLanRevealPinBtnRef != null) {
                settingsLanRevealPinBtnRef.setEnabled(false);
            }
            if (settingsLanSavePinBtnRef != null) {
                settingsLanSavePinBtnRef.setEnabled(false);
            }
            if (settingsLanClearPinBtnRef != null) {
                settingsLanClearPinBtnRef.setEnabled(false);
                settingsLanClearPinBtnRef.setVisibility(View.GONE);
            }
            if (settingsLanToggleBtnRef != null) {
                settingsLanToggleBtnRef.setEnabled(false);
                settingsLanToggleBtnRef.setText("桥接已安全停用");
            }
            if (settingsLanRetryBtnRef != null) {
                settingsLanRetryBtnRef.setVisibility(View.VISIBLE);
                settingsLanRetryBtnRef.setEnabled(!settingsLanCommitInFlight);
            }
            return;
        }
        if (settingsLanRetryBtnRef != null) {
            settingsLanRetryBtnRef.setVisibility(View.GONE);
        }
        boolean bridgeOn = LocalProxyServer.isLanBridgeEnabled();
        String savedPin = LocalProxyServer.getLanBridgePin();
        if (settingsLanSubtitleRef != null) {
            settingsLanSubtitleRef.setText(bridgeOn
                    ? "推送与爬虫桥运行中 · 浏览器访问可推送配置/网盘 Cookie"
                    : "浏览器访问可推送配置/搜片词/网盘 Cookie，也可按需开启局域网爬虫桥");
        }
        if (settingsLanUrlTvRef != null) {
            settingsLanUrlTvRef.setTextColor(bridgeOn ? Theme.ACCENT_GREEN : Theme.ACCENT_CYAN);
        }
        boolean hasSavedPin = savedPin != null && !savedPin.trim().isEmpty();
        boolean controlsInteractive = !settingsLanCommitInFlight;
        if (settingsLanPinEtRef != null) {
            settingsLanPinEtRef.setEnabled(controlsInteractive);
            // HIG-54 / R2-HIG-02: Never prefill plaintext PIN; blank always keeps saved PIN
            settingsLanPinEtRef.setHint(hasSavedPin
                    ? "已设置 PIN（留空保持不变，输入新值可更新）"
                    : "桥接 PIN 码（选填）");
            if (!settingsLanPinDirty && !settingsLanPinRevealed) {
                if (!settingsLanPinEtRef.getText().toString().isEmpty()) {
                    suppressingLanPinWatcher = true;
                    settingsLanPinEtRef.setText("");
                    suppressingLanPinWatcher = false;
                }
            }
        }
        if (settingsLanRevealPinBtnRef != null) {
            settingsLanRevealPinBtnRef.setEnabled(controlsInteractive);
        }
        if (settingsLanSavePinBtnRef != null) {
            settingsLanSavePinBtnRef.setEnabled(controlsInteractive);
        }
        if (settingsLanClearPinBtnRef != null) {
            settingsLanClearPinBtnRef.setEnabled(controlsInteractive && hasSavedPin);
            settingsLanClearPinBtnRef.setVisibility(hasSavedPin ? View.VISIBLE : View.GONE);
        }
        if (settingsLanToggleBtnRef != null) {
            settingsLanToggleBtnRef.setEnabled(controlsInteractive);
            settingsLanToggleBtnRef.setText(settingsLanCommitInFlight
                    ? "保存中..."
                    : (bridgeOn ? "关闭桥接" : "开启桥接"));
            Theme.styleChip(this, settingsLanToggleBtnRef, !bridgeOn);
            if (bridgeOn && !settingsLanCommitInFlight) {
                settingsLanToggleBtnRef.setTextColor(Theme.ACCENT_RED);
            }
        }
    }

    /**
     * R3-HIG-03 + R4-HIG-05: Routes ALL Native LAN bridge mutations (Toggle / Save PIN / Clear PIN)
     * through LocalProxyServer's single shared commit queue using field-level intents so Native and
     * Web (`/action?do=bridge`) never clobber each other's newer PIN or enabled state!
     */
    private void commitLanBridgePatch(
            final Boolean enabledPatch,
            final LocalProxyServer.PinPatchKind pinKind,
            final String newPin,
            final String successToast,
            final String failToast) {
        if (!initialLocalPrefsLoaded || lanBridgeLoadFailed || settingsLanCommitInFlight) return;
        final int opSeq = lanBridgeSeq.incrementAndGet();
        settingsLanCommitInFlight = true;
        final boolean isPinMutation = pinKind != LocalProxyServer.PinPatchKind.KEEP;
        if (isPinMutation) {
            settingsLanSelfPinCommitPending = true;
        }
        if (settingsLanPinEtRef != null) {
            hideKeyboard(settingsLanPinEtRef);
        }
        syncLanBridgeCardInPlace();
        LocalProxyServer.commitLanBridgePatchAsync(enabledPatch, pinKind, newPin, res -> handler.post(() -> {
            if (activityDestroyed.get()) return;
            if (isPinMutation) {
                settingsLanSelfPinCommitPending = false;
            }
            if (lanBridgeSeq.get() != opSeq) return;
            settingsLanCommitInFlight = false;
            if (res == null || !res.ok) {
                Toast.makeText(this, failToast, Toast.LENGTH_LONG).show();
                syncLanBridgeCardInPlace();
                return;
            }
            if (isPinMutation) {
                settingsLanPinDirty = false;
                settingsLanPinExternalConflict = false;
                settingsLanPinDraftBaseVersion = res.state != null ? res.state.pinVersion : LocalProxyServer.getLanBridgeState().pinVersion;
                remaskSettingsPinTask.run();
                if (settingsLanRevealPinBtnRef != null) {
                    settingsLanRevealPinBtnRef.setText("显示");
                }
            }
            Toast.makeText(this, successToast, Toast.LENGTH_SHORT).show();
            syncLanBridgeCardInPlace();
        }));
    }

    /** R6-02 + HIG-81: Swaps ONLY the Update card inside Settings in place and restores focus to the
     *  matching tagged child button (or nearest focusable descendant) so TV D-Pad never gets lost! */
    private void refreshUpdateCardInPlace() {
        if (activityDestroyed.get() || activeTab != TAB_CONFIG || settingsUpdateCardHostRef == null) {
            return;
        }
        View focusedBefore = settingsUpdateCardHostRef.findFocus();
        Object focusedTag = focusedBefore != null ? focusedBefore.getTag() : null;
        settingsUpdateCardHostRef.removeAllViews();
        LinearLayout nextCard = buildUpdateConfigCard();
        settingsUpdateCardHostRef.addView(nextCard, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        if (focusedBefore != null) {
            View match = (focusedTag != null) ? nextCard.findViewWithTag(focusedTag) : null;
            if (match != null && match.isFocusable() && match.getVisibility() == View.VISIBLE) {
                match.requestFocus();
            } else {
                ArrayList<View> focusables = nextCard.getFocusables(View.FOCUS_DOWN);
                if (!focusables.isEmpty()) {
                    focusables.get(0).requestFocus();
                } else {
                    nextCard.requestFocus();
                }
            }
        }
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
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40));
        rlp.leftMargin = Theme.dp(this, 6);
        catBar.addView(refreshBtn, rlp);

        box.addView(catBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        renderCategoryChips();

        // Infuse-style Mobile Continue Watching strip rendered INSIDE the RecyclerView as a full-span
        // scrolling header so it NEVER crushes the poster wall to 0dp on landscape phones!
        if (!BuildConfig.IS_TV) {
            homeContinueSection = new LinearLayout(this);
            homeContinueSection.setOrientation(LinearLayout.VERTICAL);
            homeContinueSection.setLayoutParams(new RecyclerView.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            homeContinueSection.setPadding(Theme.dp(this, 5), Theme.dp(this, 2), Theme.dp(this, 5), Theme.dp(this, 10));

            LinearLayout cwHeader = new LinearLayout(this);
            cwHeader.setOrientation(LinearLayout.HORIZONTAL);
            cwHeader.setGravity(Gravity.CENTER_VERTICAL);
            cwHeader.addView(Theme.makeTitle(this, "继续观看", 14.5f),
                    new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            TextView allBtn = Theme.makeMuted(this, "全部 ›", 12.5f);
            allBtn.setTextColor(Theme.ACCENT_AMBER_SOFT);
            allBtn.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10));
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
            cwsLp.topMargin = Theme.dp(this, 4);
            homeContinueSection.addView(cwScroll, cwsLp);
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
        homeAdapter = new PosterAdapter(homeItems, false);
        glm.setSpanSizeLookup(new GridLayoutManager.SpanSizeLookup() {
            @Override
            public int getSpanSize(int position) {
                return homeAdapter.isHeaderPosition(position) ? glm.getSpanCount() : 1;
            }
        });
        rv.setLayoutManager(glm);
        rv.setAdapter(homeAdapter);
        if (!BuildConfig.IS_TV) {
            refreshHomeContinueWatching();
        }
        rv.addOnScrollListener(new RecyclerView.OnScrollListener() {
            @Override
            public void onScrolled(@NonNull RecyclerView recyclerView, int dx, int dy) {
                if (dy > 0 && !loadingMore && hasMorePages && !activeCategoryId.isEmpty()) {
                    int lastVisible = glm.findLastVisibleItemPosition();
                    if (lastVisible >= homeAdapter.getItemCount() - glm.getSpanCount() * 2) {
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

        LinearLayout footer = new LinearLayout(this);
        footer.setOrientation(LinearLayout.HORIZONTAL);
        Button resetBtn = Theme.makeChipButton(this, "重置", false);
        Button applyBtn = Theme.makePrimaryButton(this, "应用筛选");
        footer.addView(resetBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 2f);
        alp.leftMargin = Theme.dp(this, 10);
        footer.addView(applyBtn, alp);

        if (BuildConfig.IS_TV) {
            int tvMaxH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.50f);
            wrapper.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, tvMaxH));
            LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            flp.topMargin = Theme.dp(this, 10);
            wrapper.addView(footer, flp);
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
            BottomSheetDialog sheet = Theme.makeDarkSheet(this, "分类多维筛选", null, sv, footer);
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
        if (BuildConfig.IS_TV || homeContinueSection == null || homeContinueRow == null || homeAdapter == null) return;
        if (!activeCategoryId.isEmpty()) {
            homeAdapter.setHeaderView(null);
            return;
        }
        CoreBridge.listHistory(8, 0, (ok, env, err) -> {
            if (isFinishing() || homeContinueSection == null || homeContinueRow == null || homeAdapter == null) return;
            JSONArray arr = (ok && env != null) ? env.optJSONArray("data") : null;
            if (arr == null || arr.length() == 0 || !activeCategoryId.isEmpty()) {
                homeAdapter.setHeaderView(null);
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
                        (epName.isEmpty() ? "继续" : epName) + " · " + Models.formatDuration(pos), 11f);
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
            homeAdapter.setHeaderView(homeContinueSection);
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
                                int offset = homeAdapter.hasHeader() ? 1 : 0;
                                homeAdapter.notifyItemRangeInserted(before + offset, added);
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
     * Mobile -> IME-safe BottomSheet with pinned Search bar + recycled RecyclerView (zero keystroke jank!)
     * TV -> Dark OLED AlertDialog with full D-Pad focus
     */
    private void showHomeSitePicker() {
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo == null || repo.sites.isEmpty()) {
            switchTab(TAB_CONFIG);
            return;
        }

        EditText filterEt = Theme.makeInput(this, "搜索站点名称（共 " + repo.sites.size() + " 个站）");
        List<Models.SiteItem> filtered = new ArrayList<>(repo.sites);

        RecyclerView rv = new RecyclerView(this);
        rv.setLayoutManager(new LinearLayoutManager(this));
        rv.setClipToPadding(false);

        final android.app.Dialog[] dialogRef = new android.app.Dialog[1];
        RecyclerView.Adapter<RecyclerView.ViewHolder> siteAdapter = new RecyclerView.Adapter<RecyclerView.ViewHolder>() {
            @NonNull
            @Override
            public RecyclerView.ViewHolder onCreateViewHolder(@NonNull ViewGroup parent, int viewType) {
                LinearLayout row = new LinearLayout(parent.getContext());
                row.setOrientation(LinearLayout.HORIZONTAL);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setFocusable(true);
                row.setClickable(true);
                row.setMinimumHeight(Theme.dp(parent.getContext(), 44));
                row.setPadding(Theme.dp(parent.getContext(), 13), Theme.dp(parent.getContext(), 9),
                        Theme.dp(parent.getContext(), 12), Theme.dp(parent.getContext(), 9));
                RecyclerView.LayoutParams rLp = new RecyclerView.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rLp.bottomMargin = Theme.dp(parent.getContext(), 6);
                row.setLayoutParams(rLp);
                Theme.attachPressFeedback(row, 0.985f);

                TextView nameTv = new TextView(parent.getContext());
                nameTv.setTag("name");
                nameTv.setTextSize(14f);
                nameTv.setSingleLine(true);
                nameTv.setEllipsize(TextUtils.TruncateAt.END);
                row.addView(nameTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

                TextView protoTv = new TextView(parent.getContext());
                protoTv.setTag("proto");
                protoTv.setTextColor(Theme.TEXT_MUTED);
                protoTv.setTextSize(11f);
                protoTv.setBackground(Theme.roundedRect(Theme.BG_PILL_SUBTLE, 0, 0f, 6f, parent.getContext()));
                protoTv.setPadding(Theme.dp(parent.getContext(), 7), Theme.dp(parent.getContext(), 2),
                        Theme.dp(parent.getContext(), 7), Theme.dp(parent.getContext(), 2));
                LinearLayout.LayoutParams pLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                pLp.leftMargin = Theme.dp(parent.getContext(), 8);
                row.addView(protoTv, pLp);

                ImageView check = new ImageView(parent.getContext());
                check.setTag("check");
                check.setImageDrawable(Icons.of(parent.getContext(), Icons.Name.CHECK, 16f, Theme.ACCENT_AMBER));
                LinearLayout.LayoutParams cLp = new LinearLayout.LayoutParams(
                        Theme.dp(parent.getContext(), 16), Theme.dp(parent.getContext(), 16));
                cLp.leftMargin = Theme.dp(parent.getContext(), 8);
                row.addView(check, cLp);

                return new RecyclerView.ViewHolder(row) {};
            }

            @Override
            public void onBindViewHolder(@NonNull RecyclerView.ViewHolder holder, int position) {
                Models.SiteItem s = filtered.get(position);
                boolean isCurrent = currentSite != null && currentSite.key.equals(s.key);
                LinearLayout row = (LinearLayout) holder.itemView;
                row.setBackground(Theme.focusableCardBg(MainActivity.this, Theme.BG_ELEVATED, isCurrent, 12f));
                TextView nameTv = row.findViewWithTag("name");
                TextView protoTv = row.findViewWithTag("proto");
                ImageView check = row.findViewWithTag("check");
                nameTv.setText(s.name);
                nameTv.setTextColor(isCurrent ? Theme.ACCENT_AMBER : Theme.TEXT_PRIMARY);
                nameTv.setTypeface(isCurrent ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                protoTv.setText(s.protocolBadge());
                check.setVisibility(isCurrent ? View.VISIBLE : View.GONE);
                row.setOnClickListener(v -> {
                    if (dialogRef[0] != null) dialogRef[0].dismiss();
                    currentSite = s;
                    HybridSpiderService.get().setHomeSite(s);
                    homeSiteLabel.setText(s.name);
                    Toast.makeText(MainActivity.this, "已设为首页源：" + s.name, Toast.LENGTH_SHORT).show();
                    if (activeTab != TAB_HOME) switchTab(TAB_HOME);
                    loadCurrentSiteHome();
                });
            }

            @Override
            public int getItemCount() {
                return filtered.size();
            }
        };
        rv.setAdapter(siteAdapter);

        if (BuildConfig.IS_TV) {
            LinearLayout container = new LinearLayout(this);
            container.setOrientation(LinearLayout.VERTICAL);
            container.setPadding(Theme.dp(this, 16), Theme.dp(this, 10), Theme.dp(this, 16), Theme.dp(this, 10));
            container.addView(filterEt);
            int tvListH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.50f);
            LinearLayout.LayoutParams rvLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, tvListH);
            rvLp.topMargin = Theme.dp(this, 10);
            container.addView(rv, rvLp);
            dialogRef[0] = Theme.makeDarkAlert(this)
                    .setTitle("切换首页数据源（自动记住）")
                    .setView(container)
                    .setNegativeButton("取消", null)
                    .create();
        } else {
            dialogRef[0] = Theme.makeDarkSheet(this, "切换首页数据源", filterEt, rv, null);
        }

        filterEt.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                String q = s.toString().trim().toLowerCase(Locale.ROOT);
                filtered.clear();
                for (Models.SiteItem item : repo.sites) {
                    if (q.isEmpty() || item.name.toLowerCase(Locale.ROOT).contains(q)
                            || item.key.toLowerCase(Locale.ROOT).contains(q)) {
                        filtered.add(item);
                    }
                }
                siteAdapter.notifyDataSetChanged();
            }
            @Override public void afterTextChanged(Editable s) {}
        });

        dialogRef[0].show();
    }

    // -------------------------------------------------------------------------
    // Tab 2: Unified Pill Search Bar + Recent Search Chips + Clean Poster Wall
    // -------------------------------------------------------------------------

    private void renderSearchTab() {
        if (cachedSearchView != null) {
            ViewGroup parent = (ViewGroup) cachedSearchView.getParent();
            if (parent != null) parent.removeView(cachedSearchView);
            contentHost.addView(cachedSearchView);
            refreshRecentSearchChipsInPlace();
            return;
        }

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

        ImageView clearBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_MUTED, 0x00000000, "清空搜索");
        clearBtn.setVisibility(lastSearchQuery.isEmpty() ? View.GONE : View.VISIBLE);
        clearBtn.setOnClickListener(v -> {
            // HIG-29: Invalidate any in-flight search, clear results, hide spinner, and reset status!
            searchReqSeq++;
            kwEt.setText("");
            lastSearchQuery = "";
            searchItems.clear();
            if (searchAdapter != null) searchAdapter.notifyDataSetChanged();
            if (searchProgress != null) searchProgress.setVisibility(View.GONE);
            if (searchStatusText != null) searchStatusText.setText("全站并发检索当前仓库所有可用站点");
            clearBtn.setVisibility(View.GONE);
        });
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48));
        clp.rightMargin = Theme.dp(this, 2);
        searchWrap.addView(clearBtn, clp);

        Button goBtn = Theme.makePrimaryButton(this, "搜索");
        goBtn.setTextSize(13.5f);
        int goMinH = Theme.dp(this, BuildConfig.IS_TV ? 42 : 48);
        goBtn.setMinHeight(goMinH);
        goBtn.setMinimumHeight(goMinH);
        goBtn.setPadding(Theme.dp(this, 16), Theme.dp(this, 8), Theme.dp(this, 16), Theme.dp(this, 8));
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

        // Recent Search Chips (updated in-place without rebuilding search tab!)
        searchRecentScrollRef = new HorizontalScrollView(this);
        searchRecentScrollRef.setHorizontalScrollBarEnabled(false);
        searchRecentRowRef = new LinearLayout(this);
        searchRecentRowRef.setOrientation(LinearLayout.HORIZONTAL);
        searchRecentRowRef.setPadding(hPad, Theme.dp(this, 2), hPad, Theme.dp(this, 4));
        searchRecentScrollRef.addView(searchRecentRowRef);
        box.addView(searchRecentScrollRef);
        refreshRecentSearchChipsInPlace();

        // Compact Status Row (inline spinner + tabular status count)
        LinearLayout statusRow = new LinearLayout(this);
        statusRow.setOrientation(LinearLayout.HORIZONTAL);
        statusRow.setGravity(Gravity.CENTER_VERTICAL);
        searchProgress = new ProgressBar(this, null, android.R.attr.progressBarStyleSmall);
        searchProgress.setVisibility(View.GONE);
        LinearLayout.LayoutParams spLp = new LinearLayout.LayoutParams(Theme.dp(this, 16), Theme.dp(this, 16));
        spLp.rightMargin = Theme.dp(this, 6);
        statusRow.addView(searchProgress, spLp);

        searchStatusText = Theme.makeMuted(this,
                searchItems.isEmpty() ? "全站并发检索当前仓库所有可用站点" : ("共找到 " + searchItems.size() + " 条结果"),
                12f);
        Theme.applyTabularNums(searchStatusText);
        statusRow.addView(searchStatusText, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        LinearLayout.LayoutParams stLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        stLp.setMargins(hPad + Theme.dp(this, 2), Theme.dp(this, 4), hPad, Theme.dp(this, 6));
        box.addView(statusRow, stLp);

        RecyclerView rv = new RecyclerView(this);
        rv.setClipToPadding(false);
        int gPad = Theme.dp(this, BuildConfig.IS_TV ? 18 : 8);
        rv.setPadding(gPad, Theme.dp(this, 2), gPad, Theme.dp(this, 20));
        searchLayoutManager = new GridLayoutManager(this, Theme.responsivePosterSpan(this));
        rv.setLayoutManager(searchLayoutManager);
        searchAdapter = new PosterAdapter(searchItems, true);
        rv.setAdapter(searchAdapter);
        box.addView(rv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));
        cachedSearchView = box;
        contentHost.addView(box);
    }

    private void refreshRecentSearchChipsInPlace() {
        if (searchRecentScrollRef == null || searchRecentRowRef == null) return;
        searchRecentRowRef.removeAllViews();
        if (cachedRecentSearches.isEmpty()) {
            searchRecentScrollRef.setVisibility(View.GONE);
            return;
        }
        searchRecentScrollRef.setVisibility(View.VISIBLE);
        for (String kw : cachedRecentSearches) {
            Button rb = Theme.makeChipButton(this, kw, false);
            rb.setTextSize(12.5f);
            rb.setMinHeight(Theme.dp(this, 38));
            rb.setMinimumHeight(Theme.dp(this, 38));
            rb.setPadding(Theme.dp(this, 12), Theme.dp(this, 6), Theme.dp(this, 12), Theme.dp(this, 6));
            rb.setOnClickListener(v -> {
                if (activeSearchInput != null) {
                    activeSearchInput.setText(kw);
                    activeSearchInput.setSelection(kw.length());
                    hideKeyboard(activeSearchInput);
                }
                runSearch(kw);
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = Theme.dp(this, 6);
            searchRecentRowRef.addView(rb, lp);
        }
        Button clearRecBtn = Theme.makeChipButton(this, "清空", false);
        clearRecBtn.setTextSize(12f);
        clearRecBtn.setTextColor(Theme.ACCENT_RED);
        clearRecBtn.setMinHeight(Theme.dp(this, 38));
        clearRecBtn.setMinimumHeight(Theme.dp(this, 38));
        clearRecBtn.setPadding(Theme.dp(this, 12), Theme.dp(this, 6), Theme.dp(this, 12), Theme.dp(this, 6));
        clearRecBtn.setOnClickListener(v -> {
            cachedRecentSearches.clear();
            new Thread(() -> CoreBridge.setKvSync("android_recent_searches", "")).start();
            refreshRecentSearchChipsInPlace();
        });
        searchRecentRowRef.addView(clearRecBtn);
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
        refreshRecentSearchChipsInPlace();
        if (activeSearchInput != null && !lastSearchQuery.equals(activeSearchInput.getText().toString())) {
            activeSearchInput.setText(lastSearchQuery);
        }
        searchItems.clear();
        if (searchAdapter != null) searchAdapter.notifyDataSetChanged();
        if (searchProgress != null) searchProgress.setVisibility(View.VISIBLE);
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
                if (searchProgress != null) searchProgress.setVisibility(View.GONE);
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
    // Tab 3: Watch History & Favorites (Apple HIG Segmented Control + Safe Delete)
    // -------------------------------------------------------------------------

    private void renderLibraryTab() {
        FrameLayout centerWrap = new FrameLayout(this);
        ScrollView sv = new ScrollView(this);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setClipChildren(false);
        box.setClipToPadding(false);
        int pad = Theme.dp(this, BuildConfig.IS_TV ? 24 : 14);
        box.setPadding(pad, Theme.dp(this, 12), pad, Theme.dp(this, 28));

        // Top Segmented Control (观看历史 | 我的收藏) + contextual Clear History button
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);

        LinearLayout segTrack = new LinearLayout(this);
        segTrack.setOrientation(LinearLayout.HORIZONTAL);
        segTrack.setBackground(Theme.roundedRect(0x14FFFFFF, 0x1AFFFFFF, 0.6f, 11f, this));
        int sp = Theme.dp(this, 3);
        segTrack.setPadding(sp, sp, sp, sp);

        TextView histSeg = new TextView(this);
        histSeg.setText("观看历史");
        histSeg.setTextSize(13f);
        histSeg.setGravity(Gravity.CENTER);
        histSeg.setFocusable(true);
        histSeg.setClickable(true);
        TextView favSeg = new TextView(this);
        favSeg.setText("我的收藏");
        favSeg.setTextSize(13f);
        favSeg.setGravity(Gravity.CENTER);
        favSeg.setFocusable(true);
        favSeg.setClickable(true);

        segTrack.addView(histSeg, new LinearLayout.LayoutParams(0, Theme.dp(this, 34), 1f));
        segTrack.addView(favSeg, new LinearLayout.LayoutParams(0, Theme.dp(this, 34), 1f));
        topBar.addView(segTrack, new LinearLayout.LayoutParams(0, Theme.dp(this, 40), 1f));

        Button clearHistBtn = Theme.makeChipButton(this, "清空", false);
        libraryClearHistBtnRef = clearHistBtn;
        clearHistBtn.setTextSize(12f);
        clearHistBtn.setTextColor(Theme.ACCENT_RED);
        clearHistBtn.setOnClickListener(v -> Theme.makeDarkAlert(this)
                .setTitle("清空观看历史")
                .setMessage("确定清空全部观看记录吗？")
                .setPositiveButton("清空", (d, w) -> CoreBridge.clearHistory((ok, env, err) -> {
                    Toast.makeText(this, ok ? "已清空观看历史" : ("清空失败：" + Theme.humanizeError(err, "请重试")), Toast.LENGTH_SHORT).show();
                    refreshLibraryListsInPlace();
                }))
                .setNegativeButton("取消", null)
                .show());
        LinearLayout.LayoutParams chLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        chLp.leftMargin = Theme.dp(this, 8);
        topBar.addView(clearHistBtn, chLp);
        box.addView(topBar);

        LinearLayout histList = new LinearLayout(this);
        histList.setOrientation(LinearLayout.VERTICAL);
        libraryHistListRef = histList;
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 12);
        box.addView(histList, hlp);

        LinearLayout favList = new LinearLayout(this);
        favList.setOrientation(LinearLayout.VERTICAL);
        libraryFavListRef = favList;
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.topMargin = Theme.dp(this, 12);
        box.addView(favList, flp);

        Runnable applySeg = () -> {
            boolean isHist = (librarySegment == 0);
            // HIG-79: Expose selection state on segmented tabs
            histSeg.setSelected(isHist);
            favSeg.setSelected(!isHist);
            histSeg.setBackground(Theme.focusableCardBg(this, Color.TRANSPARENT, isHist, 8f));
            histSeg.setTextColor(isHist ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_SECONDARY);
            histSeg.setTypeface(isHist ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
            favSeg.setBackground(Theme.focusableCardBg(this, Color.TRANSPARENT, !isHist, 8f));
            favSeg.setTextColor(!isHist ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_SECONDARY);
            favSeg.setTypeface(!isHist ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
            histList.setVisibility(isHist ? View.VISIBLE : View.GONE);
            favList.setVisibility(!isHist ? View.VISIBLE : View.GONE);
            clearHistBtn.setVisibility(isHist && !cachedHistoryItems.isEmpty() ? View.VISIBLE : View.GONE);
        };
        histSeg.setOnClickListener(v -> { librarySegment = 0; applySeg.run(); });
        favSeg.setOnClickListener(v -> { librarySegment = 1; applySeg.run(); });
        applySeg.run();

        refreshLibraryListsInPlace();

        // HIG-57: Dynamically clamp column width on every layout resize (e.g. split-screen narrow widths)
        sv.addView(box, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL));
        sv.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or2, ob) -> {
            int availW = r - l;
            if (availW <= 0) return;
            int maxW = Theme.dp(this, 680);
            int targetW = (availW >= Theme.dp(this, 720)) ? Math.min(availW, maxW) : ViewGroup.LayoutParams.MATCH_PARENT;
            ViewGroup.LayoutParams blp = box.getLayoutParams();
            if (blp != null && blp.width != targetW) {
                blp.width = targetW;
                box.setLayoutParams(blp);
            }
        });
        centerWrap.addView(sv, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        contentHost.addView(centerWrap);
    }

    private void renderLibraryHistoryListFromState() {
        if (libraryHistListRef == null) return;
        View focusedBefore = libraryHistListRef.findFocus();
        // HIG-81: Walk up from inner delete button to its owning direct media row so delete preserves neighbor focus
        View focusedRow = findDirectChildContaining(libraryHistListRef, focusedBefore);
        Object focusedTag = focusedRow != null ? focusedRow.getTag() : null;
        int focusedIdx = focusedRow != null ? libraryHistListRef.indexOfChild(focusedRow) : -1;
        boolean focusedInnerDelete = focusedBefore != null && focusedRow != null && focusedBefore != focusedRow;

        libraryHistListRef.removeAllViews();
        if (libraryHistoryError != null) {
            LinearLayout errBar = new LinearLayout(this);
            errBar.setOrientation(LinearLayout.HORIZONTAL);
            errBar.setGravity(Gravity.CENTER_VERTICAL);
            errBar.setBackground(Theme.roundedRect(0xFF261217, 0xFF7F1D1D, 1f, 10f, this));
            errBar.setPadding(Theme.dp(this, 12), Theme.dp(this, 8), Theme.dp(this, 12), Theme.dp(this, 8));
            TextView errTv = Theme.makeMuted(this, "加载历史失败：" + libraryHistoryError, 12.5f);
            errTv.setTextColor(0xFFFCA5A5);
            errBar.addView(errTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            Button retryBtn = Theme.makeChipButton(this, "重试", true);
            retryBtn.setTag("hist_retry");
            retryBtn.setOnClickListener(v -> refreshLibraryListsInPlace());
            errBar.addView(retryBtn);
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            elp.bottomMargin = Theme.dp(this, 10);
            libraryHistListRef.addView(errBar, elp);
        }

        if (cachedHistoryItems.isEmpty()) {
            libraryHistListRef.setTag(null);
            if (libraryClearHistBtnRef != null) libraryClearHistBtnRef.setVisibility(View.GONE);
            if (libraryLoadingHistory) {
                libraryHistListRef.addView(Theme.makeMuted(this, "正在加载观看记录...", 13f));
            } else if (libraryHistoryError == null) {
                libraryHistListRef.addView(Theme.makeMuted(this, "暂无观看记录，播放影片后自动同步续播进度。", 13f));
            }
            return;
        }

        libraryHistListRef.setTag(Boolean.TRUE);
        if (libraryClearHistBtnRef != null) {
            libraryClearHistBtnRef.setVisibility(librarySegment == 0 ? View.VISIBLE : View.GONE);
        }
        for (JSONObject h : cachedHistoryItems) {
            String sk = h.optString("site_key", "");
            String vid = h.optString("vod_id", "");
            String title = h.optString("title", "影片");
            String playFlag = h.optString("play_flag", "");
            int epIdx = h.optInt("episode_index", 0);
            String epName = h.optString("episode_name", "");
            long pos = h.optLong("position_ms", 0L);
            String poster = h.isNull("poster") ? "" : h.optString("poster", "");
            String sub = (epName.isEmpty() ? "继续观看" : epName) + "  ·  " + Models.formatDuration(pos);
            View row = makeMediaRow(title, sub, poster,
                    () -> DetailActivity.launch(this, sk, vid, title, poster, playFlag, epIdx, pos),
                    () -> Theme.makeDarkAlert(this)
                            .setTitle("删除观看记录")
                            .setMessage("确定删除「" + title + "」的观看记录吗？")
                            .setPositiveButton("删除", (d, w) -> CoreBridge.deleteHistory(sk, vid, (dok, denv, derr) -> {
                                Toast.makeText(this, dok ? "已删除记录" : ("删除失败：" + Theme.humanizeError(derr, "请重试")), Toast.LENGTH_SHORT).show();
                                refreshLibraryListsInPlace();
                            }))
                            .setNegativeButton("取消", null)
                            .show());
            row.setTag("hist:" + sk + "::" + vid);
            libraryHistListRef.addView(row);
        }

        if (cachedHistoryItems.size() >= historyPageLimit) {
            Button moreBtn = Theme.makeChipButton(this, "加载更多观看历史", false);
            moreBtn.setTag("hist_load_more");
            moreBtn.setOnClickListener(v -> {
                historyPageLimit += 30;
                refreshLibraryListsInPlace();
            });
            LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            mlp.topMargin = Theme.dp(this, 6);
            libraryHistListRef.addView(moreBtn, mlp);
        }

        restoreFocusByTagOrIndex(libraryHistListRef, focusedRow, focusedTag, focusedIdx, focusedInnerDelete);
    }

    private void renderLibraryFavoritesListFromState() {
        if (libraryFavListRef == null) return;
        View focusedBefore = libraryFavListRef.findFocus();
        View focusedRow = findDirectChildContaining(libraryFavListRef, focusedBefore);
        Object focusedTag = focusedRow != null ? focusedRow.getTag() : null;
        int focusedIdx = focusedRow != null ? libraryFavListRef.indexOfChild(focusedRow) : -1;
        boolean focusedInnerDelete = focusedBefore != null && focusedRow != null && focusedBefore != focusedRow;

        libraryFavListRef.removeAllViews();
        if (libraryFavoritesError != null) {
            LinearLayout errBar = new LinearLayout(this);
            errBar.setOrientation(LinearLayout.HORIZONTAL);
            errBar.setGravity(Gravity.CENTER_VERTICAL);
            errBar.setBackground(Theme.roundedRect(0xFF261217, 0xFF7F1D1D, 1f, 10f, this));
            errBar.setPadding(Theme.dp(this, 12), Theme.dp(this, 8), Theme.dp(this, 12), Theme.dp(this, 8));
            TextView errTv = Theme.makeMuted(this, "加载收藏失败：" + libraryFavoritesError, 12.5f);
            errTv.setTextColor(0xFFFCA5A5);
            errBar.addView(errTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
            Button retryBtn = Theme.makeChipButton(this, "重试", true);
            retryBtn.setTag("fav_retry");
            retryBtn.setOnClickListener(v -> refreshLibraryListsInPlace());
            errBar.addView(retryBtn);
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            elp.bottomMargin = Theme.dp(this, 10);
            libraryFavListRef.addView(errBar, elp);
        }

        if (cachedFavoriteItems.isEmpty()) {
            if (libraryLoadingFavorites) {
                libraryFavListRef.addView(Theme.makeMuted(this, "正在加载收藏夹...", 13f));
            } else if (libraryFavoritesError == null) {
                libraryFavListRef.addView(Theme.makeMuted(this, "暂无收藏影片，可在详情页点击收藏按钮添加。", 13f));
            }
            return;
        }

        for (JSONObject f : cachedFavoriteItems) {
            String sk = f.optString("site_key", "");
            String vid = f.optString("vod_id", "");
            String title = f.optString("title", "收藏");
            String poster = f.isNull("poster") ? "" : f.optString("poster", "");
            String remarks = f.optString("remarks", "已收藏");
            View row = makeMediaRow(title, remarks.isEmpty() ? "已收藏" : remarks, poster,
                    () -> DetailActivity.launch(this, sk, vid, title, poster, 0L),
                    () -> Theme.makeDarkAlert(this)
                            .setTitle("移除收藏")
                            .setMessage("确定取消收藏「" + title + "」吗？")
                            .setPositiveButton("移除", (d, w) -> {
                                try {
                                    JSONObject payload = new JSONObject();
                                    payload.put("id", sk + "::" + vid);
                                    payload.put("site_key", sk);
                                    payload.put("vod_id", vid);
                                    payload.put("title", title);
                                    payload.put("created_at", System.currentTimeMillis() / 1000L);
                                    CoreBridge.toggleFavorite(payload.toString(), (tok, tenv, terr) -> {
                                        Toast.makeText(this, tok ? "已移除收藏" : ("操作失败：" + Theme.humanizeError(terr, "请重试")), Toast.LENGTH_SHORT).show();
                                        refreshLibraryListsInPlace();
                                    });
                                } catch (Throwable ignored) {
                                }
                            })
                            .setNegativeButton("取消", null)
                            .show());
            row.setTag("fav:" + sk + "::" + vid);
            libraryFavListRef.addView(row);
        }

        if (cachedFavoriteItems.size() >= favoritesPageLimit) {
            Button moreBtn = Theme.makeChipButton(this, "加载更多收藏", false);
            moreBtn.setTag("fav_load_more");
            moreBtn.setOnClickListener(v -> {
                favoritesPageLimit += 30;
                refreshLibraryListsInPlace();
            });
            LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            mlp.topMargin = Theme.dp(this, 6);
            libraryFavListRef.addView(moreBtn, mlp);
        }

        restoreFocusByTagOrIndex(libraryFavListRef, focusedRow, focusedTag, focusedIdx, focusedInnerDelete);
    }

    private static View findDirectChildContaining(ViewGroup parent, View descendant) {
        if (parent == null || descendant == null) return null;
        View cur = descendant;
        while (cur != null) {
            android.view.ViewParent vp = cur.getParent();
            if (vp == parent) return cur;
            if (vp instanceof View) {
                cur = (View) vp;
            } else {
                break;
            }
        }
        return null;
    }

    /** HIG-81: Restores TV D-Pad focus to matching stable item tag, inner delete action, or neighbor row after rebuild. */
    private void restoreFocusByTagOrIndex(ViewGroup container, View focusedRow, Object focusedTag,
                                          int focusedIdx, boolean preferInnerDelete) {
        if (focusedRow == null || container.getChildCount() == 0) return;
        View targetRow = null;
        if (focusedTag != null) {
            View match = container.findViewWithTag(focusedTag);
            if (match != null && match.getVisibility() == View.VISIBLE) {
                targetRow = match;
            }
        }
        if (targetRow == null) {
            int clamped = Math.max(0, Math.min(focusedIdx, container.getChildCount() - 1));
            targetRow = container.getChildAt(clamped);
        }
        if (targetRow != null) {
            if (preferInnerDelete) {
                View del = targetRow.findViewWithTag("row_delete_btn");
                if (del != null && del.isFocusable() && del.getVisibility() == View.VISIBLE) {
                    del.requestFocus();
                    return;
                }
            }
            targetRow.requestFocus();
        }
    }

    private void refreshLibraryListsInPlace() {
        if (libraryHistListRef == null || libraryFavListRef == null) return;
        libraryLoadingHistory = true;
        libraryHistoryError = null;
        if (cachedHistoryItems.isEmpty()) renderLibraryHistoryListFromState();

        CoreBridge.listHistory(historyPageLimit, 0, (ok, env, err) -> {
            if (isFinishing() || libraryHistListRef == null) return;
            libraryLoadingHistory = false;
            if (!ok || env == null) {
                // HIG-30: Preserve previous items and display Retry banner on failure
                libraryHistoryError = Theme.humanizeError(err, "无法读取本地观看记录");
                renderLibraryHistoryListFromState();
                return;
            }
            libraryHistoryError = null;
            cachedHistoryItems.clear();
            JSONArray arr = env.optJSONArray("data");
            if (arr != null) {
                for (int i = 0; i < arr.length(); i++) {
                    JSONObject h = arr.optJSONObject(i);
                    if (h != null) cachedHistoryItems.add(h);
                }
            }
            renderLibraryHistoryListFromState();
        });

        libraryLoadingFavorites = true;
        libraryFavoritesError = null;
        if (cachedFavoriteItems.isEmpty()) renderLibraryFavoritesListFromState();

        CoreBridge.listFavorites(favoritesPageLimit, 0, (ok, env, err) -> {
            if (isFinishing() || libraryFavListRef == null) return;
            libraryLoadingFavorites = false;
            if (!ok || env == null) {
                libraryFavoritesError = Theme.humanizeError(err, "无法读取收藏列表");
                renderLibraryFavoritesListFromState();
                return;
            }
            libraryFavoritesError = null;
            cachedFavoriteItems.clear();
            JSONArray arr = env.optJSONArray("data");
            if (arr != null) {
                for (int i = 0; i < arr.length(); i++) {
                    JSONObject f = arr.optJSONObject(i);
                    if (f != null) cachedFavoriteItems.add(f);
                }
            }
            renderLibraryFavoritesListFromState();
        });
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
            delIv.setTag("row_delete_btn");
            delIv.setOnClickListener(v -> onDelete.run());
            row.addView(delIv, new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48)));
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

        // Section 1.5: Cloud-Drive Pre-Configuration (One-tap QR Login + Manual Cookie/Token)
        CloudDriveStore.Config cloudCfg = CloudDriveStore.get().getCached();
        int cloudCount = cloudCfg.configuredCount();
        LinearLayout cloudCard = makeSectionCard(
                "网盘账号配置（支持扫码登录）",
                cloudCount > 0
                        ? ("已配置 " + cloudCount + " 项网盘凭据 · 点击下方按钮一键扫码登录或更新，自动同步至爬虫")
                        : "支持夸克 / UC / 阿里云盘 / 115 / B站一键扫码登录，免手动复制 Cookie");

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

        View qrQuickBar = buildCloudQrQuickStrip(cloudCfg, true, provider -> showCloudQrLoginDialog(provider, null));
        LinearLayout.LayoutParams qrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        qrLp.topMargin = Theme.dp(this, 10);
        cloudCard.addView(qrQuickBar, qrLp);

        Button editCloudBtn = Theme.makeChipButton(this, cloudCount > 0 ? "手动管理 / 编辑全部网盘 Cookie" : "手动填写更多网盘（百度 / 天翼 / 123）", false);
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
        settingsCustomLiveEtRef = liveEt;
        settingsCustomLiveDirty = false;
        if (!cachedCustomLiveUrl.isEmpty()) {
            suppressingCustomLiveWatcher = true;
            liveEt.setText(cachedCustomLiveUrl);
            suppressingCustomLiveWatcher = false;
        }
        liveEt.addTextChangedListener(new android.text.TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
                if (!suppressingCustomLiveWatcher) {
                    settingsCustomLiveDirty = true;
                }
            }

            @Override
            public void afterTextChanged(android.text.Editable s) {
            }
        });
        Button saveLiveBtn = Theme.makeChipButton(this, "保存", true);
        saveLiveBtn.setOnClickListener(v -> {
            final String u = extractFirstUrl(liveEt.getText().toString().trim());
            final String nextName = u.isEmpty() ? "" : (u.equals(cachedCustomLiveUrl) ? cachedCustomLiveName : "");
            hideKeyboard(liveEt);
            saveLiveBtn.setEnabled(false);
            final int saveSeq = customLiveSeq.incrementAndGet();
            // R4-01 + H16: Commit unified CustomLiveSource (custom_live_json + legacy keys) in ONE
            // FIFO-serialized SQLite transaction, updating local state & toasting ONLY on success!
            CoreBridge.saveCustomLiveSourceAsync(nextName, u, (ok, env, err) -> {
                if (activityDestroyed.get()) return;
                saveLiveBtn.setEnabled(true);
                if (!ok) {
                    Toast.makeText(MainActivity.this,
                            "保存独立直播源失败：" + (err != null ? err : "写入异常"),
                            Toast.LENGTH_SHORT).show();
                    return;
                }
                if (customLiveSeq.get() == saveSeq) {
                    cachedCustomLiveName = nextName;
                    cachedCustomLiveUrl = u;
                    settingsCustomLiveDirty = false;
                }
                Toast.makeText(MainActivity.this,
                        u.isEmpty() ? "已恢复使用仓库内置直播源" : "已保存独立直播源",
                        Toast.LENGTH_SHORT).show();
            });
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

        // Section 4: Unified LAN Push & Android Spider Bridge (single address + Save PIN + Bridge toggle!)
        // R7-01: Gate controls until initial local prefs load, then patch subtitle/toggle/untouched PIN in place!
        boolean bridgeOn = LocalProxyServer.isLanBridgeEnabled();
        String lanUrl = LocalProxyServer.getLanBaseUrl(this);
        LinearLayout lanCard = makeSectionCard(
                "局域网互联（推送与爬虫桥）",
                !initialLocalPrefsLoaded
                        ? "正在读取局域网桥接设置..."
                        : (bridgeOn
                        ? "推送与爬虫桥运行中 · 浏览器访问可推送配置/网盘 Cookie"
                        : "浏览器访问可推送配置/搜片词/网盘 Cookie，也可按需开启局域网爬虫桥"));
        settingsLanSubtitleRef = lanCard.findViewWithTag("section_subtitle");

        LinearLayout lanRow = new LinearLayout(this);
        lanRow.setOrientation(LinearLayout.HORIZONTAL);
        lanRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView lanTv = new TextView(this);
        lanTv.setText(lanUrl);
        lanTv.setTextColor(bridgeOn ? Theme.ACCENT_GREEN : Theme.ACCENT_CYAN);
        lanTv.setTextSize(13f);
        lanTv.setTypeface(Typeface.MONOSPACE);
        lanTv.setSingleLine(true);
        lanTv.setEllipsize(TextUtils.TruncateAt.END);
        settingsLanUrlTvRef = lanTv;
        lanRow.addView(lanTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        Button copyLanBtn = Theme.makeChipButton(this, "复制地址", false);
        copyLanBtn.setOnClickListener(v -> {
            try {
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("Dragonfly LAN", lanUrl));
                    Toast.makeText(this, "已复制局域网地址：" + lanUrl, Toast.LENGTH_SHORT).show();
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
        lanCard.addView(lanRow, lanLp);

        // R3-HIG-02: Give PIN EditText its own full-width row so narrow 320dp + large font screens never crush input!
        EditText pinEt = Theme.makeSecretInput(this, "桥接 PIN 码（选填）");
        settingsLanPinEtRef = pinEt;
        settingsLanPinDirty = false;
        settingsLanPinExternalConflict = false;
        settingsLanPinDraftBaseVersion = LocalProxyServer.getLanBridgeState().pinVersion;
        settingsLanPinRevealed = false;
        pinEt.addTextChangedListener(new android.text.TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
                if (!suppressingLanPinWatcher) {
                    if (!settingsLanPinDirty) {
                        settingsLanPinDraftBaseVersion = LocalProxyServer.getLanBridgeState().pinVersion;
                    }
                    settingsLanPinDirty = true;
                }
            }

            @Override
            public void afterTextChanged(android.text.Editable s) {
            }
        });
        LinearLayout.LayoutParams pEtRowLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pEtRowLp.topMargin = Theme.dp(this, 8);
        lanCard.addView(pinEt, pEtRowLp);

        Button revealPinBtn = Theme.makeChipButton(this, "显示", false);
        settingsLanRevealPinBtnRef = revealPinBtn;
        revealPinBtn.setOnClickListener(v -> {
            if (!initialLocalPrefsLoaded || settingsLanCommitInFlight) return;
            handler.removeCallbacks(remaskSettingsPinTask);
            settingsLanPinRevealed = !settingsLanPinRevealed;
            if (settingsLanPinRevealed) {
                pinEt.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                        | android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
                pinEt.setTypeface(Typeface.DEFAULT);
                if (!settingsLanPinDirty) {
                    suppressingLanPinWatcher = true;
                    pinEt.setText(LocalProxyServer.getLanBridgePin());
                    suppressingLanPinWatcher = false;
                }
                revealPinBtn.setText("隐藏");
                handler.postDelayed(() -> {
                    remaskSettingsPinTask.run();
                    revealPinBtn.setText("显示");
                }, 8000L);
            } else {
                remaskSettingsPinTask.run();
                revealPinBtn.setText("显示");
            }
        });

        Button savePinBtn = Theme.makeChipButton(this, "保存 PIN", false);
        settingsLanSavePinBtnRef = savePinBtn;
        savePinBtn.setOnClickListener(v -> {
            if (!initialLocalPrefsLoaded || lanBridgeLoadFailed || settingsLanCommitInFlight) return;
            final String typedPin = pinEt.getText().toString().trim();
            // R2-HIG-02: Blank save NEVER clears an existing PIN! Dedicated confirmed Clear PIN handles removal.
            if (typedPin.isEmpty()) {
                boolean hadPin = !LocalProxyServer.getLanBridgePin().isEmpty();
                Toast.makeText(
                        this,
                        hadPin ? "未输入新 PIN，现有 PIN 保持不变（如需移除请点击「清除 PIN」）" : "请先输入要设置的 PIN 码",
                        Toast.LENGTH_SHORT).show();
                return;
            }
            if (!settingsLanPinDirty) {
                Toast.makeText(this, "PIN 未修改，如需更新请输入新 PIN 码", Toast.LENGTH_SHORT).show();
                return;
            }
            if (settingsLanPinExternalConflict) {
                Theme.makeDarkAlert(this)
                        .setTitle("确认覆盖最新桥接 PIN")
                        .setMessage("检测到网页端刚刚更新了局域网桥接设置，确定要用当前输入的 PIN 覆盖最新设置吗？")
                        .setNegativeButton("取消", null)
                        .setPositiveButton("确认覆盖", (d, w) -> {
                            settingsLanPinExternalConflict = false;
                            commitLanBridgePatch(
                                    null,
                                    LocalProxyServer.PinPatchKind.SET,
                                    typedPin,
                                    "已保存桥接 PIN 码",
                                    "保存桥接 PIN 失败，原有设置未改变，请重试");
                        })
                        .show();
                return;
            }
            commitLanBridgePatch(
                    null,
                    LocalProxyServer.PinPatchKind.SET,
                    typedPin,
                    "已保存桥接 PIN 码",
                    "保存桥接 PIN 失败，原有设置未改变，请重试");
        });

        Button clearPinBtn = Theme.makeChipButton(this, "清除 PIN", false);
        clearPinBtn.setTextColor(Theme.ACCENT_RED);
        settingsLanClearPinBtnRef = clearPinBtn;
        clearPinBtn.setOnClickListener(v -> {
            if (!initialLocalPrefsLoaded || lanBridgeLoadFailed || settingsLanCommitInFlight || LocalProxyServer.getLanBridgePin().isEmpty()) return;
            Theme.makeDarkAlert(this)
                    .setTitle("确认清除桥接 PIN")
                    .setMessage("清除后，同一局域网内的设备将无需 PIN 即可访问本机爬虫桥。确定继续吗？")
                    .setNegativeButton("取消", null)
                    .setPositiveButton("确认清除", (d, w) -> commitLanBridgePatch(
                            null,
                            LocalProxyServer.PinPatchKind.CLEAR,
                            "",
                            "已清除桥接 PIN 码",
                            "清除桥接 PIN 失败，原有保护仍生效，请重试"))
                    .show();
        });

        Button toggleBridgeBtn = Theme.makeChipButton(this, bridgeOn ? "关闭桥接" : "开启桥接", !bridgeOn);
        settingsLanToggleBtnRef = toggleBridgeBtn;
        toggleBridgeBtn.setOnClickListener(v -> {
            if (!initialLocalPrefsLoaded || lanBridgeLoadFailed || settingsLanCommitInFlight) return;
            final boolean nextEnabled = !LocalProxyServer.isLanBridgeEnabled();
            // R4-HIG-05: Toggle ONLY patches `enabled` (ALWAYS PinPatchKind.KEEP) so a revealed old PIN
            // copy or unconfirmed draft can NEVER overwrite a newer Web PIN change!
            final boolean hasUnsavedDraft = settingsLanPinDirty && !pinEt.getText().toString().trim().isEmpty();
            String okMsg = nextEnabled ? "已开启局域网爬虫桥" : "已关闭局域网爬虫桥";
            if (hasUnsavedDraft) {
                okMsg += "（未保存的新 PIN 请另点「保存 PIN」）";
            }
            commitLanBridgePatch(
                    nextEnabled,
                    LocalProxyServer.PinPatchKind.KEEP,
                    "",
                    okMsg,
                    "保存局域网桥接状态失败，原有设置未改变，请重试");
        });

        Button retryLanBtn = Theme.makeChipButton(this, "重试读取桥接配置", true);
        retryLanBtn.setVisibility(View.GONE);
        retryLanBtn.setOnClickListener(v -> retryLoadLanBridgeState());
        settingsLanRetryBtnRef = retryLanBtn;

        // R3-HIG-02: Put PIN actions on a dedicated horizontal-scrollable row and Bridge toggle cleanly below!
        HorizontalScrollView pinActionsScroll = new HorizontalScrollView(this);
        pinActionsScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout pinActionsRow = new LinearLayout(this);
        pinActionsRow.setOrientation(LinearLayout.HORIZONTAL);
        pinActionsRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams rvBtnLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rvBtnLp.rightMargin = Theme.dp(this, 8);
        pinActionsRow.addView(revealPinBtn, rvBtnLp);
        LinearLayout.LayoutParams spBtnLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        spBtnLp.rightMargin = Theme.dp(this, 8);
        pinActionsRow.addView(savePinBtn, spBtnLp);
        pinActionsRow.addView(clearPinBtn);
        pinActionsScroll.addView(pinActionsRow);
        LinearLayout.LayoutParams pasLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pasLp.topMargin = Theme.dp(this, 8);
        lanCard.addView(pinActionsScroll, pasLp);

        LinearLayout.LayoutParams tglLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tglLp.topMargin = Theme.dp(this, 8);
        lanCard.addView(toggleBridgeBtn, tglLp);

        LinearLayout.LayoutParams rtyLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rtyLp.topMargin = Theme.dp(this, 8);
        lanCard.addView(retryLanBtn, rtyLp);
        syncLanBridgeCardInPlace();

        TextView verTv = Theme.makeMuted(this,
                "Dragonfly " + BuildConfig.VERSION_NAME + " · Media3 ExoPlayer · TVBox JAR · Rust Core",
                11.5f);
        LinearLayout.LayoutParams vLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        vLp.topMargin = Theme.dp(this, 10);
        lanCard.addView(verTv, vLp);

        LinearLayout.LayoutParams icLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        icLp.topMargin = Theme.dp(this, 14);
        box.addView(lanCard, icLp);

        // Section 4.5: Live Auto-Play Preference (persisted in SharedPreferences, synced in place on resume, R8-01!)
        LinearLayout livePrefCard = makeSectionCard(
                "直播与播放偏好",
                "控制进入电视直播页面时的默认播放行为");
        boolean initialLiveAutoPlay = ExoPlayerHolder.loadLiveAutoPlay(this);
        Button liveAutoPlayBtn = Theme.makeChipButton(
                this,
                "进入直播页自动播放：" + (initialLiveAutoPlay ? "开启" : "关闭"),
                initialLiveAutoPlay);
        settingsLiveAutoPlayBtnRef = liveAutoPlayBtn;
        liveAutoPlayBtn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
        liveAutoPlayBtn.setOnClickListener(v -> {
            boolean next = !ExoPlayerHolder.loadLiveAutoPlay(this);
            ExoPlayerHolder.saveLiveAutoPlay(this, next);
            syncLiveAutoPlayBtnInPlace();
            Toast.makeText(
                    this,
                    next ? "已开启：进入直播页自动播放" : "已关闭：进入直播页需手动点击播放",
                    Toast.LENGTH_SHORT).show();
        });
        LinearLayout.LayoutParams lapLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lapLp.topMargin = Theme.dp(this, 10);
        livePrefCard.addView(liveAutoPlayBtn, lapLp);
        LinearLayout.LayoutParams lpcLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lpcLp.topMargin = Theme.dp(this, 14);
        box.addView(livePrefCard, lpcLp);

        // Section 5: App Update (Version + 3 Parallel Download Routes + Auto-Check + Inline Check Result)
        // R6-02: Hosted in a stable container so update checks patch ONLY this card without wiping Settings drafts!
        settingsUpdateCardHostRef = new LinearLayout(this);
        settingsUpdateCardHostRef.setOrientation(LinearLayout.VERTICAL);
        settingsUpdateCardHostRef.addView(buildUpdateConfigCard(), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        LinearLayout.LayoutParams ucLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ucLp.topMargin = Theme.dp(this, 14);
        box.addView(settingsUpdateCardHostRef, ucLp);

        // HIG-57: Dynamically recalculate column cap on every layout/split-screen width change
        sv.addView(box, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL));
        sv.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or2, ob) -> {
            int availW = r - l;
            if (availW <= 0) return;
            int maxW = Theme.dp(this, 680);
            int targetW = (availW >= Theme.dp(this, 720)) ? Math.min(availW, maxW) : ViewGroup.LayoutParams.MATCH_PARENT;
            ViewGroup.LayoutParams blp = box.getLayoutParams();
            if (blp != null && blp.width != targetW) {
                blp.width = targetW;
                box.setLayoutParams(blp);
            }
        });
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

    private interface QrProviderClick {
        void onClick(CloudQrLogin.Provider provider);
    }

    private interface QrSuccessCallback {
        void onSuccess(String credential);
    }

    private View buildCloudQrQuickStrip(CloudDriveStore.Config cfg, boolean autoPersist, QrProviderClick onClick) {
        LinearLayout wrap = new LinearLayout(this);
        wrap.setOrientation(LinearLayout.VERTICAL);

        // R4-HIG-03: Distinguish standalone auto-save QR login from editor stage-into-form QR scan
        String stripHint = autoPersist
                ? "一键扫码登录（扫码确认后自动保存并同步，免手动抓包）"
                : "一键扫码填入（扫码后仅填入下方表单，点击保存后生效）";
        TextView lbl = Theme.makeMuted(this, stripHint, 12f);
        lbl.setTextColor(Theme.ACCENT_AMBER);
        wrap.addView(lbl);

        HorizontalScrollView hsv = new HorizontalScrollView(this);
        hsv.setHorizontalScrollBarEnabled(false);
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        CloudQrLogin.Provider[] providers = CloudQrLogin.Provider.values();
        for (CloudQrLogin.Provider p : providers) {
            boolean done = isCloudProviderConfigured(cfg, p);
            String label = p.shortLabel + "扫码" + (done ? " ✓" : "");
            Button btn = Theme.makeChipButton(this, label, done);
            btn.setOnClickListener(v -> onClick.onClick(p));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, Theme.dp(this, 40));
            lp.rightMargin = Theme.dp(this, 8);
            row.addView(btn, lp);
        }
        hsv.addView(row);
        LinearLayout.LayoutParams hLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hLp.topMargin = Theme.dp(this, 6);
        wrap.addView(hsv, hLp);
        return wrap;
    }

    private static boolean isCloudProviderConfigured(CloudDriveStore.Config cfg, CloudQrLogin.Provider p) {
        if (cfg == null) return false;
        switch (p) {
            case QUARK: return !cfg.quarkCookie.isEmpty();
            case UC: return !cfg.ucCookie.isEmpty();
            case ALI: return !cfg.aliToken.isEmpty() || !cfg.aliOpenToken.isEmpty();
            case PAN115: return !cfg.cookie115.isEmpty();
            case BILI: return !cfg.biliCookie.isEmpty();
            default: return false;
        }
    }

    private int cancelActiveQrTask() {
        final int nextGen;
        synchronized (qrCommitLock) {
            nextGen = qrSessionGen.incrementAndGet();
        }
        Call call = activeQrCall.getAndSet(null);
        if (call != null) {
            try {
                call.cancel();
            } catch (Throwable ignored) {
            }
        }
        Future<?> fut = activeQrFuture.getAndSet(null);
        if (fut != null) {
            fut.cancel(true);
        }
        return nextGen;
    }

    private static String sanitizeQrUiError(Throwable err) {
        if (err == null) return "网络连接异常，请稍后重试";
        return Theme.humanizeError(err.getMessage(), "网络或服务异常，请刷新二维码重试");
    }

    private boolean applyAndPersistCloudQrCredential(
            CloudQrLogin.Provider provider, String credential, int expectedGen, AtomicBoolean cancelled) {
        boolean saved;
        synchronized (qrCommitLock) {
            if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != expectedGen) {
                return false;
            }
            saved = CloudDriveStore.get().updateProviderCredential(
                    getApplicationContext(), provider, credential);
            if (!saved) {
                return false;
            }
        }
        JarLoader.get().clear();
        Models.ActiveRepo active = HybridSpiderService.get().getActiveRepo();
        if (active != null && !active.spiderJar.isEmpty()) {
            JarLoader.get().preload(getApplicationContext(), active.spiderJar);
        }
        return true;
    }

    private void showCloudQrLoginDialog(CloudQrLogin.Provider provider, QrSuccessCallback onSuccess) {
        // R2-HIG-03: Standalone Ali QR login confirms before replacing existing Ali Open Token
        if (provider == CloudQrLogin.Provider.ALI) {
            CloudDriveStore.Config existing = CloudDriveStore.get().getCached();
            if (existing.aliOpenToken != null && !existing.aliOpenToken.trim().isEmpty()) {
                Theme.makeDarkAlert(this)
                        .setTitle("确认阿里云盘扫码登录")
                        .setMessage("扫码确认后将使用新 Token 覆盖当前阿里云盘授权，并同时移除已保存的旧 Open Token。是否继续？")
                        .setNegativeButton("取消", null)
                        .setPositiveButton("继续扫码", (d, w) -> showCloudQrLoginDialogInternal(provider, onSuccess, true))
                        .show();
                return;
            }
        }
        showCloudQrLoginDialogInternal(provider, onSuccess, true);
    }

    private void showCloudQrLoginDialogInternal(
            CloudQrLogin.Provider provider, QrSuccessCallback onSuccess, final boolean autoPersist) {
        if (activityDestroyed.get() || isFinishing()) return;
        if (activeQrDialog != null && activeQrDialog.isShowing()) {
            try {
                activeQrDialog.dismiss();
            } catch (Throwable ignored) {
            }
        }
        cancelActiveQrTask();

        ScrollView outerScroll = new ScrollView(this);
        LinearLayout root = new LinearLayout(this);
        root.setGravity(Gravity.CENTER_VERTICAL);
        root.setPadding(Theme.dp(this, 18), Theme.dp(this, 14), Theme.dp(this, 18), Theme.dp(this, 14));
        outerScroll.addView(root, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Left / Top: Pure-white quiet-zone QR box
        FrameLayout qrFrame = new FrameLayout(this);
        qrFrame.setBackground(Theme.roundedRect(Color.WHITE, Theme.BORDER_HAIRLINE, 0.75f, 14f, this));
        qrFrame.setPadding(Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10));

        ImageView qrImage = new ImageView(this);
        qrImage.setScaleType(ImageView.ScaleType.FIT_CENTER);
        qrFrame.addView(qrImage, new FrameLayout.LayoutParams(Theme.dp(this, 200), Theme.dp(this, 200), Gravity.CENTER));

        ProgressBar qrLoading = new ProgressBar(this);
        qrFrame.addView(qrLoading, new FrameLayout.LayoutParams(
                Theme.dp(this, 36), Theme.dp(this, 36), Gravity.CENTER));
        root.addView(qrFrame);

        // Right / Bottom: Info, status pill, and actions
        LinearLayout info = new LinearLayout(this);
        info.setOrientation(LinearLayout.VERTICAL);

        TextView statusBadge = new TextView(this);
        statusBadge.setText("正在获取二维码...");
        statusBadge.setTextSize(12f);
        statusBadge.setTypeface(null, Typeface.BOLD);
        statusBadge.setTextColor(Theme.ACCENT_AMBER);
        statusBadge.setBackground(Theme.roundedRect(Theme.BG_PILL_ACTIVE, Theme.BORDER_ACTIVE, 0.75f, 99f, this));
        statusBadge.setPadding(Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4));
        LinearLayout.LayoutParams sbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        sbLp.bottomMargin = Theme.dp(this, 8);
        info.addView(statusBadge, sbLp);

        TextView msgTv = Theme.makeMuted(this, "请使用 " + provider.appHint + " 扫描二维码", 13.5f);
        msgTv.setTextColor(Theme.TEXT_PRIMARY);
        info.addView(msgTv);

        String singleDeviceTip = autoPersist
                ? (BuildConfig.IS_TV
                        ? ("扫码确认后自动保存 " + provider.credentialLabel + " 并热同步至爬虫，无需遥控器输入。")
                        : ("扫码确认后自动保存 " + provider.credentialLabel + "；单台手机可点「保存二维码」后在 " + provider.appHint + " 相册扫一扫。"))
                : ("扫码确认后将暂填入表单，点击「保存并同步到爬虫」后正式生效（取消保存不会修改已存凭据）。");
        TextView tipTv = Theme.makeMuted(this, singleDeviceTip, 12f);
        LinearLayout.LayoutParams tipLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tipLp.topMargin = Theme.dp(this, 6);
        tipLp.bottomMargin = Theme.dp(this, 14);
        info.addView(tipTv, tipLp);

        LinearLayout btnRow = new LinearLayout(this);
        btnRow.setOrientation(LinearLayout.HORIZONTAL);

        Button refreshBtn = Theme.makeChipButton(this, "刷新二维码", true);
        Button saveQrBtn = BuildConfig.IS_TV ? null : Theme.makeChipButton(this, "保存二维码", false);
        Button copyBtn = Theme.makeChipButton(this, "复制链接", false);
        Button closeBtn = Theme.makeChipButton(this, "关闭", false);

        addSmallMargin(btnRow, refreshBtn);
        if (saveQrBtn != null) addSmallMargin(btnRow, saveQrBtn);
        addSmallMargin(btnRow, copyBtn);
        btnRow.addView(closeBtn);

        HorizontalScrollView btnScroll = new HorizontalScrollView(this);
        btnScroll.setHorizontalScrollBarEnabled(false);
        btnScroll.addView(btnRow);
        info.addView(btnScroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        root.addView(info);

        AlertDialog dialog = Theme.makeDarkAlert(this)
                .setTitle(provider.displayName + " · 扫码登录")
                .setView(outerScroll)
                .create();
        activeQrDialog = dialog;

        Runnable applyResponsiveQrLayout = () -> {
            if (activityDestroyed.get()) return;
            int screenW = getResources().getDisplayMetrics().widthPixels;
            int screenH = getResources().getDisplayMetrics().heightPixels;
            boolean wide = BuildConfig.IS_TV || screenW > screenH;
            int qrPx = Theme.dp(this, wide ? 184 : 216);

            root.setOrientation(wide ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
            ViewGroup.LayoutParams imgLp = qrImage.getLayoutParams();
            if (imgLp != null) {
                imgLp.width = qrPx;
                imgLp.height = qrPx;
                qrImage.setLayoutParams(imgLp);
            }
            LinearLayout.LayoutParams qfLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            qfLp.gravity = Gravity.CENTER_HORIZONTAL;
            if (wide) {
                qfLp.rightMargin = Theme.dp(this, 18);
                qfLp.bottomMargin = 0;
            } else {
                qfLp.rightMargin = 0;
                qfLp.bottomMargin = Theme.dp(this, 14);
            }
            qrFrame.setLayoutParams(qfLp);

            info.setGravity(wide ? Gravity.START : Gravity.CENTER_HORIZONTAL);
            msgTv.setGravity(wide ? Gravity.START : Gravity.CENTER_HORIZONTAL);
            tipTv.setGravity(wide ? Gravity.START : Gravity.CENTER_HORIZONTAL);
            btnRow.setGravity(wide ? Gravity.START : Gravity.CENTER_HORIZONTAL);
            info.setLayoutParams(wide
                    ? new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                    : new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

            if (dialog.isShowing() && dialog.getWindow() != null) {
                int maxW = wide
                        ? Math.min(Theme.dp(this, 580), screenW - Theme.dp(this, 32))
                        : Math.min(Theme.dp(this, 420), screenW - Theme.dp(this, 32));
                dialog.getWindow().setLayout(Math.max(Theme.dp(this, 280), maxW), ViewGroup.LayoutParams.WRAP_CONTENT);
            }
        };
        activeQrLayoutUpdater = applyResponsiveQrLayout;
        applyResponsiveQrLayout.run();

        AtomicBoolean cancelled = new AtomicBoolean(false);
        AtomicReference<Bitmap> currentBmp = new AtomicReference<>(null);
        AtomicReference<String> currentQrUrl = new AtomicReference<>("");

        dialog.setOnDismissListener(d -> {
            cancelled.set(true);
            cancelActiveQrTask();
            if (activeQrDialog == dialog) activeQrDialog = null;
            if (activeQrLayoutUpdater == applyResponsiveQrLayout) activeQrLayoutUpdater = null;
        });
        closeBtn.setOnClickListener(v -> dialog.dismiss());

        copyBtn.setOnClickListener(v -> {
            String url = currentQrUrl.get();
            if (url == null || url.isEmpty()) {
                Toast.makeText(this, "二维码尚未就绪", Toast.LENGTH_SHORT).show();
                return;
            }
            ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
            if (cm != null) {
                cm.setPrimaryClip(ClipData.newPlainText(provider.displayName + "扫码链接", url));
                Toast.makeText(this, "已复制扫码登录链接", Toast.LENGTH_SHORT).show();
            }
        });

        if (saveQrBtn != null) {
            saveQrBtn.setOnClickListener(v -> {
                Bitmap bmp = currentBmp.get();
                if (bmp == null) {
                    Toast.makeText(this, "二维码尚未就绪", Toast.LENGTH_SHORT).show();
                    return;
                }
                qrExecutor.submit(() -> {
                    boolean ok = saveQrBitmapToGallery(provider, bmp);
                    handler.post(() -> {
                        if (activityDestroyed.get()) return;
                        Toast.makeText(
                                this,
                                ok ? ("已保存二维码至相册，可打开 " + provider.appHint + " 扫一扫 -> 相册识别")
                                        : "保存二维码失败，请改用另一台设备扫码或复制链接",
                                Toast.LENGTH_LONG).show();
                    });
                });
            });
        }

        Runnable startFlow = () -> {
            if (activityDestroyed.get() || cancelled.get()) return;
            final int myGen = cancelActiveQrTask();
            currentBmp.set(null);
            currentQrUrl.set("");
            qrImage.setImageBitmap(null);
            qrLoading.setVisibility(View.VISIBLE);
            statusBadge.setText("正在获取二维码...");
            statusBadge.setTextColor(Theme.ACCENT_AMBER);
            msgTv.setText("正在向 " + provider.displayName + " 申请登录二维码...");

            Future<?> future = qrExecutor.submit(() -> {
                try {
                    CloudQrLogin.Session session = CloudQrLogin.startSession(provider, activeQrCall);
                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                    Bitmap bmp = QrBitmap.generate(session.qrContent, 512);
                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;

                    currentBmp.set(bmp);
                    currentQrUrl.set(session.qrContent);
                    handler.post(() -> {
                        if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                        qrLoading.setVisibility(View.GONE);
                        qrImage.setImageBitmap(bmp);
                        statusBadge.setText("等待扫码");
                        statusBadge.setTextColor(Theme.ACCENT_AMBER);
                        msgTv.setText("请使用 " + provider.appHint + " 扫描二维码");
                    });

                    long pollSleepMs = provider == CloudQrLogin.Provider.PAN115 ? 800L : 2000L;
                    int transientErrs = 0;
                    for (int i = 0; i < 90; i++) {
                        try {
                            Thread.sleep(pollSleepMs);
                        } catch (InterruptedException ignored) {
                            return;
                        }
                        if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                        if (session.isExpiredByClock()) {
                            handler.post(() -> {
                                if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                statusBadge.setText("已过期");
                                statusBadge.setTextColor(Theme.ACCENT_RED);
                                msgTv.setText("二维码已过期，请点击「刷新二维码」重新生成");
                            });
                            return;
                        }

                        try {
                            CloudQrLogin.PollResult res = CloudQrLogin.pollOnce(session, activeQrCall);
                            if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                            transientErrs = 0;
                            if (res.status == CloudQrLogin.PollStatus.WAITING) {
                                continue;
                            }
                            if (res.status == CloudQrLogin.PollStatus.SCANNED) {
                                handler.post(() -> {
                                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                    statusBadge.setText("已扫码 · 请在手机端确认");
                                    statusBadge.setTextColor(0xFFFBBF24);
                                    msgTv.setText("已扫描二维码，请在 " + provider.appHint + " 点击「确认登录」");
                                });
                                continue;
                            }
                            if (res.status == CloudQrLogin.PollStatus.EXPIRED
                                    || res.status == CloudQrLogin.PollStatus.CANCELLED) {
                                String expiredMsg = res.status == CloudQrLogin.PollStatus.CANCELLED
                                        ? "已在手机端取消授权，请点击「刷新二维码」重试"
                                        : "二维码已过期，请点击「刷新二维码」重新生成";
                                handler.post(() -> {
                                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                    statusBadge.setText(res.status == CloudQrLogin.PollStatus.CANCELLED ? "已取消" : "已过期");
                                    statusBadge.setTextColor(Theme.ACCENT_RED);
                                    msgTv.setText(expiredMsg);
                                });
                                return;
                            }
                            if (res.status == CloudQrLogin.PollStatus.CONFIRMED) {
                                if (autoPersist) {
                                    boolean saved = applyAndPersistCloudQrCredential(
                                            provider, res.credential, myGen, cancelled);
                                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                    if (!saved) {
                                        handler.post(() -> {
                                            if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                            statusBadge.setText("保存失败");
                                            statusBadge.setTextColor(Theme.ACCENT_RED);
                                            msgTv.setText("扫码已确认，但本地写入失败，请点击「刷新二维码」重试");
                                        });
                                        return;
                                    }
                                }
                                String hint = !res.accountHint.isEmpty() ? ("（" + res.accountHint + "）") : "";
                                String okMsg = autoPersist
                                        ? (provider.displayName + "扫码登录成功" + hint + "，已自动保存并同步到爬虫")
                                        : (provider.displayName + "扫码成功" + hint + "，已填入表单（点击保存后生效）");
                                handler.post(() -> {
                                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                    statusBadge.setText(autoPersist ? "登录成功 · 已自动保存" : "扫码成功 · 待保存");
                                    statusBadge.setTextColor(Theme.ACCENT_GREEN);
                                    msgTv.setText(okMsg);
                                    if (onSuccess != null) {
                                        onSuccess.onSuccess(res.credential);
                                    }
                                    if (autoPersist && activeTab == TAB_CONFIG) {
                                        renderActiveTab();
                                    }
                                    Toast.makeText(this, okMsg, Toast.LENGTH_LONG).show();
                                    handler.postDelayed(() -> {
                                        if (!activityDestroyed.get() && !cancelled.get()
                                                && qrSessionGen.get() == myGen && dialog.isShowing()) {
                                            dialog.dismiss();
                                        }
                                    }, 900);
                                });
                                return;
                            }
                        } catch (Exception pollErr) {
                            if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                            transientErrs++;
                            if (transientErrs >= 4) {
                                String errMsg = sanitizeQrUiError(pollErr);
                                handler.post(() -> {
                                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                                    statusBadge.setText("轮询失败");
                                    statusBadge.setTextColor(Theme.ACCENT_RED);
                                    msgTv.setText("状态轮询中断：" + errMsg);
                                });
                                return;
                            }
                        }
                    }

                    handler.post(() -> {
                        if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                        statusBadge.setText("已超时");
                        statusBadge.setTextColor(Theme.ACCENT_RED);
                        msgTv.setText("扫码等待超时，请点击「刷新二维码」重新生成");
                    });
                } catch (Exception e) {
                    if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                    String errMsg = sanitizeQrUiError(e);
                    handler.post(() -> {
                        if (activityDestroyed.get() || cancelled.get() || qrSessionGen.get() != myGen) return;
                        qrLoading.setVisibility(View.GONE);
                        statusBadge.setText("获取失败");
                        statusBadge.setTextColor(Theme.ACCENT_RED);
                        msgTv.setText("二维码申请失败：" + errMsg);
                    });
                }
            });
            activeQrFuture.set(future);
        };

        refreshBtn.setOnClickListener(v -> startFlow.run());
        dialog.show();
        applyResponsiveQrLayout.run();
        if (BuildConfig.IS_TV) {
            refreshBtn.requestFocus();
        }
        startFlow.run();
    }

    private boolean saveQrBitmapToGallery(CloudQrLogin.Provider provider, Bitmap bmp) {
        String filename = "Dragonfly_" + provider.id + "_qr_" + System.currentTimeMillis() + ".png";
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                ContentValues values = new ContentValues();
                values.put(MediaStore.Images.Media.DISPLAY_NAME, filename);
                values.put(MediaStore.Images.Media.MIME_TYPE, "image/png");
                values.put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/Dragonfly");
                values.put(MediaStore.Images.Media.IS_PENDING, 1);
                Uri uri = getContentResolver().insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values);
                if (uri == null) return false;
                boolean published = false;
                try {
                    boolean written = false;
                    try (OutputStream os = getContentResolver().openOutputStream(uri)) {
                        if (os != null) {
                            written = bmp.compress(Bitmap.CompressFormat.PNG, 100, os);
                        }
                    }
                    if (!written) {
                        return false;
                    }
                    ContentValues done = new ContentValues();
                    done.put(MediaStore.Images.Media.IS_PENDING, 0);
                    int updated = getContentResolver().update(uri, done, null, null);
                    published = (updated > 0);
                    return published;
                } finally {
                    if (!published) {
                        try {
                            getContentResolver().delete(uri, null, null);
                        } catch (Throwable ignored) {
                        }
                    }
                }
            } else {
                File dir = null;
                boolean canWritePublic = Build.VERSION.SDK_INT < Build.VERSION_CODES.M
                        || ContextCompat.checkSelfPermission(this, Manifest.permission.WRITE_EXTERNAL_STORAGE)
                        == PackageManager.PERMISSION_GRANTED;
                if (canWritePublic) {
                    File pub = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES);
                    if (pub != null) {
                        File sub = new File(pub, "Dragonfly");
                        if (sub.exists() || sub.mkdirs()) {
                            dir = sub;
                        }
                    }
                }
                if (dir == null) {
                    dir = getExternalFilesDir(Environment.DIRECTORY_PICTURES);
                }
                if (dir == null) dir = getFilesDir();
                if (!dir.exists()) //noinspection ResultOfMethodCallIgnored
                    dir.mkdirs();
                File outFile = new File(dir, filename);
                boolean ok;
                try (FileOutputStream fos = new FileOutputStream(outFile)) {
                    ok = bmp.compress(Bitmap.CompressFormat.PNG, 100, fos);
                }
                if (ok) {
                    MediaScannerConnection.scanFile(
                            getApplicationContext(),
                            new String[]{outFile.getAbsolutePath()},
                            new String[]{"image/png"},
                            null);
                } else if (outFile.exists()) {
                    //noinspection ResultOfMethodCallIgnored
                    outFile.delete();
                }
                return ok;
            }
        } catch (Throwable ignored) {
            return false;
        }
    }

    private void showCloudDriveEditor() {
        CloudDriveStore.Config cur = CloudDriveStore.get().getCached();
        LinearLayout wrapper = new LinearLayout(this);
        wrapper.setOrientation(LinearLayout.VERTICAL);

        ScrollView sv = new ScrollView(this);
        LinearLayout form = new LinearLayout(this);
        form.setOrientation(LinearLayout.VERTICAL);

        final java.util.HashSet<EditText> explicitCleared = new java.util.HashSet<>();
        final java.util.LinkedHashMap<EditText, String> fieldDisplayNames = new java.util.LinkedHashMap<>();
        final java.util.LinkedHashMap<EditText, Runnable> fieldClearResetters = new java.util.LinkedHashMap<>();

        EditText quarkEt = addCloudField(form, "夸克网盘 Cookie（最常用，含 __pus / __kp）", cur.quarkCookie, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText ucEt = addCloudField(form, "UC 网盘 Cookie（含 __pus / kps）", cur.ucCookie, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText aliEt = addCloudField(form, "阿里云盘 32位 Refresh Token", cur.aliToken, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText aliOpenEt = addCloudField(form, "阿里云盘 Open Token（280位，选填）", cur.aliOpenToken, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText c115Et = addCloudField(form, "115 网盘 Cookie（UID / CID / SEID）", cur.cookie115, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText baiduEt = addCloudField(form, "百度网盘 Cookie（BDUSS）", cur.baiduCookie, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText tianyiEt = addCloudField(form, "天翼云盘 Cookie", cur.tianyiCookie, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText c123Et = addCloudField(form, "123 云盘 Cookie / Token", cur.cookie123, explicitCleared, fieldDisplayNames, fieldClearResetters);
        EditText biliEt = addCloudField(form, "哔哩哔哩 Cookie（解锁高画质）", cur.biliCookie, explicitCleared, fieldDisplayNames, fieldClearResetters);

        sv.addView(form);

        // R2-HIG-03 + R4-HIG-03: Inside Cloud Drive editor, QR scan stages credentials into form (autoPersist=false)
        // with matching strip copy so canceling the editor or Save confirmation leaves existing disk credentials untouched!
        View pinnedQrStrip = buildCloudQrQuickStrip(cur, false, provider -> showCloudQrLoginDialogInternal(provider, cred -> {
            switch (provider) {
                case QUARK: quarkEt.setText(cred); break;
                case UC: ucEt.setText(cred); break;
                case ALI:
                    aliEt.setText(cred);
                    Runnable markAliOpenClear = fieldClearResetters.get(aliOpenEt);
                    if (markAliOpenClear != null) {
                        markAliOpenClear.run();
                    } else {
                        aliOpenEt.setText("");
                        explicitCleared.add(aliOpenEt);
                    }
                    break;
                case PAN115: c115Et.setText(cred); break;
                case BILI: biliEt.setText(cred); break;
            }
        }, false));

        if (BuildConfig.IS_TV) {
            LinearLayout tvTop = new LinearLayout(this);
            tvTop.setOrientation(LinearLayout.VERTICAL);
            tvTop.addView(pinnedQrStrip);

            LinearLayout tvTip = new LinearLayout(this);
            tvTip.setOrientation(LinearLayout.VERTICAL);
            tvTip.setBackground(Theme.roundedRect(Theme.BG_PILL_ACTIVE, Theme.BORDER_ACTIVE, 0.8f, 12f, this));
            tvTip.setPadding(Theme.dp(this, 12), Theme.dp(this, 8), Theme.dp(this, 12), Theme.dp(this, 8));
            String lanUrl = LocalProxyServer.getLanBaseUrl(this);
            TextView tipSub = Theme.makeMuted(this, "其他网盘（百度/天翼/123）可用手机访问 " + lanUrl + " 局域网粘贴推送", 11.5f);
            tipSub.setTextColor(Theme.TEXT_PRIMARY);
            tvTip.addView(tipSub);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.topMargin = Theme.dp(this, 8);
            tlp.bottomMargin = Theme.dp(this, 8);
            tvTop.addView(tvTip, tlp);
            wrapper.addView(tvTop);
        }

        LinearLayout footer = new LinearLayout(this);
        footer.setOrientation(LinearLayout.HORIZONTAL);
        Button clearBtn = Theme.makeChipButton(this, "清空全部", false);
        clearBtn.setTextColor(Theme.ACCENT_RED);
        Button saveBtn = Theme.makePrimaryButton(this, "保存并同步到爬虫");
        footer.addView(clearBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 2f);
        slp.leftMargin = Theme.dp(this, 10);
        footer.addView(saveBtn, slp);

        final android.app.Dialog dialog;
        if (BuildConfig.IS_TV) {
            int tvFormH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.36f);
            wrapper.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, tvFormH));
            LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            flp.topMargin = Theme.dp(this, 10);
            wrapper.addView(footer, flp);
            wrapper.setPadding(Theme.dp(this, 16), Theme.dp(this, 10), Theme.dp(this, 16), Theme.dp(this, 10));
            dialog = Theme.makeDarkAlert(this)
                    .setTitle("网盘账号预配置（支持扫码登录）")
                    .setView(wrapper)
                    .create();
        } else {
            dialog = Theme.makeDarkSheet(this, "网盘账号预配置", pinnedQrStrip, sv, footer);
        }

        final Runnable[] doCommitSave = new Runnable[1];
        doCommitSave[0] = () -> {
            CloudDriveStore.Config next = new CloudDriveStore.Config();
            next.quarkCookie = resolveMaskedSecret(quarkEt, cur.quarkCookie, explicitCleared);
            next.ucCookie = resolveMaskedSecret(ucEt, cur.ucCookie, explicitCleared);
            next.aliToken = resolveMaskedSecret(aliEt, cur.aliToken, explicitCleared);
            next.aliOpenToken = resolveMaskedSecret(aliOpenEt, cur.aliOpenToken, explicitCleared);
            next.cookie115 = resolveMaskedSecret(c115Et, cur.cookie115, explicitCleared);
            next.baiduCookie = resolveMaskedSecret(baiduEt, cur.baiduCookie, explicitCleared);
            next.tianyiCookie = resolveMaskedSecret(tianyiEt, cur.tianyiCookie, explicitCleared);
            next.cookie123 = resolveMaskedSecret(c123Et, cur.cookie123, explicitCleared);
            next.biliCookie = resolveMaskedSecret(biliEt, cur.biliCookie, explicitCleared);
            dialog.dismiss();
            new Thread(() -> {
                boolean saved = CloudDriveStore.get().save(getApplicationContext(), next);
                if (!saved) {
                    handler.post(() -> {
                        if (!activityDestroyed.get()) {
                            Toast.makeText(this, "保存网盘凭据失败，请重试", Toast.LENGTH_LONG).show();
                        }
                    });
                    return;
                }
                JarLoader.get().clear();
                Models.ActiveRepo active = HybridSpiderService.get().getActiveRepo();
                if (active != null && !active.spiderJar.isEmpty()) {
                    JarLoader.get().preload(getApplicationContext(), active.spiderJar);
                }
                handler.post(() -> {
                    if (activityDestroyed.get()) return;
                    Toast.makeText(this, "已保存 " + next.configuredCount() + " 项网盘凭据并热同步到爬虫", Toast.LENGTH_SHORT).show();
                    if (activeTab == TAB_CONFIG) renderActiveTab();
                });
            }).start();
        };

        clearBtn.setOnClickListener(v -> {
            // R2-HIG-03: Clearing all configured credentials lists items and requires explicit confirmation
            java.util.List<String> namesToClear = new java.util.ArrayList<>();
            for (java.util.Map.Entry<EditText, Runnable> e : fieldClearResetters.entrySet()) {
                String dn = fieldDisplayNames.get(e.getKey());
                if (dn != null) namesToClear.add("· " + dn);
            }
            if (namesToClear.isEmpty()) {
                Toast.makeText(this, "当前没有已保存的网盘凭据", Toast.LENGTH_SHORT).show();
                return;
            }
            Theme.makeDarkAlert(this)
                    .setTitle("标记清空全部网盘凭据")
                    .setMessage("以下已配置项将被标记为清除（点击保存后生效）：\n" + TextUtils.join("\n", namesToClear))
                    .setNegativeButton("取消", null)
                    .setPositiveButton("标记清空", (d, w) -> {
                        for (Runnable mark : fieldClearResetters.values()) {
                            mark.run();
                        }
                        Toast.makeText(this, "已标记清除全部已配置项，点击保存后生效", Toast.LENGTH_SHORT).show();
                    })
                    .show();
        });

        saveBtn.setOnClickListener(v -> {
            // R2-HIG-03: Confirm exact list of explicitly cleared credentials before committing
            java.util.List<String> clearedNames = new java.util.ArrayList<>();
            for (EditText et : explicitCleared) {
                if (et.getText().toString().trim().isEmpty()) {
                    String dn = fieldDisplayNames.get(et);
                    if (dn != null) clearedNames.add("· " + dn);
                }
            }
            if (!clearedNames.isEmpty()) {
                Theme.makeDarkAlert(this)
                        .setTitle("确认清除所选网盘凭据")
                        .setMessage("保存后将移除以下已配置凭据：\n" + TextUtils.join("\n", clearedNames))
                        .setNegativeButton("取消", null)
                        .setPositiveButton("确认保存", (d, w) -> doCommitSave[0].run())
                        .show();
            } else {
                doCommitSave[0].run();
            }
        });

        dialog.show();
    }

    /** R2-HIG-03: Blank input ALWAYS preserves existing credential unless explicitly marked for clear. */
    private String resolveMaskedSecret(EditText et, String existing, java.util.Set<EditText> explicitCleared) {
        String typed = et.getText().toString().trim();
        if (!typed.isEmpty()) return typed;
        if (explicitCleared.contains(et)) return "";
        return existing != null ? existing : "";
    }

    /** HIG-54 + R2-HIG-03: Masks cloud credentials by default; separates "keep when blank" from explicit per-field Clear. */
    private EditText addCloudField(
            LinearLayout parent,
            String label,
            String initialValue,
            java.util.Set<EditText> explicitCleared,
            java.util.Map<EditText, String> fieldDisplayNames,
            java.util.Map<EditText, Runnable> fieldClearResetters) {
        boolean configured = initialValue != null && !initialValue.trim().isEmpty();
        String shortLabel = label.split("（")[0];
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView lbl = Theme.makeMuted(this, label + (configured ? " · 已配置" : ""), 12f);
        lbl.setTextColor(configured ? Theme.ACCENT_GREEN : Theme.TEXT_SECONDARY);
        header.addView(lbl, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        String defaultHint = configured
                ? "已配置（留空保持不变，输入新值可覆盖）"
                : ("粘贴 " + shortLabel);
        EditText et = Theme.makeSecretInput(this, defaultHint);
        et.setTag(Boolean.FALSE);
        final boolean[] programmatic = new boolean[]{false};
        final boolean[] revealed = new boolean[]{false};
        Button clearFieldBtn = configured ? Theme.makeChipButton(this, "清除", false) : null;
        if (clearFieldBtn != null) {
            clearFieldBtn.setTextSize(11.5f);
            clearFieldBtn.setTextColor(Theme.ACCENT_RED);
        }
        et.addTextChangedListener(new android.text.TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {
                if (!programmatic[0]) {
                    et.setTag(Boolean.TRUE);
                    // R2-HIG-03: Typing a replacement cancels pending Clear; deleting back to empty keeps existing!
                    if (s != null && s.toString().trim().length() > 0 && explicitCleared.remove(et)) {
                        lbl.setText(label + (configured ? " · 已配置" : ""));
                        lbl.setTextColor(configured ? Theme.ACCENT_GREEN : Theme.TEXT_SECONDARY);
                        et.setHint(defaultHint);
                        if (clearFieldBtn != null) clearFieldBtn.setText("清除");
                    }
                }
            }
            @Override public void afterTextChanged(android.text.Editable s) {}
        });

        Button revealBtn = Theme.makeChipButton(this, "显示", false);
        revealBtn.setTextSize(11.5f);
        final Runnable remask = () -> {
            revealed[0] = false;
            et.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                    | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
            et.setTypeface(Typeface.DEFAULT);
            if (!Boolean.TRUE.equals(et.getTag())) {
                programmatic[0] = true;
                et.setText("");
                programmatic[0] = false;
            }
            revealBtn.setText("显示");
        };
        revealBtn.setOnClickListener(v -> {
            handler.removeCallbacks(remask);
            if (!revealed[0]) {
                revealed[0] = true;
                et.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                        | android.text.InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
                et.setTypeface(Typeface.DEFAULT);
                if (!Boolean.TRUE.equals(et.getTag()) && configured && !explicitCleared.contains(et)) {
                    programmatic[0] = true;
                    et.setText(initialValue);
                    programmatic[0] = false;
                }
                revealBtn.setText("隐藏");
                handler.postDelayed(remask, 8000L);
            } else {
                remask.run();
            }
        });
        header.addView(revealBtn);

        if (clearFieldBtn != null) {
            fieldDisplayNames.put(et, shortLabel);
            Runnable markCleared = () -> {
                explicitCleared.add(et);
                remask.run();
                programmatic[0] = true;
                et.setText("");
                programmatic[0] = false;
                et.setHint("已标记清除（点击保存后移除）");
                lbl.setText(label + " · 将清除");
                lbl.setTextColor(Theme.ACCENT_RED);
                clearFieldBtn.setText("撤销");
            };
            fieldClearResetters.put(et, markCleared);
            clearFieldBtn.setOnClickListener(v -> {
                if (explicitCleared.contains(et)) {
                    explicitCleared.remove(et);
                    et.setHint(defaultHint);
                    lbl.setText(label + " · 已配置");
                    lbl.setTextColor(Theme.ACCENT_GREEN);
                    clearFieldBtn.setText("清除");
                } else {
                    markCleared.run();
                }
            });
            LinearLayout.LayoutParams cfbLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            cfbLp.leftMargin = Theme.dp(this, 6);
            header.addView(clearFieldBtn, cfbLp);
        }

        LinearLayout.LayoutParams lLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lLp.topMargin = Theme.dp(this, 8);
        parent.addView(header, lLp);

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
        sub.setTag("section_subtitle");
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

    // -------------------------------------------------------------------------
    // In-App Update Engine UI (Settings Card + Silent Check + Update Dialog)
    // -------------------------------------------------------------------------

    private interface RouteSelectCallback {
        void onRouteSelected(String route);
    }

    private static final class RouteSelectorHolder {
        final LinearLayout container;
        final List<Button> buttons;
        final TextView descriptionView;
        String selectedRoute;

        RouteSelectorHolder(LinearLayout container, List<Button> buttons, TextView descriptionView, String initialRoute) {
            this.container = container;
            this.buttons = buttons;
            this.descriptionView = descriptionView;
            this.selectedRoute = AppUpdater.normalizeRoute(initialRoute);
        }

        void updateSelection(Context ctx, String route) {
            selectedRoute = AppUpdater.normalizeRoute(route);
            for (int i = 0; i < AppUpdater.ALL_ROUTES.length && i < buttons.size(); i++) {
                String r = AppUpdater.ALL_ROUTES[i];
                boolean active = r.equals(selectedRoute);
                Button b = buttons.get(i);
                b.setText((active ? "● " : "○ ") + AppUpdater.routeTitle(r));
                Theme.styleChip(ctx, b, active);
            }
            descriptionView.setText(AppUpdater.routeDescription(selectedRoute));
        }

        void setEnabled(boolean enabled) {
            for (Button b : buttons) {
                b.setEnabled(enabled);
                b.setFocusable(enabled);
                b.setAlpha(enabled ? 1.0f : 0.48f);
            }
        }
    }

    private RouteSelectorHolder buildUpdateRouteSelector(String initialRoute, RouteSelectCallback onSelected) {
        LinearLayout wrap = new LinearLayout(this);
        wrap.setOrientation(LinearLayout.VERTICAL);

        TextView label = Theme.makeTitle(this, "安装包下载线路", 13.5f);
        wrap.addView(label);

        boolean horizontal = BuildConfig.IS_TV || Theme.screenWidthDp(this) >= 560;
        LinearLayout optionsBox = new LinearLayout(this);
        optionsBox.setOrientation(horizontal ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);

        String normInitial = AppUpdater.normalizeRoute(initialRoute);
        List<Button> buttons = new ArrayList<>();
        TextView descTv = Theme.makeMuted(this, AppUpdater.routeDescription(normInitial), 12f);
        RouteSelectorHolder holder = new RouteSelectorHolder(wrap, buttons, descTv, normInitial);

        for (int i = 0; i < AppUpdater.ALL_ROUTES.length; i++) {
            final String route = AppUpdater.ALL_ROUTES[i];
            boolean active = route.equals(normInitial);
            Button btn = Theme.makeChipButton(this, (active ? "● " : "○ ") + AppUpdater.routeTitle(route), active);
            if (!horizontal) {
                btn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
            }
            btn.setOnClickListener(v -> {
                if (route.equals(holder.selectedRoute)) return;
                holder.updateSelection(this, route);
                if (onSelected != null) {
                    onSelected.onRouteSelected(route);
                }
            });
            LinearLayout.LayoutParams lp = horizontal
                    ? new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                    : new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            if (horizontal && i > 0) {
                lp.leftMargin = Theme.dp(this, 8);
            } else if (!horizontal && i > 0) {
                lp.topMargin = Theme.dp(this, 6);
            }
            optionsBox.addView(btn, lp);
            buttons.add(btn);
        }

        LinearLayout.LayoutParams optLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        optLp.topMargin = Theme.dp(this, 8);
        wrap.addView(optionsBox, optLp);

        descTv.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_HAIRLINE, 0.6f, 10f, this));
        descTv.setPadding(Theme.dp(this, 10), Theme.dp(this, 7), Theme.dp(this, 10), Theme.dp(this, 7));
        LinearLayout.LayoutParams dLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        dLp.topMargin = Theme.dp(this, 8);
        wrap.addView(descTv, dLp);

        return holder;
    }

    private LinearLayout buildUpdateConfigCard() {
        String edition = BuildConfig.IS_TV ? "（TV 通用版）" : "（移动版）";
        LinearLayout card = makeSectionCard(
                "应用更新",
                "支持三线路并行选择与自动回退，安装包全程校验 SHA-256 完整性");

        // Version + optional "发现新版本" pill row
        LinearLayout verRow = new LinearLayout(this);
        verRow.setOrientation(LinearLayout.HORIZONTAL);
        verRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView curVerTv = Theme.makeTitle(this, "当前版本：v" + BuildConfig.VERSION_NAME + edition, 13.5f);
        curVerTv.setTextColor(Theme.TEXT_SECONDARY);
        verRow.addView(curVerTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (cachedUpdateCheck != null && cachedUpdateCheck.hasUpdate) {
            TextView newPill = new TextView(this);
            newPill.setText("发现新版本 v" + cachedUpdateCheck.latestVersion);
            newPill.setTextColor(Theme.ACCENT_AMBER);
            newPill.setTextSize(11.5f);
            newPill.setTypeface(Typeface.DEFAULT_BOLD);
            newPill.setFocusable(true);
            newPill.setClickable(true);
            newPill.setBackground(Theme.focusableCardBg(this, Theme.BG_PILL_ACTIVE, true, 12f));
            newPill.setPadding(Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4));
            newPill.setOnClickListener(v -> showUpdateDialog(cachedUpdateCheck));
            verRow.addView(newPill);
        }
        LinearLayout.LayoutParams vrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        vrLp.topMargin = Theme.dp(this, 10);
        card.addView(verRow, vrLp);

        // 3 parallel selectable download routes (locked while initial prefs load or a download is active, R5-01)
        RouteSelectorHolder routeSelector = buildUpdateRouteSelector(cachedUpdatePrefs.downloadRoute, route -> {
            if (!initialUpdatePrefsLoaded) return;
            invalidateInFlightUpdateCheck();
            AppUpdater.UpdatePrefs next = cachedUpdatePrefs.withRoute(route);
            cachedUpdatePrefs = next;
            persistUpdatePrefsAsync(next, "已切换下载线路：" + AppUpdater.routeShortName(route));
        });
        inlineRouteSelectorRef = routeSelector;
        if (!initialUpdatePrefsLoaded || !sharedUpdateTaskTerminal) {
            routeSelector.setEnabled(false);
        }
        LinearLayout.LayoutParams rsLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rsLp.topMargin = Theme.dp(this, 12);
        card.addView(routeSelector.container, rsLp);

        // Auto-check toggle
        Button autoCheckBtn = Theme.makeChipButton(
                this,
                "启动自动检查更新：" + (cachedUpdatePrefs.autoCheck ? "开启" : "关闭"),
                cachedUpdatePrefs.autoCheck);
        autoCheckBtn.setTag("upd_auto_toggle");
        autoCheckBtn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
        autoCheckBtn.setEnabled(initialUpdatePrefsLoaded);
        autoCheckBtn.setOnClickListener(v -> {
            if (!initialUpdatePrefsLoaded) return;
            AppUpdater.UpdatePrefs next = cachedUpdatePrefs.withAutoCheck(!cachedUpdatePrefs.autoCheck);
            cachedUpdatePrefs = next;
            autoCheckBtn.setText("启动自动检查更新：" + (next.autoCheck ? "开启" : "关闭"));
            Theme.styleChip(this, autoCheckBtn, next.autoCheck);
            persistUpdatePrefsAsync(next, next.autoCheck ? "已开启启动自动检查更新" : "已关闭启动自动检查更新");
        });
        LinearLayout.LayoutParams acLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        acLp.topMargin = Theme.dp(this, 10);
        card.addView(autoCheckBtn, acLp);

        // Inline HIG Software Update status / result panel (H05 mutually exclusive states, M01 inline download)
        if (updateCheckInFlight) {
            TextView checkingBox = Theme.makeMuted(
                    this,
                    "正在通过 " + AppUpdater.routeShortName(cachedUpdatePrefs.downloadRoute) + " 检查最新版本...",
                    12.5f);
            checkingBox.setTextColor(Theme.ACCENT_AMBER_SOFT);
            checkingBox.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_HAIRLINE, 0.7f, 10f, this));
            checkingBox.setPadding(Theme.dp(this, 12), Theme.dp(this, 9), Theme.dp(this, 12), Theme.dp(this, 9));
            LinearLayout.LayoutParams cbLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            cbLp.topMargin = Theme.dp(this, 10);
            card.addView(checkingBox, cbLp);
        } else if (lastUpdateCheckError != null && !lastUpdateCheckError.isEmpty()) {
            TextView errBox = Theme.makeMuted(this, "检查更新失败：" + lastUpdateCheckError, 12.5f);
            errBox.setTextColor(0xFFFCA5A5);
            errBox.setBackground(Theme.roundedRect(0x24EF4444, 0x66EF4444, 0.7f, 10f, this));
            errBox.setPadding(Theme.dp(this, 12), Theme.dp(this, 9), Theme.dp(this, 12), Theme.dp(this, 9));
            LinearLayout.LayoutParams ebLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            ebLp.topMargin = Theme.dp(this, 10);
            card.addView(errBox, ebLp);
        } else if (cachedUpdateCheck != null && !cachedUpdateCheck.hasUpdate) {
            TextView upToDateBox = Theme.makeTitle(
                    this,
                    "✓ 当前已是最新版本 v" + cachedUpdateCheck.currentVersion
                            + "（经由 " + AppUpdater.routeShortName(cachedUpdateCheck.resolvedRoute) + " 检查）",
                    12.5f);
            upToDateBox.setTextColor(0xFF38D9C0);
            upToDateBox.setBackground(Theme.roundedRect(0x2010B981, 0x6610B981, 0.7f, 10f, this));
            upToDateBox.setPadding(Theme.dp(this, 12), Theme.dp(this, 9), Theme.dp(this, 12), Theme.dp(this, 9));
            LinearLayout.LayoutParams ubLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            ubLp.topMargin = Theme.dp(this, 10);
            card.addView(upToDateBox, ubLp);
        } else if (cachedUpdateCheck != null && cachedUpdateCheck.hasUpdate) {
            LinearLayout inlineAvail = new LinearLayout(this);
            inlineAvail.setOrientation(LinearLayout.VERTICAL);
            inlineAvail.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_ACTIVE, 0.75f, 10f, this));
            inlineAvail.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 12), Theme.dp(this, 10));

            String pubDate = AppUpdater.formatPublishedDate(cachedUpdateCheck.publishedAt);
            String hdr = "发现新版本：v" + cachedUpdateCheck.currentVersion + " → v" + cachedUpdateCheck.latestVersion
                    + (!pubDate.isEmpty() ? "  ·  " + pubDate : "");
            TextView availTitle = Theme.makeTitle(this, hdr, 13f);
            availTitle.setTextColor(Theme.ACCENT_AMBER_SOFT);
            Theme.applyTabularNums(availTitle);
            inlineAvail.addView(availTitle);

            if (cachedUpdateCheck.asset != null) {
                String sz = cachedUpdateCheck.asset.size > 0L
                        ? " (" + AppUpdater.formatBytes(cachedUpdateCheck.asset.size) + ")"
                        : "";
                TextView assetTv = Theme.makeMuted(
                        this,
                        cachedUpdateCheck.asset.name + sz + " · 检查线路："
                                + AppUpdater.routeShortName(cachedUpdateCheck.resolvedRoute),
                        11.5f);
                LinearLayout.LayoutParams atLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                atLp.topMargin = Theme.dp(this, 4);
                inlineAvail.addView(assetTv, atLp);
            }

            if (!cachedUpdateCheck.canDirectDownload
                    || cachedUpdateCheck.asset == null
                    || cachedUpdateCheck.asset.sha256 == null
                    || cachedUpdateCheck.asset.sha256.trim().isEmpty()) {
                TextView warnTv = Theme.makeMuted(
                        this,
                        "未检测到官方 SHA-256 校验清单，为保障安全请前往 GitHub 官方发布页下载核验。",
                        11.5f);
                warnTv.setTextColor(Theme.ACCENT_AMBER_SOFT);
                LinearLayout.LayoutParams wLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                wLp.topMargin = Theme.dp(this, 4);
                inlineAvail.addView(warnTv, wLp);
            }

            if (cachedUpdateCheck.releaseNotes != null && !cachedUpdateCheck.releaseNotes.trim().isEmpty()) {
                TextView notesTv = Theme.makeMuted(this, cachedUpdateCheck.releaseNotes.trim(), 12f);
                notesTv.setTextColor(Theme.TEXT_SECONDARY);
                notesTv.setMaxLines(4);
                notesTv.setEllipsize(TextUtils.TruncateAt.END);
                LinearLayout.LayoutParams ntLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                ntLp.topMargin = Theme.dp(this, 6);
                inlineAvail.addView(notesTv, ntLp);
            }

            LinearLayout.LayoutParams iaLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            iaLp.topMargin = Theme.dp(this, 10);
            card.addView(inlineAvail, iaLp);
        }

        // R2-01 + M01 + B02: Stable inline live download progress box patched IN PLACE on every
        // 250ms poll (ZERO Settings ScrollView teardown, preserving scroll, D-pad focus & text inputs!).
        LinearLayout progCard = new LinearLayout(this);
        progCard.setOrientation(LinearLayout.VERTICAL);
        progCard.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_ACTIVE, 0.7f, 10f, this));
        progCard.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 12), Theme.dp(this, 10));

        LinearLayout topRow = new LinearLayout(this);
        topRow.setOrientation(LinearLayout.HORIZONTAL);
        topRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView routeBadge = Theme.makeTitle(this, "", 11.5f);
        routeBadge.setTextColor(Theme.ACCENT_AMBER);
        topRow.addView(routeBadge, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView spdTv = Theme.makeMuted(this, "", 11.5f);
        spdTv.setTextColor(Theme.ACCENT_CYAN);
        Theme.applyTabularNums(spdTv);
        topRow.addView(spdTv);
        progCard.addView(topRow);

        ProgressBar bar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        bar.setMax(100);
        bar.setProgressTintList(Theme.singleColor(Theme.ACCENT_AMBER));
        bar.setProgressBackgroundTintList(Theme.singleColor(Theme.BG_SURFACE));
        LinearLayout.LayoutParams pbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 10));
        pbLp.topMargin = Theme.dp(this, 6);
        progCard.addView(bar, pbLp);

        TextView mTv = Theme.makeTitle(this, "", 12f);
        Theme.applyTabularNums(mTv);
        LinearLayout.LayoutParams mLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mLp.topMargin = Theme.dp(this, 6);
        progCard.addView(mTv, mLp);

        TextView logTv = Theme.makeMuted(this, "", 11.5f);
        LinearLayout.LayoutParams lLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lLp.topMargin = Theme.dp(this, 4);
        progCard.addView(logTv, lLp);

        LinearLayout inlineTaskBtns = new LinearLayout(this);
        inlineTaskBtns.setOrientation(LinearLayout.HORIZONTAL);
        inlineTaskBtns.setGravity(Gravity.CENTER_VERTICAL);
        Button inlineTaskBtn = Theme.makePrimaryButton(this, "取消下载");
        inlineTaskBtn.setTag("upd_task_action");
        inlineTaskBtns.addView(inlineTaskBtn);
        LinearLayout.LayoutParams tbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tbLp.topMargin = Theme.dp(this, 8);
        progCard.addView(inlineTaskBtns, tbLp);

        LinearLayout.LayoutParams pcLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pcLp.topMargin = Theme.dp(this, 10);
        card.addView(progCard, pcLp);

        inlineProgCardRef = progCard;
        inlineRouteBadgeRef = routeBadge;
        inlineSpeedTvRef = spdTv;
        inlineProgBarRef = bar;
        inlineMetricsTvRef = mTv;
        inlineLogTvRef = logTv;
        inlineTaskActionBtnRef = inlineTaskBtn;
        inlineStartDownloadBtnRef = null;

        // Primary Check Update CTA (+ inline Download / Details buttons ONLY when current check has an update & no error)
        LinearLayout actionRow = new LinearLayout(this);
        actionRow.setOrientation(LinearLayout.HORIZONTAL);
        actionRow.setGravity(Gravity.CENTER_VERTICAL);

        boolean hasError = lastUpdateCheckError != null && !lastUpdateCheckError.isEmpty();
        String checkLabel = !initialUpdatePrefsLoaded
                ? "正在读取更新设置..."
                : (updateCheckInFlight ? "正在检查更新..." : (hasError ? "重试检查" : "检查更新"));
        Button checkBtn = Theme.makePrimaryButton(this, checkLabel);
        checkBtn.setTag("upd_check_btn");
        checkBtn.setEnabled(initialUpdatePrefsLoaded && !updateCheckInFlight);
        checkBtn.setOnClickListener(v -> checkForUpdatesManually());
        actionRow.addView(checkBtn, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (!updateCheckInFlight && !hasError && cachedUpdateCheck != null && cachedUpdateCheck.hasUpdate) {
            final AppUpdater.UpdateCheckInfo targetInfo = cachedUpdateCheck;
            boolean canDirectVerified = targetInfo.canDirectDownload
                    && targetInfo.asset != null
                    && targetInfo.asset.sha256 != null
                    && !targetInfo.asset.sha256.trim().isEmpty();
            Button dlNowBtn = Theme.makeChipButton(
                    this,
                    canDirectVerified ? "立即下载更新" : "前往发布页",
                    true);
            dlNowBtn.setTag("upd_dl_btn");
            dlNowBtn.setOnClickListener(v -> {
                if (canDirectVerified) {
                    startSharedUpdateDownload(targetInfo, cachedUpdatePrefs.downloadRoute);
                } else {
                    String url = !targetInfo.htmlUrl.isEmpty()
                            ? targetInfo.htmlUrl
                            : AppUpdater.buildBrowserUrlForRoute(targetInfo, cachedUpdatePrefs.downloadRoute);
                    openUrlInBrowserOrCopy(url);
                }
            });
            LinearLayout.LayoutParams dlLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            dlLp.leftMargin = Theme.dp(this, 8);
            actionRow.addView(dlNowBtn, dlLp);
            inlineStartDownloadBtnRef = dlNowBtn;

            Button detailBtn = Theme.makeChipButton(this, "查看详情", false);
            detailBtn.setTag("upd_detail_btn");
            detailBtn.setOnClickListener(v -> showUpdateDialog(targetInfo));
            LinearLayout.LayoutParams detLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            detLp.leftMargin = Theme.dp(this, 8);
            actionRow.addView(detailBtn, detLp);
        }

        LinearLayout.LayoutParams actLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        actLp.topMargin = Theme.dp(this, 10);
        card.addView(actionRow, actLp);

        syncInlineProgressViewsInPlace();
        return card;
    }

    /** R2-01 + R5-04: Patches inline progress controls IN PLACE without tearing down the Settings ScrollView! */
    private void syncInlineProgressViewsInPlace() {
        if (inlineRouteSelectorRef != null) {
            inlineRouteSelectorRef.setEnabled(initialUpdatePrefsLoaded && sharedUpdateTaskTerminal);
        }
        // R5-04: If a previously verified completed APK disappeared from cache, retire stale progress
        // so both inline Settings and Details dialog consistently restore Download!
        if (sharedUpdateTaskTerminal
                && sharedUpdateProgress != null
                && AppUpdater.STATE_COMPLETED.equals(sharedUpdateProgress.state)
                && sharedUpdateProgress.isSha256Verified()
                && !AppUpdater.isVerifiedApkFileReady(sharedUpdateProgress)) {
            sharedUpdateProgress = null;
            sharedUpdateTargetInfo = null;
        }
        if (inlineStartDownloadBtnRef != null) {
            boolean alreadyVerifiedOnDisk = sharedUpdateTaskTerminal
                    && AppUpdater.matchesCompletedProgressOnDisk(sharedUpdateTargetInfo, sharedUpdateProgress, cachedUpdateCheck);
            inlineStartDownloadBtnRef.setVisibility(
                    (sharedUpdateTaskTerminal && !alreadyVerifiedOnDisk) ? View.VISIBLE : View.GONE);
        }
        if (inlineProgCardRef == null) return;
        AppUpdater.UpdateProgressInfo p = sharedUpdateProgress;
        // R4-02: Privately preserve a verified completed task during recheck without displaying it while checking
        if (p == null || (sharedUpdateTaskTerminal && updateCheckInFlight)) {
            inlineProgCardRef.setVisibility(View.GONE);
            return;
        }
        inlineProgCardRef.setVisibility(View.VISIBLE);
        boolean matchesCurrentCheck = AppUpdater.matchesReleaseTask(sharedUpdateTargetInfo, cachedUpdateCheck);
        String taskTagLabel = (sharedUpdateTargetInfo != null && !sharedUpdateTargetInfo.latestTag.isEmpty())
                ? sharedUpdateTargetInfo.latestTag
                : (sharedUpdateTargetInfo != null ? ("v" + sharedUpdateTargetInfo.latestVersion) : "");
        if (inlineRouteBadgeRef != null) {
            if (!matchesCurrentCheck && !taskTagLabel.isEmpty()) {
                inlineRouteBadgeRef.setText("后台任务 " + taskTagLabel + " · " + AppUpdater.routeShortName(p.activeRoute));
            } else {
                inlineRouteBadgeRef.setText("当前线路：" + AppUpdater.routeShortName(p.activeRoute));
            }
        }
        if (inlineSpeedTvRef != null) {
            inlineSpeedTvRef.setText(AppUpdater.STATE_DOWNLOADING.equals(p.state)
                    ? AppUpdater.formatSpeed(p.speedBytesPerSec) : "");
        }
        if (inlineProgBarRef != null) {
            if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                inlineProgBarRef.setIndeterminate(false);
                inlineProgBarRef.setProgress(100);
            } else if (AppUpdater.STATE_DOWNLOADING.equals(p.state) && p.totalBytes > 0L) {
                inlineProgBarRef.setIndeterminate(false);
                inlineProgBarRef.setProgress(AppUpdater.computePercent(p.downloadedBytes, p.totalBytes));
            } else {
                inlineProgBarRef.setIndeterminate(!p.isTerminal());
            }
        }
        if (inlineMetricsTvRef != null) {
            String metricsText;
            if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                long sz = p.totalBytes > 0L ? p.totalBytes : p.downloadedBytes;
                metricsText = "100% · " + AppUpdater.formatBytes(sz);
            } else if (AppUpdater.STATE_DOWNLOADING.equals(p.state) && p.totalBytes > 0L) {
                metricsText = AppUpdater.computePercent(p.downloadedBytes, p.totalBytes) + "% · "
                        + AppUpdater.formatBytes(p.downloadedBytes) + " / " + AppUpdater.formatBytes(p.totalBytes);
            } else if (AppUpdater.STATE_DOWNLOADING.equals(p.state)) {
                metricsText = "已下载 " + AppUpdater.formatBytes(p.downloadedBytes);
            } else if (AppUpdater.STATE_VERIFYING.equals(p.state)) {
                metricsText = "正在校验 SHA-256 完整性...";
            } else if (AppUpdater.STATE_SWITCHING_ROUTE.equals(p.state)) {
                metricsText = "线路切换中 · 即将回退下一线路...";
            } else if (AppUpdater.STATE_FAILED.equals(p.state)) {
                metricsText = "下载未完成";
            } else if (AppUpdater.STATE_CANCELLED.equals(p.state)) {
                metricsText = "下载已取消";
            } else {
                metricsText = "准备下载...";
            }
            inlineMetricsTvRef.setText(metricsText);
        }
        if (inlineLogTvRef != null) {
            StringBuilder logSb = new StringBuilder();
            int logColor = Theme.TEXT_SECONDARY;
            if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                if (p.isSha256Verified()) {
                    logSb.append(p.cacheHit
                            ? "安装包已就绪（本地缓存 SHA-256 校验通过）"
                            : "下载完成，SHA-256 校验通过");
                    String sha = AppUpdater.shortSha256Preview(p.verifiedSha256);
                    if (!sha.isEmpty()) logSb.append(" · ").append(sha);
                    logColor = Theme.ACCENT_GREEN;
                } else {
                    logSb.append("未找到官方 SHA-256 校验清单（仅计算本地摘要");
                    String csha = AppUpdater.shortSha256Preview(p.computedSha256);
                    if (!csha.isEmpty()) logSb.append("：").append(csha);
                    logSb.append("），已禁止自动安装，请前往官方发布页核验");
                    logColor = Theme.ACCENT_AMBER_SOFT;
                }
            } else if (AppUpdater.STATE_FAILED.equals(p.state)) {
                logSb.append(p.error != null && !p.error.isEmpty() ? p.error : p.statusMessage);
                logColor = Theme.ACCENT_RED;
            } else if (AppUpdater.STATE_CANCELLED.equals(p.state)) {
                logSb.append(!p.statusMessage.isEmpty() ? p.statusMessage : "已取消下载");
                logColor = Theme.TEXT_MUTED;
            } else {
                logSb.append(p.statusMessage);
                logColor = Theme.ACCENT_AMBER_SOFT;
            }
            String fb = p.buildFallbackSummary();
            if (!fb.isEmpty()) {
                if (logSb.length() > 0) logSb.append("\n");
                logSb.append("线路记录：").append(fb);
            }
            inlineLogTvRef.setText(logSb.toString());
            inlineLogTvRef.setTextColor(logColor);
        }
        if (inlineTaskActionBtnRef != null) {
            if (!p.isTerminal()) {
                inlineTaskActionBtnRef.setVisibility(View.VISIBLE);
                inlineTaskActionBtnRef.setText(sharedUpdateCancelling ? "正在取消..." : "取消下载");
                inlineTaskActionBtnRef.setEnabled(!sharedUpdateCancelling);
                inlineTaskActionBtnRef.setOnClickListener(v -> cancelSharedUpdateDownload());
            } else if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                inlineTaskActionBtnRef.setVisibility(View.VISIBLE);
                inlineTaskActionBtnRef.setEnabled(true);
                if (AppUpdater.matchesCompletedProgressOnDisk(sharedUpdateTargetInfo, p, sharedUpdateTargetInfo)) {
                    inlineTaskActionBtnRef.setText(matchesCurrentCheck || taskTagLabel.isEmpty()
                            ? "立即安装"
                            : ("立即安装 " + taskTagLabel));
                    final File apk = new File(p.savedPath);
                    inlineTaskActionBtnRef.setOnClickListener(v -> installDownloadedApk(apk));
                } else {
                    inlineTaskActionBtnRef.setText("前往官方发布页");
                    final String releaseUrl = (sharedUpdateTargetInfo != null && !sharedUpdateTargetInfo.htmlUrl.isEmpty())
                            ? sharedUpdateTargetInfo.htmlUrl
                            : "https://github.com/EventHorizonXT/Dragonfly/releases";
                    inlineTaskActionBtnRef.setOnClickListener(v -> openUrlInBrowserOrCopy(releaseUrl));
                }
            } else if (sharedUpdateTargetInfo != null && cachedUpdateCheck != null
                    && cachedUpdateCheck.hasUpdate && lastUpdateCheckError == null
                    && AppUpdater.matchesReleaseTask(sharedUpdateTargetInfo, cachedUpdateCheck)) {
                // H05: Only expose inline Retry when the failed/cancelled task matches the current check target!
                inlineTaskActionBtnRef.setVisibility(View.VISIBLE);
                inlineTaskActionBtnRef.setEnabled(true);
                inlineTaskActionBtnRef.setText("重试下载");
                final AppUpdater.UpdateCheckInfo retryTarget = sharedUpdateTargetInfo;
                inlineTaskActionBtnRef.setOnClickListener(v ->
                        startSharedUpdateDownload(retryTarget, cachedUpdatePrefs.downloadRoute));
            } else {
                inlineTaskActionBtnRef.setVisibility(View.GONE);
            }
        }
    }

    private void notifyUpdateDownloadObservers() {
        syncInlineProgressViewsInPlace();
        if (activeDialogProgressObserver != null) {
            activeDialogProgressObserver.run();
        }
    }

    private void clearScheduledSharedUpdatePoll() {
        if (sharedUpdatePollRunnable != null) {
            handler.removeCallbacks(sharedUpdatePollRunnable);
            sharedUpdatePollRunnable = null;
        }
    }

    private void stopSharedUpdatePolling(boolean cancelInFlightTask) {
        sharedUpdateGen.incrementAndGet();
        clearScheduledSharedUpdatePoll();
        long tid = sharedUpdateTaskId;
        boolean wasRunning = tid > 0L && !sharedUpdateTaskTerminal;
        sharedUpdateTaskId = 0L;
        sharedUpdateTaskTerminal = true;
        sharedUpdateCancelling = false;
        sharedUpdatePendingCancel = false;
        if (cancelInFlightTask && wasRunning) {
            CoreBridge.updateCancelDownloadAsync(tid, null);
        }
    }

    private void scheduleSharedUpdatePoll(final int dlGen) {
        clearScheduledSharedUpdatePoll();
        final Runnable[] pollRef = new Runnable[1];
        pollRef[0] = () -> {
            if (activityDestroyed.get() || sharedUpdateGen.get() != dlGen
                    || sharedUpdateTaskId <= 0L || sharedUpdateCancelling || sharedUpdateTaskTerminal) {
                return;
            }
            final long tid = sharedUpdateTaskId;
            updateExecutor.execute(() -> {
                try {
                    JSONObject env = CoreBridge.updatePollDownloadSync(tid);
                    if (activityDestroyed.get() || sharedUpdateGen.get() != dlGen || sharedUpdateTaskId != tid) {
                        return;
                    }
                    if (env != null && env.optBoolean("ok", false)) {
                        AppUpdater.UpdateProgressInfo prog = AppUpdater.UpdateProgressInfo.fromJson(env.optJSONObject("data"));
                        if (prog != null && prog.taskId == tid) {
                            handler.post(() -> {
                                if (activityDestroyed.get() || sharedUpdateGen.get() != dlGen
                                        || sharedUpdateTaskId != tid || sharedUpdateCancelling) {
                                    return;
                                }
                                applySharedUpdateProgress(prog, dlGen);
                            });
                            return;
                        }
                    }
                } catch (Throwable ignored) {
                }
                if (!activityDestroyed.get() && sharedUpdateGen.get() == dlGen
                        && sharedUpdateTaskId == tid && !sharedUpdateTaskTerminal) {
                    handler.post(() -> {
                        if (!activityDestroyed.get() && sharedUpdateGen.get() == dlGen
                                && sharedUpdateTaskId == tid && !sharedUpdateTaskTerminal && !sharedUpdateCancelling) {
                            sharedUpdatePollRunnable = pollRef[0];
                            handler.postDelayed(pollRef[0], 500L);
                        }
                    });
                }
            });
        };
        sharedUpdatePollRunnable = pollRef[0];
        handler.postDelayed(pollRef[0], 250L);
    }

    /** R2-01 + R2-02: Single shared update download entrypoint used by both inline Settings & Details dialog. */
    private void startSharedUpdateDownload(AppUpdater.UpdateCheckInfo info, String route) {
        if (!sharedUpdateTaskTerminal) {
            // R2-02: Already downloading — attach to the running task instead of spawning a duplicate!
            notifyUpdateDownloadObservers();
            return;
        }
        if (info == null || info.asset == null || !info.canDirectDownload
                || info.asset.sha256 == null || info.asset.sha256.trim().isEmpty()) {
            if (info != null && !info.htmlUrl.isEmpty()) {
                openUrlInBrowserOrCopy(info.htmlUrl);
            }
            return;
        }
        stopSharedUpdatePolling(false);
        final int dlGen = sharedUpdateGen.incrementAndGet();
        sharedUpdateTargetInfo = info;
        sharedUpdateTaskTerminal = false;
        sharedUpdateCancelling = false;
        sharedUpdatePendingCancel = false;
        sharedUpdateAutoInstalled = false;
        final String selectedRoute = AppUpdater.normalizeRoute(route);
        sharedUpdateProgress = new AppUpdater.UpdateProgressInfo(
                0L,
                AppUpdater.STATE_QUEUED,
                selectedRoute,
                selectedRoute,
                info.asset.name,
                0L,
                info.asset.size,
                0L,
                null,
                null,
                null,
                false,
                "正在启动下载任务（" + AppUpdater.routeShortName(selectedRoute) + "）...",
                null,
                null);
        notifyUpdateDownloadObservers();

        File destDir = AppUpdater.resolveUpdateDownloadDir(this);
        CoreBridge.updateStartDownloadAsync(
                info.asset.toJson().toString(),
                destDir.getAbsolutePath(),
                selectedRoute,
                (ok, env, err) -> {
                    if (activityDestroyed.get() || sharedUpdateGen.get() != dlGen) {
                        if (ok && env != null) {
                            JSONObject data = env.optJSONObject("data");
                            long orphanId = data != null ? data.optLong("task_id", 0L) : 0L;
                            if (orphanId > 0L) CoreBridge.updateCancelDownloadAsync(orphanId, null);
                        }
                        return;
                    }
                    if (!ok || env == null) {
                        sharedUpdatePendingCancel = false;
                        sharedUpdateCancelling = false;
                        sharedUpdateTaskTerminal = true;
                        sharedUpdateProgress = new AppUpdater.UpdateProgressInfo(
                                0L, AppUpdater.STATE_FAILED, selectedRoute, selectedRoute, info.asset.name,
                                0L, info.asset.size, 0L, null, null, null, false,
                                "启动下载失败", (err != null ? err : "未知错误"), null);
                        notifyUpdateDownloadObservers();
                        return;
                    }
                    AppUpdater.UpdateProgressInfo prog = AppUpdater.UpdateProgressInfo.fromJson(env.optJSONObject("data"));
                    if (prog == null) {
                        sharedUpdatePendingCancel = false;
                        sharedUpdateCancelling = false;
                        sharedUpdateTaskTerminal = true;
                        sharedUpdateProgress = new AppUpdater.UpdateProgressInfo(
                                0L, AppUpdater.STATE_FAILED, selectedRoute, selectedRoute, info.asset.name,
                                0L, info.asset.size, 0L, null, null, null, false,
                                "下载任务状态异常", "下载任务返回为空", null);
                        notifyUpdateDownloadObservers();
                        return;
                    }
                    sharedUpdateTaskId = prog.taskId;
                    if (sharedUpdatePendingCancel) {
                        // R3-03: User tapped Cancel during startup before taskId arrived — apply it immediately!
                        sharedUpdatePendingCancel = false;
                        if (prog.isTerminal()) {
                            sharedUpdateCancelling = false;
                            applySharedUpdateProgress(prog, dlGen);
                        } else {
                            dispatchSharedCancelForTask(prog.taskId, dlGen);
                        }
                        return;
                    }
                    applySharedUpdateProgress(prog, dlGen);
                });
    }

    private void applySharedUpdateProgress(AppUpdater.UpdateProgressInfo prog, int dlGen) {
        sharedUpdateProgress = prog;
        if (prog.isTerminal()) {
            sharedUpdateTaskTerminal = true;
            sharedUpdatePendingCancel = false;
            clearScheduledSharedUpdatePoll();
            // B02 + R2-02 + R3-01: Single activity-wide verified installer handoff gate.
            // Only auto-prompt OS installer when the completed release matches the currently focused
            // Settings check AND any open Details dialog (never hijack release B with A's installer!).
            if (AppUpdater.matchesCompletedProgress(sharedUpdateTargetInfo, prog, sharedUpdateTargetInfo)
                    && !sharedUpdateAutoInstalled
                    && prog.savedPath != null) {
                File saved = new File(prog.savedPath);
                if (saved.isFile()) {
                    sharedUpdateAutoInstalled = true;
                    AppUpdater.UpdateCheckInfo dialogInfo = (activeUpdateDialog != null && activeUpdateDialog.isShowing())
                            ? activeUpdateDialogInfo
                            : null;
                    if (AppUpdater.shouldAutoLaunchInstaller(sharedUpdateTargetInfo, prog, cachedUpdateCheck, dialogInfo)) {
                        installDownloadedApk(saved);
                    }
                }
            }
        } else {
            sharedUpdateTaskTerminal = false;
            scheduleSharedUpdatePoll(dlGen);
        }
        // R2-01: Patch inline & dialog progress views IN PLACE (zero Settings ScrollView rebuild!)
        notifyUpdateDownloadObservers();
    }

    private void cancelSharedUpdateDownload() {
        if (sharedUpdateTaskTerminal || sharedUpdateCancelling) return;
        clearScheduledSharedUpdatePoll();
        sharedUpdateCancelling = true;
        final long cancelId = sharedUpdateTaskId;
        if (cancelId <= 0L) {
            // R3-03: Startup RPC still in flight before taskId arrived — record pending cancel so it
            // executes immediately when start callback returns instead of silently dropping the tap!
            sharedUpdatePendingCancel = true;
            if (sharedUpdateProgress != null) {
                sharedUpdateProgress = new AppUpdater.UpdateProgressInfo(
                        0L,
                        sharedUpdateProgress.state,
                        sharedUpdateProgress.selectedRoute,
                        sharedUpdateProgress.activeRoute,
                        sharedUpdateProgress.assetName,
                        sharedUpdateProgress.downloadedBytes,
                        sharedUpdateProgress.totalBytes,
                        0L,
                        null,
                        null,
                        null,
                        false,
                        "正在取消下载任务...",
                        null,
                        sharedUpdateProgress.attempts);
            }
            notifyUpdateDownloadObservers();
            return;
        }
        final int dlGen = sharedUpdateGen.get();
        notifyUpdateDownloadObservers();
        dispatchSharedCancelForTask(cancelId, dlGen);
    }

    private void dispatchSharedCancelForTask(final long cancelId, final int dlGen) {
        CoreBridge.updateCancelDownloadAsync(cancelId, (ok, env, err) -> {
            if (activityDestroyed.get() || sharedUpdateGen.get() != dlGen || sharedUpdateTaskId != cancelId) {
                return;
            }
            sharedUpdateCancelling = false;
            sharedUpdatePendingCancel = false;
            clearScheduledSharedUpdatePoll();
            if (ok && env != null) {
                AppUpdater.UpdateProgressInfo prog = AppUpdater.UpdateProgressInfo.fromJson(env.optJSONObject("data"));
                if (prog != null && prog.taskId == cancelId) {
                    // H03: If Rust returned Completed (commit won) or non-terminal (keep polling),
                    // applySharedUpdateProgress handles BOTH cleanly without ever stranding on Verifying!
                    applySharedUpdateProgress(prog, dlGen);
                    return;
                }
            }
            // Fallback: keep polling if task isn't confirmed terminal yet
            if (!sharedUpdateTaskTerminal) {
                scheduleSharedUpdatePoll(dlGen);
                notifyUpdateDownloadObservers();
            }
        });
    }

    private void clearStaleTerminalUpdateTargetIfIdle(boolean checkInFlight) {
        // H05 + R3-01 + R4-02: Drop Failed/Cancelled retry targets immediately, preserve a verified
        // completed APK privately while rechecking, and reconcile after check resolves (A -> A keeps
        // direct Install; A -> B or check error clears stale A).
        if (sharedUpdateTaskTerminal) {
            boolean keep = AppUpdater.shouldPreserveTerminalTaskAcrossCheck(
                    sharedUpdateTargetInfo, sharedUpdateProgress, cachedUpdateCheck, checkInFlight);
            if (!keep) {
                sharedUpdateTargetInfo = null;
                sharedUpdateProgress = null;
            }
        }
    }

    private void invalidateInFlightUpdateCheck() {
        updateCheckSeq.incrementAndGet();
        // H05: Route change invalidates any prior check result/error and stale terminal targets
        // while preserving an independent active download!
        cachedUpdateCheck = null;
        lastUpdateCheckError = null;
        updateCheckInFlight = false;
        clearStaleTerminalUpdateTargetIfIdle(false);
        refreshUpdateBanner();
        if (activeTab == TAB_CONFIG && !activityDestroyed.get()) {
            handler.post(this::refreshUpdateCardInPlace);
        }
    }

    private void persistUpdatePrefsAsync(AppUpdater.UpdatePrefs prefs, String successToast) {
        final int prefSeq = updatePrefsSeq.incrementAndGet();
        final String payload = prefs.toJson().toString();
        updatePrefsExecutor.execute(() -> {
            boolean ok = false;
            JSONObject env = null;
            String err = null;
            try {
                env = CoreBridge.updateSetPrefsSync(payload);
                ok = env != null && env.optBoolean("ok", false);
                err = ok ? null : (env != null ? env.optString("error", "未知错误") : "返回为空");
            } catch (Throwable t) {
                err = t.getMessage() != null ? t.getMessage() : t.toString();
            }
            final boolean finalOk = ok;
            final JSONObject finalEnv = env;
            final String finalErr = err;
            handler.post(() -> {
                if (activityDestroyed.get() || updatePrefsSeq.get() != prefSeq) return;
                if (finalOk && finalEnv != null) {
                    JSONObject data = finalEnv.optJSONObject("data");
                    if (data != null) {
                        cachedUpdatePrefs = AppUpdater.UpdatePrefs.fromJson(data);
                    }
                    if (successToast != null && !successToast.isEmpty()) {
                        Toast.makeText(this, successToast, Toast.LENGTH_SHORT).show();
                    }
                } else if (finalErr != null && !finalErr.isEmpty()) {
                    Toast.makeText(this, "保存更新设置失败：" + Theme.humanizeError(finalErr, "请稍后重试"), Toast.LENGTH_SHORT).show();
                }
            });
        });
    }

    private void refreshUpdateBanner() {
        if (updateBannerRef == null || updateBannerTextRef == null) return;
        boolean show = cachedUpdateCheck != null
                && cachedUpdateCheck.hasUpdate
                && !cachedUpdateCheck.isSkipped
                && !autoUpdateBannerDismissed;
        if (show) {
            updateBannerTextRef.setText("发现新版本 v" + cachedUpdateCheck.latestVersion
                    + "（当前 v" + cachedUpdateCheck.currentVersion + "）");
            updateBannerRef.setVisibility(View.VISIBLE);
        } else {
            updateBannerRef.setVisibility(View.GONE);
        }
    }

    private void runSilentAutoUpdateCheck() {
        if (activityDestroyed.get() || isFinishing() || !initialUpdatePrefsLoaded || updateCheckInFlight) return;
        if (!AppUpdater.shouldRunAutoCheck(cachedUpdatePrefs, System.currentTimeMillis() / 1000L)) return;
        final int checkSeq = updateCheckSeq.incrementAndGet();
        final String requestedRoute = cachedUpdatePrefs.downloadRoute;
        updateCheckInFlight = true;
        CoreBridge.updateCheckAsync(
                BuildConfig.VERSION_NAME,
                BuildConfig.VERSION_CODE,
                AppUpdater.platformKey(BuildConfig.IS_TV),
                requestedRoute,
                (ok, env, err) -> {
                    if (activityDestroyed.get() || isFinishing() || updateCheckSeq.get() != checkSeq) {
                        return;
                    }
                    updateCheckInFlight = false;
                    if (!requestedRoute.equals(cachedUpdatePrefs.downloadRoute)) {
                        refreshUpdateCardInPlace();
                        return;
                    }
                    // M02: Finalize ALL outcomes (including network errors and malformed payloads) so Settings
                    // opened during a silent check never stay stuck in disabled "正在检查更新..." state!
                    AppUpdater.UpdateCheckInfo info = (ok && env != null)
                            ? AppUpdater.UpdateCheckInfo.fromJson(env.optJSONObject("data"))
                            : null;
                    if (info != null) {
                        cachedUpdateCheck = info;
                        lastUpdateCheckError = null;
                        clearStaleTerminalUpdateTargetIfIdle(false);
                        if (info.checkedAt > 0L) {
                            cachedUpdatePrefs = cachedUpdatePrefs.withLastCheckedAt(info.checkedAt);
                            // H04: Persist cooldown strictly AFTER accepting the check on the active route!
                            persistUpdatePrefsAsync(cachedUpdatePrefs, null);
                        }
                        if (info.hasUpdate && !info.isSkipped) {
                            autoUpdateBannerDismissed = false;
                            refreshUpdateBanner();
                        }
                    }
                    refreshUpdateCardInPlace();
                });
    }

    private void checkForUpdatesManually() {
        if (!initialUpdatePrefsLoaded || updateCheckInFlight || activityDestroyed.get() || isFinishing()) return;
        final int checkSeq = updateCheckSeq.incrementAndGet();
        final String requestedRoute = cachedUpdatePrefs.downloadRoute;
        updateCheckInFlight = true;
        // H05 + R4-02: Clear prior check result & Failed/Cancelled retry targets while privately
        // preserving any verified completed APK until the recheck resolves (A -> A keeps Install!).
        cachedUpdateCheck = null;
        lastUpdateCheckError = null;
        clearStaleTerminalUpdateTargetIfIdle(true);
        refreshUpdateBanner();
        refreshUpdateCardInPlace();
        CoreBridge.updateCheckAsync(
                BuildConfig.VERSION_NAME,
                BuildConfig.VERSION_CODE,
                AppUpdater.platformKey(BuildConfig.IS_TV),
                requestedRoute,
                (ok, env, err) -> {
                    if (activityDestroyed.get() || isFinishing() || updateCheckSeq.get() != checkSeq) {
                        return;
                    }
                    updateCheckInFlight = false;
                    if (!requestedRoute.equals(cachedUpdatePrefs.downloadRoute)) {
                        refreshUpdateCardInPlace();
                        return;
                    }
                    if (!ok || env == null) {
                        cachedUpdateCheck = null;
                        lastUpdateCheckError = (err != null && !err.isEmpty()) ? err : "网络异常";
                        clearStaleTerminalUpdateTargetIfIdle(false);
                        refreshUpdateBanner();
                        refreshUpdateCardInPlace();
                        return;
                    }
                    AppUpdater.UpdateCheckInfo info = AppUpdater.UpdateCheckInfo.fromJson(env.optJSONObject("data"));
                    if (info == null) {
                        cachedUpdateCheck = null;
                        lastUpdateCheckError = "检查更新返回数据异常";
                        clearStaleTerminalUpdateTargetIfIdle(false);
                        refreshUpdateBanner();
                        refreshUpdateCardInPlace();
                        return;
                    }
                    lastUpdateCheckError = null;
                    cachedUpdateCheck = info;
                    clearStaleTerminalUpdateTargetIfIdle(false);
                    if (info.checkedAt > 0L) {
                        cachedUpdatePrefs = cachedUpdatePrefs.withLastCheckedAt(info.checkedAt);
                        // H04: Persist cooldown strictly AFTER accepting the check on the active route!
                        persistUpdatePrefsAsync(cachedUpdatePrefs, null);
                    }
                    if (info.hasUpdate) {
                        autoUpdateBannerDismissed = false;
                        refreshUpdateBanner();
                    }
                    // Apple HIG + R6-02: patch ONLY the Settings update card in place!
                    refreshUpdateCardInPlace();
                });
    }

    private void showUpdateDialog(AppUpdater.UpdateCheckInfo info) {
        if (info == null || activityDestroyed.get() || isFinishing()) return;
        if (activeUpdateDialog != null && activeUpdateDialog.isShowing()) {
            try {
                activeUpdateDialog.dismiss();
            } catch (Throwable ignored) {
            }
        }
        final int dialogGen = updateDialogGen.incrementAndGet();

        ScrollView scroll = new ScrollView(this);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        body.setPadding(Theme.dp(this, 18), Theme.dp(this, 10), Theme.dp(this, 18), Theme.dp(this, 10));
        scroll.addView(body, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Version transition header
        TextView verHeader = Theme.makeTitle(this, "v" + info.currentVersion + "  →  v" + info.latestVersion, 17f);
        verHeader.setTextColor(Theme.ACCENT_AMBER_SOFT);
        Theme.applyTabularNums(verHeader);
        body.addView(verHeader);

        StringBuilder metaSb = new StringBuilder();
        String pubDate = AppUpdater.formatPublishedDate(info.publishedAt);
        if (!pubDate.isEmpty()) {
            metaSb.append("发布时间：").append(pubDate).append("  ·  ");
        }
        metaSb.append("检查线路：").append(AppUpdater.routeShortName(info.resolvedRoute));
        TextView metaTv = Theme.makeMuted(this, metaSb.toString(), 12f);
        LinearLayout.LayoutParams mLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mLp.topMargin = Theme.dp(this, 4);
        body.addView(metaTv, mLp);

        // Asset metadata card
        if (info.asset != null) {
            LinearLayout assetBox = new LinearLayout(this);
            assetBox.setOrientation(LinearLayout.VERTICAL);
            assetBox.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_HAIRLINE, 0.6f, 10f, this));
            assetBox.setPadding(Theme.dp(this, 10), Theme.dp(this, 8), Theme.dp(this, 10), Theme.dp(this, 8));

            String sizePart = info.asset.size > 0L ? ("  (" + AppUpdater.formatBytes(info.asset.size) + ")") : "";
            TextView assetNameTv = Theme.makeTitle(this, info.asset.name + sizePart, 12.5f);
            assetNameTv.setTextColor(Theme.TEXT_PRIMARY);
            Theme.applyTabularNums(assetNameTv);
            assetBox.addView(assetNameTv);

            String shaPreview = AppUpdater.shortSha256Preview(info.asset.sha256);
            if (!shaPreview.isEmpty()) {
                TextView shaTv = Theme.makeMuted(this, "SHA-256：" + shaPreview, 11.5f);
                shaTv.setTypeface(Typeface.MONOSPACE);
                LinearLayout.LayoutParams sLp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                sLp.topMargin = Theme.dp(this, 3);
                assetBox.addView(shaTv, sLp);
            }
            LinearLayout.LayoutParams aLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            aLp.topMargin = Theme.dp(this, 10);
            body.addView(assetBox, aLp);
        }

        // Release notes (scrollable box)
        TextView notesTitle = Theme.makeTitle(this, "更新说明", 13.5f);
        LinearLayout.LayoutParams ntLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ntLp.topMargin = Theme.dp(this, 12);
        body.addView(notesTitle, ntLp);

        ScrollView notesScroll = new ScrollView(this);
        notesScroll.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_HAIRLINE, 0.6f, 10f, this));
        notesScroll.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 12), Theme.dp(this, 10));
        TextView notesTv = new TextView(this);
        String notesBody = info.releaseNotes != null && !info.releaseNotes.trim().isEmpty()
                ? info.releaseNotes.trim()
                : "暂无详细更新说明，可前往 Release 页面查看完整变更。";
        notesTv.setText(notesBody);
        notesTv.setTextColor(Theme.TEXT_SECONDARY);
        notesTv.setTextSize(12.5f);
        notesTv.setLineSpacing(Theme.dp(this, 2), 1.05f);
        notesScroll.addView(notesTv);
        LinearLayout.LayoutParams nsLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, BuildConfig.IS_TV ? 110 : 128));
        nsLp.topMargin = Theme.dp(this, 6);
        body.addView(notesScroll, nsLp);

        final boolean[] dialogRouteChanged = new boolean[]{false};
        final Runnable[] renderProgressHolder = new Runnable[1];
        final Button[] browserBtnRef = new Button[1];

        // 3 parallel selectable download routes inside dialog (H05: switching invalidates stale dialog & Settings metadata!)
        RouteSelectorHolder routeSelector = buildUpdateRouteSelector(cachedUpdatePrefs.downloadRoute, route -> {
            invalidateInFlightUpdateCheck();
            AppUpdater.UpdatePrefs next = cachedUpdatePrefs.withRoute(route);
            cachedUpdatePrefs = next;
            cachedUpdateCheck = null;
            lastUpdateCheckError = null;
            clearStaleTerminalUpdateTargetIfIdle(false);
            persistUpdatePrefsAsync(next, null);
            refreshUpdateBanner();
            if (sharedUpdateTaskTerminal) {
                dialogRouteChanged[0] = true;
                if (browserBtnRef[0] != null) {
                    browserBtnRef[0].setVisibility(View.GONE);
                }
                if (renderProgressHolder[0] != null) renderProgressHolder[0].run();
            }
            if (activeTab == TAB_CONFIG) {
                refreshUpdateCardInPlace();
            }
        });
        LinearLayout.LayoutParams rsLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rsLp.topMargin = Theme.dp(this, 12);
        body.addView(routeSelector.container, rsLp);

        // Live download progress container (observes the SINGLE shared task controller, R2-02!)
        LinearLayout progressBox = new LinearLayout(this);
        progressBox.setOrientation(LinearLayout.VERTICAL);
        progressBox.setBackground(Theme.roundedRect(Theme.BG_ELEVATED, Theme.BORDER_ACTIVE, 0.7f, 12f, this));
        progressBox.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 12), Theme.dp(this, 10));
        progressBox.setVisibility(View.GONE);

        LinearLayout progTopRow = new LinearLayout(this);
        progTopRow.setOrientation(LinearLayout.HORIZONTAL);
        progTopRow.setGravity(Gravity.CENTER_VERTICAL);

        TextView activeRouteBadge = new TextView(this);
        activeRouteBadge.setTextSize(11.5f);
        activeRouteBadge.setTypeface(Typeface.DEFAULT_BOLD);
        activeRouteBadge.setTextColor(Theme.ACCENT_AMBER);
        activeRouteBadge.setBackground(Theme.roundedRect(Theme.BG_PILL_ACTIVE, Theme.BORDER_ACTIVE, 0.6f, 10f, this));
        activeRouteBadge.setPadding(Theme.dp(this, 8), Theme.dp(this, 2), Theme.dp(this, 8), Theme.dp(this, 2));
        progTopRow.addView(activeRouteBadge);

        View progSpacer = new View(this);
        progTopRow.addView(progSpacer, new LinearLayout.LayoutParams(0, 1, 1f));

        TextView speedTv = Theme.makeMuted(this, "--", 12f);
        speedTv.setTextColor(Theme.ACCENT_CYAN);
        Theme.applyTabularNums(speedTv);
        progTopRow.addView(speedTv);
        progressBox.addView(progTopRow);

        ProgressBar progressBar = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progressBar.setMax(100);
        progressBar.setProgress(0);
        progressBar.setIndeterminate(true);
        progressBar.setProgressTintList(Theme.singleColor(Theme.ACCENT_AMBER));
        progressBar.setProgressBackgroundTintList(Theme.singleColor(Theme.BG_SURFACE));
        LinearLayout.LayoutParams pbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 12));
        pbLp.topMargin = Theme.dp(this, 8);
        progressBox.addView(progressBar, pbLp);

        TextView metricsTv = Theme.makeTitle(this, "0% · 准备下载...", 12.5f);
        Theme.applyTabularNums(metricsTv);
        LinearLayout.LayoutParams mtLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mtLp.topMargin = Theme.dp(this, 6);
        progressBox.addView(metricsTv, mtLp);

        TextView statusLogTv = Theme.makeMuted(this, "", 12f);
        LinearLayout.LayoutParams slLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slLp.topMargin = Theme.dp(this, 4);
        progressBox.addView(statusLogTv, slLp);

        LinearLayout.LayoutParams pboxLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pboxLp.topMargin = Theme.dp(this, 12);
        body.addView(progressBox, pboxLp);

        final boolean canDirect = info.canDirectDownload
                && info.asset != null
                && info.asset.sha256 != null
                && !info.asset.sha256.trim().isEmpty();

        // Secondary inline action: Open in browser (B02: only shown when official SHA-256 is present;
        // otherwise keep ONLY the official GitHub release-page action on the primary button)
        String initialBrowserUrl = canDirect
                ? AppUpdater.buildBrowserUrlForRoute(info, routeSelector.selectedRoute)
                : "";
        if (!initialBrowserUrl.isEmpty()) {
            Button browserBtn = Theme.makeChipButton(this, "浏览器打开下载页", false);
            browserBtn.setOnClickListener(v -> openUrlInBrowserOrCopy(
                    AppUpdater.buildBrowserUrlForRoute(info, routeSelector.selectedRoute)));
            LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            brLp.topMargin = Theme.dp(this, 10);
            body.addView(browserBtn, brLp);
            browserBtnRef[0] = browserBtn;
        }
        AlertDialog dialog = Theme.makeDarkAlert(this)
                .setTitle("发现新版本 v" + info.latestVersion)
                .setView(scroll)
                .setPositiveButton(canDirect ? "立即下载更新" : "前往发布页", null)
                .setNeutralButton("跳过此版本", null)
                .setNegativeButton("关闭", null)
                .create();
        activeUpdateDialog = dialog;
        activeUpdateDialogInfo = info;

        dialog.setOnDismissListener(d -> {
            if (activeUpdateDialog == dialog) {
                activeUpdateDialog = null;
                activeUpdateDialogInfo = null;
            }
            // R2-02: Detach dialog observer ONLY — never kill an active shared background download!
            activeDialogProgressObserver = null;
            syncInlineProgressViewsInPlace();
        });

        dialog.show();

        final Button posBtn = dialog.getButton(DialogInterface.BUTTON_POSITIVE);
        final Button neuBtn = dialog.getButton(DialogInterface.BUTTON_NEUTRAL);
        final Button negBtn = dialog.getButton(DialogInterface.BUTTON_NEGATIVE);

        renderProgressHolder[0] = () -> {
            if (activityDestroyed.get() || updateDialogGen.get() != dialogGen) return;
            AppUpdater.UpdateProgressInfo p = sharedUpdateProgress;
            boolean taskMatchesDialog = AppUpdater.matchesReleaseTask(sharedUpdateTargetInfo, info);
            routeSelector.setEnabled(sharedUpdateTaskTerminal);
            if (neuBtn != null) neuBtn.setEnabled(sharedUpdateTaskTerminal && !dialogRouteChanged[0]);

            if (dialogRouteChanged[0] && sharedUpdateTaskTerminal) {
                progressBox.setVisibility(View.VISIBLE);
                activeRouteBadge.setText("新线路：" + AppUpdater.routeShortName(routeSelector.selectedRoute));
                speedTv.setText("");
                progressBar.setIndeterminate(false);
                progressBar.setProgress(0);
                metricsTv.setText("线路已变更，旧版本检查结果已失效");
                statusLogTv.setText("请按新线路重新检查更新，再执行下载。");
                statusLogTv.setTextColor(Theme.ACCENT_AMBER_SOFT);
                if (posBtn != null) {
                    posBtn.setEnabled(true);
                    posBtn.setText("按新线路重新检查");
                }
                return;
            }

            // R3-01 + R5-04: Never bind a prior terminal release A onto release B, AND if a cached
            // verified APK vanished from disk, retire stale progress and restore Download cleanly!
            boolean cachedApkVanished = p != null && p.isTerminal()
                    && AppUpdater.STATE_COMPLETED.equals(p.state)
                    && p.isSha256Verified()
                    && !AppUpdater.isVerifiedApkFileReady(p);
            if (cachedApkVanished) {
                sharedUpdateProgress = null;
                sharedUpdateTargetInfo = null;
                p = null;
            }
            if (p == null || (!taskMatchesDialog && p.isTerminal())) {
                progressBox.setVisibility(View.GONE);
                if (posBtn != null) {
                    posBtn.setEnabled(true);
                    posBtn.setText(canDirect ? "立即下载更新" : "前往发布页");
                }
                return;
            }

            String otherTaskTag = (sharedUpdateTargetInfo != null && !sharedUpdateTargetInfo.latestTag.isEmpty())
                    ? sharedUpdateTargetInfo.latestTag
                    : (sharedUpdateTargetInfo != null ? ("v" + sharedUpdateTargetInfo.latestVersion) : "其他版本");

            progressBox.setVisibility(View.VISIBLE);
            activeRouteBadge.setText(taskMatchesDialog
                    ? ("当前线路：" + AppUpdater.routeShortName(p.activeRoute))
                    : ("独立后台任务 " + otherTaskTag + " · " + AppUpdater.routeShortName(p.activeRoute)));
            speedTv.setText(AppUpdater.STATE_DOWNLOADING.equals(p.state) ? AppUpdater.formatSpeed(p.speedBytesPerSec) : "");

            if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                progressBar.setIndeterminate(false);
                progressBar.setProgress(100);
                long sz = p.totalBytes > 0L ? p.totalBytes : p.downloadedBytes;
                metricsTv.setText("100% · " + AppUpdater.formatBytes(sz));
            } else if (AppUpdater.STATE_DOWNLOADING.equals(p.state) && p.totalBytes > 0L) {
                int pct = AppUpdater.computePercent(p.downloadedBytes, p.totalBytes);
                progressBar.setIndeterminate(false);
                progressBar.setProgress(pct);
                metricsTv.setText(pct + "% · " + AppUpdater.formatBytes(p.downloadedBytes)
                        + " / " + AppUpdater.formatBytes(p.totalBytes));
            } else if (AppUpdater.STATE_DOWNLOADING.equals(p.state)) {
                progressBar.setIndeterminate(true);
                metricsTv.setText("已下载 " + AppUpdater.formatBytes(p.downloadedBytes));
            } else if (AppUpdater.STATE_VERIFYING.equals(p.state)) {
                progressBar.setIndeterminate(true);
                metricsTv.setText("正在校验 SHA-256 完整性...");
            } else if (AppUpdater.STATE_SWITCHING_ROUTE.equals(p.state)) {
                progressBar.setIndeterminate(true);
                metricsTv.setText("线路切换中 · 即将回退下一线路...");
            } else if (AppUpdater.STATE_FAILED.equals(p.state)) {
                progressBar.setIndeterminate(false);
                metricsTv.setText("下载未完成");
            } else if (AppUpdater.STATE_CANCELLED.equals(p.state)) {
                progressBar.setIndeterminate(false);
                metricsTv.setText("下载已取消");
            } else {
                progressBar.setIndeterminate(true);
                metricsTv.setText("准备下载...");
            }

            StringBuilder statusSb = new StringBuilder();
            if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                if (p.isSha256Verified()) {
                    statusSb.append(p.cacheHit
                            ? "安装包已就绪（本地缓存 SHA-256 校验通过）"
                            : "下载完成，SHA-256 校验通过");
                    String sha = AppUpdater.shortSha256Preview(p.verifiedSha256);
                    if (!sha.isEmpty()) {
                        statusSb.append("\nSHA-256：").append(sha);
                    }
                    statusLogTv.setTextColor(Theme.ACCENT_GREEN);
                } else {
                    statusSb.append("下载完成，但官方未提供 SHA-256 校验清单，已禁止直接安装");
                    String csha = AppUpdater.shortSha256Preview(p.computedSha256);
                    if (!csha.isEmpty()) {
                        statusSb.append("\n本地计算摘要（未核验）：").append(csha);
                    }
                    statusLogTv.setTextColor(Theme.ACCENT_AMBER_SOFT);
                }
            } else if (AppUpdater.STATE_FAILED.equals(p.state)) {
                statusSb.append(p.error != null && !p.error.isEmpty() ? p.error : p.statusMessage);
                statusLogTv.setTextColor(Theme.ACCENT_RED);
            } else if (AppUpdater.STATE_CANCELLED.equals(p.state)) {
                statusSb.append(!p.statusMessage.isEmpty() ? p.statusMessage : "已取消下载");
                statusLogTv.setTextColor(Theme.TEXT_MUTED);
            } else if (AppUpdater.STATE_SWITCHING_ROUTE.equals(p.state) || AppUpdater.STATE_VERIFYING.equals(p.state)) {
                statusSb.append(p.statusMessage);
                statusLogTv.setTextColor(Theme.ACCENT_AMBER_SOFT);
            } else {
                statusSb.append(p.statusMessage);
                statusLogTv.setTextColor(Theme.TEXT_SECONDARY);
            }

            String fallbackSummary = p.buildFallbackSummary();
            if (!fallbackSummary.isEmpty()) {
                if (statusSb.length() > 0) statusSb.append("\n");
                statusSb.append("线路记录：").append(fallbackSummary);
            }
            statusLogTv.setText(statusSb.toString());

            if (posBtn != null) {
                if (!p.isTerminal()) {
                    posBtn.setEnabled(!sharedUpdateCancelling);
                    posBtn.setText(sharedUpdateCancelling
                            ? "正在取消..."
                            : (taskMatchesDialog ? "取消下载" : ("取消 " + otherTaskTag + " 下载")));
                } else if (AppUpdater.matchesCompletedProgressOnDisk(sharedUpdateTargetInfo, p, info)) {
                    posBtn.setEnabled(true);
                    posBtn.setText("立即安装");
                    if (BuildConfig.IS_TV) posBtn.requestFocus();
                } else if (AppUpdater.STATE_COMPLETED.equals(p.state)) {
                    posBtn.setEnabled(true);
                    posBtn.setText(p.isSha256Verified() ? (canDirect ? "立即下载更新" : "前往发布页") : "前往发布页");
                } else {
                    posBtn.setEnabled(true);
                    posBtn.setText(canDirect ? "重试下载" : "前往发布页");
                }
            }
        };

        // Attach dialog to the SINGLE shared download controller (R2-02)
        activeDialogProgressObserver = renderProgressHolder[0];
        renderProgressHolder[0].run();

        if (posBtn != null) {
            posBtn.setOnClickListener(v -> {
                if (dialogRouteChanged[0] && sharedUpdateTaskTerminal) {
                    dialog.dismiss();
                    checkForUpdatesManually();
                    return;
                }
                if (!sharedUpdateTaskTerminal) {
                    cancelSharedUpdateDownload();
                    return;
                }
                // R3-01 + R5-04: ONLY install if the completed & verified APK strictly matches THIS dialog's
                // release tag, asset & official SHA-256 AND physically exists on disk!
                if (AppUpdater.matchesCompletedProgressOnDisk(sharedUpdateTargetInfo, sharedUpdateProgress, info)) {
                    installDownloadedApk(new File(sharedUpdateProgress.savedPath));
                    return;
                }
                if (sharedUpdateProgress != null
                        && AppUpdater.STATE_COMPLETED.equals(sharedUpdateProgress.state)
                        && sharedUpdateProgress.isSha256Verified()
                        && !AppUpdater.isVerifiedApkFileReady(sharedUpdateProgress)) {
                    sharedUpdateProgress = null;
                    sharedUpdateTargetInfo = null;
                    notifyUpdateDownloadObservers();
                    Toast.makeText(this, "缓存安装包已失效，请重新下载", Toast.LENGTH_SHORT).show();
                    return;
                }
                if (!canDirect) {
                    String target = !info.htmlUrl.isEmpty()
                            ? info.htmlUrl
                            : "https://github.com/EventHorizonXT/Dragonfly/releases";
                    openUrlInBrowserOrCopy(target);
                    return;
                }
                startSharedUpdateDownload(info, routeSelector.selectedRoute);
            });
            posBtn.requestFocus();
        }

        if (neuBtn != null) {
            neuBtn.setOnClickListener(v -> {
                // H05: Reject Skip after route switch invalidated the dialog's captured release metadata!
                if (!sharedUpdateTaskTerminal || dialogRouteChanged[0]) return;
                String skipTag = !info.latestTag.isEmpty() ? info.latestTag : ("v" + info.latestVersion);
                AppUpdater.UpdatePrefs next = cachedUpdatePrefs.withSkippedVersion(skipTag);
                cachedUpdatePrefs = next;
                autoUpdateBannerDismissed = true;
                refreshUpdateBanner();
                persistUpdatePrefsAsync(next, "已跳过版本 " + skipTag);
                dialog.dismiss();
            });
        }

        if (negBtn != null) {
            negBtn.setOnClickListener(v -> dialog.dismiss());
        }
    }

    private void savePendingInstallApk(File apkFile) {
        pendingInstallApkFile = apkFile;
        try {
            getSharedPreferences(UPDATE_PREFS_STORE, MODE_PRIVATE)
                    .edit()
                    .putString(KEY_PENDING_INSTALL_APK, apkFile != null ? apkFile.getAbsolutePath() : null)
                    .apply();
        } catch (Throwable ignored) {
        }
    }

    private void clearPendingInstallApk() {
        pendingInstallApkFile = null;
        try {
            getSharedPreferences(UPDATE_PREFS_STORE, MODE_PRIVATE)
                    .edit()
                    .remove(KEY_PENDING_INSTALL_APK)
                    .apply();
        } catch (Throwable ignored) {
        }
    }

    private File loadValidatedPendingInstallApk(Bundle savedInstanceState) {
        File candidate = pendingInstallApkFile;
        if (candidate == null && savedInstanceState != null) {
            String fromState = savedInstanceState.getString(STATE_PENDING_INSTALL_APK, null);
            if (fromState != null && !fromState.trim().isEmpty()) {
                candidate = new File(fromState.trim());
            }
        }
        if (candidate == null) {
            try {
                String fromPrefs = getSharedPreferences(UPDATE_PREFS_STORE, MODE_PRIVATE)
                        .getString(KEY_PENDING_INSTALL_APK, null);
                if (fromPrefs != null && !fromPrefs.trim().isEmpty()) {
                    candidate = new File(fromPrefs.trim());
                }
            } catch (Throwable ignored) {
            }
        }
        if (candidate == null) {
            return null;
        }
        File updateDir = AppUpdater.resolveUpdateDownloadDir(this);
        if (!AppUpdater.isSafePendingApkPath(updateDir, candidate)) {
            clearPendingInstallApk();
            return null;
        }
        return candidate;
    }

    private void resumePendingApkInstallIfReady(Bundle savedInstanceState) {
        File pending = loadValidatedPendingInstallApk(savedInstanceState);
        if (pending == null) return;
        if (!AppUpdater.needsUnknownSourcesPermission(this)) {
            clearPendingInstallApk();
            handler.post(() -> {
                if (!activityDestroyed.get() && !isFinishing()) {
                    launchApkInstaller(pending);
                }
            });
        } else if (savedInstanceState != null) {
            // Activity was recreated while Settings was open; keep in-memory so installPermissionLauncher consumes it.
            pendingInstallApkFile = pending;
        } else {
            // Cold restart with permission still denied: discard stale pending path.
            clearPendingInstallApk();
        }
    }

    private void installDownloadedApk(File apkFile) {
        if (apkFile == null || !apkFile.isFile()) {
            if (sharedUpdateTaskTerminal
                    && sharedUpdateProgress != null
                    && AppUpdater.STATE_COMPLETED.equals(sharedUpdateProgress.state)
                    && !AppUpdater.isVerifiedApkFileReady(sharedUpdateProgress)) {
                sharedUpdateProgress = null;
                sharedUpdateTargetInfo = null;
                notifyUpdateDownloadObservers();
            }
            Toast.makeText(this, "安装包文件不存在，请重新下载", Toast.LENGTH_SHORT).show();
            return;
        }
        if (AppUpdater.needsUnknownSourcesPermission(this)) {
            savePendingInstallApk(apkFile);
            Toast.makeText(this, "请先开启「允许安装未知应用」，返回后将自动继续安装", Toast.LENGTH_LONG).show();
            try {
                installPermissionLauncher.launch(AppUpdater.buildUnknownSourcesSettingsIntent(this));
            } catch (ActivityNotFoundException e) {
                clearPendingInstallApk();
                launchApkInstaller(apkFile);
            }
            return;
        }
        clearPendingInstallApk();
        launchApkInstaller(apkFile);
    }

    private void launchApkInstaller(File apkFile) {
        try {
            startActivity(AppUpdater.buildInstallApkIntent(this, apkFile));
        } catch (Throwable t) {
            // HIG-40: Never leak raw exception message; provide calm Chinese guidance + official release recovery!
            final String fallbackUrl = (sharedUpdateTargetInfo != null && !sharedUpdateTargetInfo.htmlUrl.isEmpty())
                    ? sharedUpdateTargetInfo.htmlUrl
                    : "https://github.com/EventHorizonXT/Dragonfly/releases";
            Theme.makeDarkAlert(this)
                    .setTitle("无法打开系统安装器")
                    .setMessage("当前设备未能启动安装包安装程序，请确认已授予「安装未知应用」权限，或前往官方发布页下载安装。")
                    .setNegativeButton("关闭", null)
                    .setPositiveButton("前往官方发布页", (d, w) -> openUrlInBrowserOrCopy(fallbackUrl))
                    .show();
        }
    }

    private void openUrlInBrowserOrCopy(String url) {
        if (url == null || url.trim().isEmpty()) {
            Toast.makeText(this, "暂无可用下载链接", Toast.LENGTH_SHORT).show();
            return;
        }
        try {
            Intent intent = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(intent);
        } catch (Throwable t) {
            try {
                ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
                if (cm != null) {
                    cm.setPrimaryClip(ClipData.newPlainText("Dragonfly Update URL", url));
                }
            } catch (Throwable ignored) {
            }
            Toast.makeText(this, "未找到浏览器，已复制下载链接：" + url, Toast.LENGTH_LONG).show();
        }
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
                Toast.makeText(this, "导入失败：" + Theme.humanizeError(err, "请检查配置地址或网络后重试"), Toast.LENGTH_LONG).show();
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
                    // H15: Always force-invalidate spider detail/play/live caches on explicit import or refresh!
                    HybridSpiderService.get().refreshStateSync(getApplicationContext(), true);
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
                    handler.post(() -> Toast.makeText(this, "刷新状态失败：" + Theme.humanizeError(t.getMessage(), "请稍后重试"), Toast.LENGTH_LONG).show());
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
                Toast.makeText(this, "切换失败：" + Theme.humanizeError(err, "请重试或检查配置"), Toast.LENGTH_SHORT).show();
                return;
            }
            JarLoader.get().clear();
            Toast.makeText(this, "已切换到「" + name + "」", Toast.LENGTH_SHORT).show();
            new Thread(() -> {
                try {
                    // H15: Always force-invalidate spider detail/play/live caches on explicit import or refresh!
                    HybridSpiderService.get().refreshStateSync(getApplicationContext(), true);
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
                            Toast.makeText(this, "重命名失败：" + Theme.humanizeError(err, "请重试"), Toast.LENGTH_SHORT).show();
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
                        Toast.makeText(this, "删除失败：" + Theme.humanizeError(err, "请重试"), Toast.LENGTH_SHORT).show();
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

        private static final int TYPE_HEADER = 0;
        private static final int TYPE_ITEM = 1;
        private View headerView;

        void setHeaderView(View header) {
            if (this.headerView == header) return;
            this.headerView = header;
            notifyDataSetChanged();
        }

        boolean hasHeader() {
            return headerView != null;
        }

        boolean isHeaderPosition(int pos) {
            return headerView != null && pos == 0;
        }

        @Override
        public int getItemViewType(int position) {
            return isHeaderPosition(position) ? TYPE_HEADER : TYPE_ITEM;
        }

        final class VH extends RecyclerView.ViewHolder {
            final ImageView cover;
            final TextView badgeTop;
            final View bottomScrim;
            final TextView badgeBottom;
            final TextView title;

            VH(View itemRoot, ImageView cover, TextView badgeTop, View bottomScrim, TextView badgeBottom, TextView title) {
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
            if (viewType == TYPE_HEADER) {
                FrameLayout holder = new FrameLayout(parent.getContext());
                holder.setLayoutParams(new RecyclerView.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
                return new VH(holder, null, null, null, null, null);
            }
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

            // Compact single-line dark frosted site badge (>=11sp Apple HIG legibility floor!)
            TextView badgeTop = new TextView(ctx);
            badgeTop.setTextSize(11f);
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

            // Crisp single-line remark / rating over eased scrim (>=11sp!)
            TextView badgeBottom = new TextView(ctx);
            badgeBottom.setTextSize(11f);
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
            if (isHeaderPosition(position)) {
                FrameLayout host = (FrameLayout) holder.itemView;
                host.removeAllViews();
                if (headerView != null) {
                    ViewGroup oldParent = (ViewGroup) headerView.getParent();
                    if (oldParent != null) oldParent.removeView(headerView);
                    host.addView(headerView, new FrameLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
                }
                return;
            }
            int dataIdx = position - (headerView != null ? 1 : 0);
            Models.VodItem item = data.get(dataIdx);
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
            return data.size() + (headerView != null ? 1 : 0);
        }
    }

    @Override
    protected void onDestroy() {
        activityDestroyed.set(true);
        cancelActiveQrTask();
        activeDialogProgressObserver = null;
        stopSharedUpdatePolling(true);
        if (activeQrDialog != null && activeQrDialog.isShowing()) {
            try {
                activeQrDialog.dismiss();
            } catch (Throwable ignored) {
            }
        }
        if (activeUpdateDialog != null && activeUpdateDialog.isShowing()) {
            try {
                activeUpdateDialog.dismiss();
            } catch (Throwable ignored) {
            }
        }
        activeQrDialog = null;
        activeUpdateDialog = null;
        activeQrLayoutUpdater = null;
        qrExecutor.shutdownNow();
        updateExecutor.shutdownNow();
        updatePrefsExecutor.shutdownNow();
        LocalProxyServer.setLanBridgeStateListener(null);
        handler.removeCallbacksAndMessages(null);
        super.onDestroy();
    }
}
