package dev.dragonfly.android.ui;

import android.app.PictureInPictureParams;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Typeface;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.util.Rational;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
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

import androidx.activity.OnBackPressedCallback;
import androidx.annotation.NonNull;
import androidx.annotation.OptIn;
import androidx.appcompat.app.AppCompatActivity;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.player.ExoPlayerHolder;

/**
 * Fullscreen OLED Cinema Live IPTV Player backed by Media3 ExoPlayer (Apple HIG audited):
 * - Starts cleanly in immersive playback (drawer starts hidden until tapped or on error)
 * - Full Android 13-15 gesture back support via OnBackPressedCallback
 * - Floating touch HUD (channel zapping, line switcher, play/pause, PiP, orientation toggle)
 * - Clean Left Channel Drawer (zero header crowding, separate browsing vs playing group state)
 * - In-window Right-Edge Settings/Source Side Sheet (zero system-bar pop-in, IME-safe!)
 * - 0-9 digit zapping, ↑/↓ channel zapping, ←/→ line switching on Android TV
 */
@OptIn(markerClass = UnstableApi.class)
public class LiveActivity extends AppCompatActivity {
    private FrameLayout rootContainer;
    private ExoPlayer player;
    private PlayerView playerView;
    private ProgressBar loadingSpinner;

    // Floating playback HUD (Mobile/Tablet touch controls)
    private LinearLayout liveHud;
    private TextView hudChannelTitle;
    private TextView hudChannelMeta;
    private Button hudPlayPauseBtn;
    private Button hudLineBtn;
    private boolean hudVisible = false;

    // Left Channel Drawer (inside translucent scrim)
    private FrameLayout drawerScrim;
    private LinearLayout drawerPanel;
    private LinearLayout groupListHost;
    private LinearLayout channelListHost;

    // In-window Right-Edge Settings / Source Side Sheet (no AlertDialog system-bar pop-in!)
    private FrameLayout activeSideSheet;

    private TextView infoBanner;
    private TextView digitOverlay;

    private List<Models.LiveGroupItem> groups = new ArrayList<>();
    private int playingGroupIdx = 0;
    private int playingChannelIdx = 0;
    private int browsingGroupIdx = 0;
    private int activeLineIdx = 0;
    private int liveDecoderMode = ExoPlayerHolder.DECODER_AUTO;
    private String activeStreamUrl = "";
    private final StringBuilder digitBuf = new StringBuilder();
    private final Handler handler = new Handler(Looper.getMainLooper());
    private final List<Button> groupButtons = new ArrayList<>();
    private final List<Button> channelButtons = new ArrayList<>();
    private boolean isLandscape = BuildConfig.IS_TV;
    private long lastBackPressAt = 0L;
    private boolean pausedByLifecycle = false;
    private boolean livePrepared = false;
    private final Runnable showLiveSpinnerTask = () -> {
        if (!isFinishing() && loadingSpinner != null) {
            loadingSpinner.setVisibility(View.VISIBLE);
        }
    };
    private boolean inForeground = false;
    private View sideSheetReturnFocusView;

    private boolean canAutoStartPlayback() {
        return inForeground || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
    }

    private final Runnable hideInfoTask = () -> infoBanner.animate()
            .alpha(0f).setDuration(200).setInterpolator(Theme.easeOut())
            .withEndAction(() -> infoBanner.setVisibility(View.GONE)).start();
    private final Runnable hideHudTask = () -> setHudVisible(false);
    private final Runnable commitDigitsTask = this::commitDigitZap;

    public static void launch(Context ctx) {
        ctx.startActivity(new Intent(ctx, LiveActivity.class));
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Theme.setupEdgeToEdge(this);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
            isLandscape = true;
        } else {
            isLandscape = getResources().getConfiguration().orientation == Configuration.ORIENTATION_LANDSCAPE;
        }
        hideSystemBars();
        liveDecoderMode = ExoPlayerHolder.loadPreferredDecoder(this);

        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                if (activeSideSheet != null) {
                    dismissSideSheet(true);
                    return;
                }
                if (isDrawerOpen()) {
                    setDrawerVisible(false);
                    return;
                }
                if (hudVisible) {
                    setHudVisible(false);
                    return;
                }
                long now = System.currentTimeMillis();
                if (now - lastBackPressAt < 2000L) {
                    finish();
                } else {
                    lastBackPressAt = now;
                    Toast.makeText(LiveActivity.this, "再按一次返回退出直播", Toast.LENGTH_SHORT).show();
                }
            }
        });

        buildUi();
        loadLiveSources(0);
    }

    private void hideSystemBars() {
        Theme.hideImmersiveBars(this);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) hideSystemBars();
    }

    @Override
    public void onConfigurationChanged(@NonNull Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        isLandscape = newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE;
        if (drawerPanel != null) {
            ViewGroup.LayoutParams lp = drawerPanel.getLayoutParams();
            if (lp != null) {
                lp.width = computeDrawerWidthPx();
                drawerPanel.setLayoutParams(lp);
            }
        }
        hideSystemBars();
    }

    private int computeDrawerWidthPx() {
        int screenW = getResources().getDisplayMetrics().widthPixels;
        if (BuildConfig.IS_TV) return Theme.dp(this, 440);
        if (Theme.isTablet(this)) return Theme.dp(this, 390);
        if (isLandscape) {
            return Math.max(Theme.dp(this, 320), Math.min(Theme.dp(this, 380), Math.round(screenW * 0.48f)));
        }
        return Math.min(Theme.dp(this, 348), Math.round(screenW * 0.88f));
    }

    @Override
    protected void onPause() {
        super.onPause();
        inForeground = false;
        boolean inPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        if (!inPip && player != null && (player.isPlaying() || player.getPlayWhenReady())) {
            pausedByLifecycle = true;
            player.pause();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        inForeground = true;
        hideSystemBars();
        if (pausedByLifecycle && player != null) {
            pausedByLifecycle = false;
            player.play();
        }
        syncHudPlayState();
    }

    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (!BuildConfig.IS_TV && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && player != null && player.isPlaying()) {
            enterLivePip();
        }
    }

    private void enterLivePip() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        try {
            dismissSideSheet(false);
            setDrawerVisible(false);
            setHudVisible(false);
            PictureInPictureParams params = new PictureInPictureParams.Builder()
                    .setAspectRatio(new Rational(16, 9))
                    .build();
            enterPictureInPictureMode(params);
        } catch (Throwable ignored) {
        }
    }

    @Override
    public void onPictureInPictureModeChanged(boolean isInPictureInPictureMode, Configuration newConfig) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig);
        if (isInPictureInPictureMode) {
            dismissSideSheet(false);
            setDrawerVisible(false);
            setHudVisible(false);
            if (infoBanner != null) infoBanner.setVisibility(View.GONE);
        }
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xFF000000);
        rootContainer = root;

        playerView = new PlayerView(this);
        playerView.setUseController(false);
        playerView.setBackgroundColor(0xFF000000);
        playerView.setOnClickListener(v -> {
            if (BuildConfig.IS_TV) {
                toggleDrawer();
            } else {
                setHudVisible(!hudVisible);
            }
        });
        root.addView(playerView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        loadingSpinner = new ProgressBar(this);
        root.addView(loadingSpinner, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        // Bottom floating glass channel toast banner (inset-safe + maxWidth clamped)
        infoBanner = new TextView(this);
        infoBanner.setTextColor(Theme.TEXT_PRIMARY);
        infoBanner.setTextSize(13.5f);
        infoBanner.setTypeface(Typeface.DEFAULT_BOLD);
        infoBanner.setSingleLine(true);
        infoBanner.setEllipsize(TextUtils.TruncateAt.END);
        infoBanner.setMaxWidth(Theme.dp(this, 420));
        Theme.applyTabularNums(infoBanner);
        infoBanner.setBackground(Theme.roundedRect(0xD80D111A, Theme.BORDER_ACTIVE, 0.8f, 22f, this));
        infoBanner.setPadding(Theme.dp(this, 16), Theme.dp(this, 8), Theme.dp(this, 16), Theme.dp(this, 8));
        FrameLayout.LayoutParams ibLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        ibLp.bottomMargin = Theme.dp(this, 36);
        ibLp.leftMargin = Theme.dp(this, 24);
        ibLp.rightMargin = Theme.dp(this, 24);
        root.addView(infoBanner, ibLp);

        // Top-right digit zapping overlay (cutout-safe)
        digitOverlay = new TextView(this);
        digitOverlay.setTextColor(Theme.ACCENT_AMBER);
        digitOverlay.setTextSize(34f);
        digitOverlay.setTypeface(Typeface.DEFAULT_BOLD);
        Theme.applyTabularNums(digitOverlay);
        digitOverlay.setBackground(Theme.roundedRect(0xDC0B0E14, Theme.BORDER_ACTIVE, 1.5f, 14f, this));
        digitOverlay.setPadding(Theme.dp(this, 18), Theme.dp(this, 8), Theme.dp(this, 18), Theme.dp(this, 8));
        digitOverlay.setVisibility(View.GONE);
        FrameLayout.LayoutParams digLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP | Gravity.END);
        digLp.topMargin = Theme.dp(this, 36);
        digLp.rightMargin = Theme.dp(this, 36);
        root.addView(digitOverlay, digLp);

        // Touch Floating HUD (Mobile/Tablet)
        if (!BuildConfig.IS_TV) {
            buildTouchHud(root);
        }

        // Left OLED Glass Group + Channel Drawer (starts HIDDEN, inside clickable dim scrim)
        drawerScrim = new FrameLayout(this);
        drawerScrim.setBackgroundColor(0x66060910);
        drawerScrim.setClickable(true);
        drawerScrim.setVisibility(View.GONE);
        drawerScrim.setOnClickListener(v -> setDrawerVisible(false));

        LinearLayout drawer = new LinearLayout(this);
        drawer.setOrientation(LinearLayout.VERTICAL);
        drawer.setClickable(true);
        drawer.setBackgroundColor(0xF00B0E15);
        Theme.applyAllInsetsPadding(drawer, 14, 10, 14, 12);
        drawerPanel = drawer;

        // Clean HIG Drawer Header (max 2 trailing icons — NEVER crushes title on 360dp phones!)
        LinearLayout drawerTop = new LinearLayout(this);
        drawerTop.setOrientation(LinearLayout.HORIZONTAL);
        drawerTop.setGravity(Gravity.CENTER_VERTICAL);

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, Theme.BG_PILL_SUBTLE, "退出直播");
        backBtn.setOnClickListener(v -> finish());
        LinearLayout.LayoutParams bLp = new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40));
        bLp.rightMargin = Theme.dp(this, 8);
        drawerTop.addView(backBtn, bLp);

        TextView hdr = Theme.makeTitle(this, "电视直播", 16f);
        hdr.setSingleLine(true);
        hdr.setEllipsize(TextUtils.TruncateAt.END);
        drawerTop.addView(hdr, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        ImageView settingsBtn = Theme.makeIconButton(this, Icons.Name.SLIDERS, Theme.TEXT_SECONDARY, Theme.BG_PILL_SUBTLE, "直播源与解码设置");
        settingsBtn.setOnClickListener(v -> showLiveSettingsSideSheet());
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40));
        slp.leftMargin = Theme.dp(this, 6);
        drawerTop.addView(settingsBtn, slp);

        ImageView closeBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_MUTED, Theme.BG_PILL_SUBTLE, "收起频道表");
        closeBtn.setOnClickListener(v -> setDrawerVisible(false));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40));
        clp.leftMargin = Theme.dp(this, 6);
        drawerTop.addView(closeBtn, clp);

        drawer.addView(drawerTop, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        View sep = new View(this);
        sep.setBackgroundColor(Theme.BORDER_HAIRLINE);
        LinearLayout.LayoutParams sepLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        sepLp.topMargin = Theme.dp(this, 8);
        sepLp.bottomMargin = Theme.dp(this, 8);
        drawer.addView(sep, sepLp);

        LinearLayout cols = new LinearLayout(this);
        cols.setOrientation(LinearLayout.HORIZONTAL);

        ScrollView groupScroll = new ScrollView(this);
        groupListHost = new LinearLayout(this);
        groupListHost.setOrientation(LinearLayout.VERTICAL);
        groupScroll.addView(groupListHost);
        cols.addView(groupScroll, new LinearLayout.LayoutParams(Theme.dp(this, 112), ViewGroup.LayoutParams.MATCH_PARENT));

        ScrollView chScroll = new ScrollView(this);
        channelListHost = new LinearLayout(this);
        channelListHost.setOrientation(LinearLayout.VERTICAL);
        chScroll.addView(channelListHost);
        LinearLayout.LayoutParams chLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f);
        chLp.leftMargin = Theme.dp(this, 8);
        cols.addView(chScroll, chLp);

        drawer.addView(cols, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        drawerScrim.addView(drawer, new FrameLayout.LayoutParams(
                computeDrawerWidthPx(), ViewGroup.LayoutParams.MATCH_PARENT, Gravity.START));
        root.addView(drawerScrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        setContentView(root);
    }

    private void buildTouchHud(FrameLayout root) {
        liveHud = new LinearLayout(this);
        liveHud.setOrientation(LinearLayout.VERTICAL);
        liveHud.setVisibility(View.GONE);

        // Top floating pill row
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        Theme.applyTopInsetPadding(topBar, 14, 10, 14, 8);

        LinearLayout leftPill = new LinearLayout(this);
        leftPill.setOrientation(LinearLayout.HORIZONTAL);
        leftPill.setGravity(Gravity.CENTER_VERTICAL);
        leftPill.setBackground(Theme.roundedRect(0x700C101A, 0x36FFFFFF, 0.75f, 22f, this));
        leftPill.setPadding(Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 14), Theme.dp(this, 4));

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, 0x22FFFFFF, "返回");
        backBtn.setOnClickListener(v -> finish());
        leftPill.addView(backBtn, new LinearLayout.LayoutParams(Theme.dp(this, 38), Theme.dp(this, 38)));

        LinearLayout titleCol = new LinearLayout(this);
        titleCol.setOrientation(LinearLayout.VERTICAL);
        hudChannelTitle = Theme.makeTitle(this, "电视直播", 14f);
        hudChannelTitle.setSingleLine(true);
        hudChannelTitle.setEllipsize(TextUtils.TruncateAt.END);
        hudChannelMeta = Theme.makeMuted(this, "轻点屏幕切换控制栏", 11f);
        hudChannelMeta.setTextColor(0xCCFFFFFF);
        hudChannelMeta.setSingleLine(true);
        Theme.applyTabularNums(hudChannelMeta);
        titleCol.addView(hudChannelTitle);
        titleCol.addView(hudChannelMeta);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.leftMargin = Theme.dp(this, 8);
        leftPill.addView(titleCol, tlp);

        FrameLayout leftWrap = new FrameLayout(this);
        leftWrap.addView(leftPill, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.START | Gravity.CENTER_VERTICAL));
        LinearLayout.LayoutParams lwLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        lwLp.rightMargin = Theme.dp(this, 10);
        topBar.addView(leftWrap, lwLp);

        LinearLayout rightIcons = new LinearLayout(this);
        rightIcons.setOrientation(LinearLayout.HORIZONTAL);
        rightIcons.setGravity(Gravity.CENTER_VERTICAL);
        rightIcons.setBackground(Theme.roundedRect(0x700C101A, 0x36FFFFFF, 0.75f, 22f, this));
        rightIcons.setPadding(Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 4));

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            ImageView pipBtn = Theme.makeIconButton(this, Icons.Name.PIP, Theme.TEXT_PRIMARY, 0x00000000, "画中画");
            pipBtn.setOnClickListener(v -> enterLivePip());
            rightIcons.addView(pipBtn, new LinearLayout.LayoutParams(Theme.dp(this, 38), Theme.dp(this, 38)));
        }

        ImageView rotBtn = Theme.makeIconButton(this, Icons.Name.FULLSCREEN, Theme.TEXT_PRIMARY, 0x00000000, "横竖屏切换");
        rotBtn.setOnClickListener(v -> {
            isLandscape = !isLandscape;
            setRequestedOrientation(isLandscape
                    ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                    : ActivityInfo.SCREEN_ORIENTATION_PORTRAIT);
            scheduleHideHud();
        });
        rightIcons.addView(rotBtn, new LinearLayout.LayoutParams(Theme.dp(this, 38), Theme.dp(this, 38)));
        topBar.addView(rightIcons);

        liveHud.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        liveHud.addView(new View(this), new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // Bottom floating glass capsule dock (channels, prev/play/next, line switch, settings)
        FrameLayout botHost = new FrameLayout(this);
        Theme.applyBottomInsetPadding(botHost, 14, 4, 14, 12, false);

        HorizontalScrollView hsv = new HorizontalScrollView(this);
        hsv.setHorizontalScrollBarEnabled(false);
        hsv.setHorizontalFadingEdgeEnabled(true);
        hsv.setFadingEdgeLength(Theme.dp(this, 18));

        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.setGravity(Gravity.CENTER_VERTICAL);
        actions.setBackground(Theme.roundedRect(0x780C101A, 0x38FFFFFF, 0.85f, 24f, this));
        actions.setPadding(Theme.dp(this, 10), Theme.dp(this, 7), Theme.dp(this, 10), Theme.dp(this, 7));

        Button chBtn = Theme.makePrimaryButton(this, "频道列表");
        chBtn.setMinHeight(Theme.dp(this, 38));
        chBtn.setMinimumHeight(Theme.dp(this, 38));
        chBtn.setOnClickListener(v -> {
            setHudVisible(false);
            setDrawerVisible(true);
        });
        addHudBtn(actions, chBtn);

        Button prevBtn = Theme.makeChipButton(this, "上一台", false);
        prevBtn.setOnClickListener(v -> { stepChannel(-1); scheduleHideHud(); });
        addHudBtn(actions, prevBtn);

        hudPlayPauseBtn = Theme.makeChipButton(this, "暂停", false);
        hudPlayPauseBtn.setOnClickListener(v -> {
            if (player != null) {
                if (player.isPlaying()) player.pause();
                else player.play();
                syncHudPlayState();
            }
            scheduleHideHud();
        });
        addHudBtn(actions, hudPlayPauseBtn);

        Button nextBtn = Theme.makeChipButton(this, "下一台", false);
        nextBtn.setOnClickListener(v -> { stepChannel(1); scheduleHideHud(); });
        addHudBtn(actions, nextBtn);

        hudLineBtn = Theme.makeChipButton(this, "换线路", false);
        hudLineBtn.setOnClickListener(v -> { stepLine(1); scheduleHideHud(); });
        addHudBtn(actions, hudLineBtn);

        Button setBtn = Theme.makeChipButton(this, "设置", false);
        setBtn.setOnClickListener(v -> {
            setHudVisible(false);
            showLiveSettingsSideSheet();
        });
        LinearLayout.LayoutParams lastLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        actions.addView(setBtn, lastLp);

        hsv.addView(actions);
        botHost.addView(hsv, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL));
        liveHud.addView(botHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        root.addView(liveHud, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
    }

    private void addHudBtn(LinearLayout row, View btn) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 6);
        row.addView(btn, lp);
    }

    private void setHudVisible(boolean visible) {
        if (liveHud == null) return;
        hudVisible = visible;
        liveHud.animate().cancel();
        if (visible) {
            syncHudChannelInfo();
            syncHudPlayState();
            liveHud.setVisibility(View.VISIBLE);
            liveHud.setAlpha(0f);
            liveHud.animate().alpha(1f).setDuration(160).setInterpolator(Theme.easeOut()).start();
            scheduleHideHud();
        } else {
            handler.removeCallbacks(hideHudTask);
            liveHud.animate().alpha(0f).setDuration(140).setInterpolator(Theme.easeOut())
                    .withEndAction(() -> liveHud.setVisibility(View.GONE)).start();
        }
    }

    private void scheduleHideHud() {
        handler.removeCallbacks(hideHudTask);
        if (hudVisible && !isDrawerOpen() && activeSideSheet == null) {
            handler.postDelayed(hideHudTask, 4500L);
        }
    }

    private void syncHudChannelInfo() {
        Models.LiveChannelItem ch = currentChannel();
        if (hudChannelTitle != null) {
            hudChannelTitle.setText(ch != null ? ch.name : "电视直播");
        }
        if (hudChannelMeta != null) {
            String grp = (playingGroupIdx >= 0 && playingGroupIdx < groups.size())
                    ? groups.get(playingGroupIdx).name : "";
            int lines = ch != null ? Math.max(1, ch.urls.size()) : 1;
            hudChannelMeta.setText(grp + " · 线路 " + (activeLineIdx + 1) + "/" + lines
                    + " · " + ExoPlayerHolder.decoderLabel(liveDecoderMode));
        }
        if (hudLineBtn != null) {
            int lines = ch != null ? ch.urls.size() : 0;
            hudLineBtn.setVisibility(lines > 1 ? View.VISIBLE : View.GONE);
            if (lines > 1) {
                hudLineBtn.setText("线路 " + (activeLineIdx + 1) + "/" + lines);
            }
        }
    }

    private void syncHudPlayState() {
        if (hudPlayPauseBtn != null && player != null) {
            hudPlayPauseBtn.setText(player.isPlaying() ? "暂停" : "播放");
        }
    }

    private void loadLiveSources(int startIndex) {
        loadingSpinner.setVisibility(View.VISIBLE);
        showInfo("正在加载直播频道...");
        HybridSpiderService.get().loadLiveCascade(startIndex, new HybridSpiderService.ResultCallback<List<Models.LiveGroupItem>>() {
            @Override
            public void onSuccess(List<Models.LiveGroupItem> data) {
                if (isFinishing()) return;
                groups = data;
                playingGroupIdx = 0;
                playingChannelIdx = 0;
                browsingGroupIdx = 0;
                activeLineIdx = 0;
                renderGroupsAndChannels();
                playChannel(0, 0, 0);
            }

            @Override
            public void onError(String message) {
                if (isFinishing()) return;
                loadingSpinner.setVisibility(View.GONE);
                showInfo(message);
                setDrawerVisible(true);
            }
        });
    }

    private void updateGroupHighlightsInPlace() {
        for (int i = 0; i < groupButtons.size(); i++) {
            boolean active = (i == browsingGroupIdx);
            groupButtons.get(i).setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, active, 10f));
            groupButtons.get(i).setTextColor(active ? Theme.ACCENT_AMBER : Theme.TEXT_SECONDARY);
        }
    }

    private void renderGroupsAndChannels() {
        if (groupButtons.size() != groups.size()) {
            groupListHost.removeAllViews();
            groupButtons.clear();
            for (int i = 0; i < groups.size(); i++) {
                final int gIdx = i;
                Models.LiveGroupItem g = groups.get(i);
                Button btn = Theme.makeChipButton(this, g.name, i == browsingGroupIdx);
                btn.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, i == browsingGroupIdx, 10f));
                btn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
                btn.setOnClickListener(v -> {
                    browsingGroupIdx = gIdx;
                    updateGroupHighlightsInPlace();
                    renderChannelListOnly();
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.bottomMargin = Theme.dp(this, 6);
                groupListHost.addView(btn, lp);
                groupButtons.add(btn);
            }
        } else {
            updateGroupHighlightsInPlace();
        }
        renderChannelListOnly();
    }

    private void renderChannelListOnly() {
        channelListHost.removeAllViews();
        channelButtons.clear();
        if (browsingGroupIdx < 0 || browsingGroupIdx >= groups.size()) return;
        Models.LiveGroupItem curGroup = groups.get(browsingGroupIdx);
        for (int j = 0; j < curGroup.channels.size(); j++) {
            final int cIdx = j;
            Models.LiveChannelItem ch = curGroup.channels.get(j);
            boolean active = (browsingGroupIdx == playingGroupIdx && j == playingChannelIdx);
            String num = String.format(Locale.US, "%02d  ", j + 1);
            String label = num + ch.name + (ch.urls.size() > 1 ? " · " + ch.urls.size() + "源" : "");
            Button btn = Theme.makeChipButton(this, label, active);
            btn.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, active, 10f));
            btn.setGravity(Gravity.START | Gravity.CENTER_VERTICAL);
            Theme.applyTabularNums(btn);
            btn.setOnClickListener(v -> {
                playChannel(browsingGroupIdx, cIdx, 0);
                setDrawerVisible(false);
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.bottomMargin = Theme.dp(this, 6);
            channelListHost.addView(btn, lp);
            channelButtons.add(btn);
        }
    }

    private Models.LiveChannelItem currentChannel() {
        if (playingGroupIdx < 0 || playingGroupIdx >= groups.size()) return null;
        Models.LiveGroupItem g = groups.get(playingGroupIdx);
        if (playingChannelIdx < 0 || playingChannelIdx >= g.channels.size()) return null;
        return g.channels.get(playingChannelIdx);
    }

    private void playChannel(int gIdx, int cIdx, int lineIdx) {
        playChannelWithDecoder(gIdx, cIdx, lineIdx, liveDecoderMode, liveDecoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER);
    }

    private void playChannelWithDecoder(int gIdx, int cIdx, int lineIdx, int decoderMode, boolean triedFfmpeg) {
        if (gIdx < 0 || gIdx >= groups.size()) return;
        Models.LiveGroupItem g = groups.get(gIdx);
        if (cIdx < 0 || cIdx >= g.channels.size()) return;
        Models.LiveChannelItem ch = g.channels.get(cIdx);
        if (ch.urls.isEmpty()) return;

        playingGroupIdx = gIdx;
        playingChannelIdx = cIdx;
        browsingGroupIdx = gIdx;
        activeLineIdx = Math.max(0, Math.min(lineIdx, ch.urls.size() - 1));
        activeStreamUrl = ch.urls.get(activeLineIdx);
        syncHudChannelInfo();

        String modeTag = decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER ? " · FFmpeg软解" : "";
        showInfo(ch.name + "  ·  线路 " + (activeLineIdx + 1) + "/" + ch.urls.size() + modeTag);
        livePrepared = false;
        handler.removeCallbacks(showLiveSpinnerTask);
        loadingSpinner.setVisibility(View.VISIBLE);

        releasePlayer();
        player = ExoPlayerHolder.create(this, ch.headers, decoderMode);
        playerView.setPlayer(player);
        player.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int state) {
                if (state == Player.STATE_READY) {
                    livePrepared = true;
                    handler.removeCallbacks(showLiveSpinnerTask);
                    loadingSpinner.setVisibility(View.GONE);
                } else if (state == Player.STATE_BUFFERING) {
                    if (livePrepared) {
                        handler.removeCallbacks(showLiveSpinnerTask);
                        handler.postDelayed(showLiveSpinnerTask, 380L);
                    } else {
                        loadingSpinner.setVisibility(View.VISIBLE);
                    }
                } else if (state == Player.STATE_IDLE || state == Player.STATE_ENDED) {
                    handler.removeCallbacks(showLiveSpinnerTask);
                    loadingSpinner.setVisibility(View.GONE);
                }
                syncHudPlayState();
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                syncHudPlayState();
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                handler.removeCallbacks(showLiveSpinnerTask);
                loadingSpinner.setVisibility(View.GONE);
                if (decoderMode == ExoPlayerHolder.DECODER_AUTO
                        && !triedFfmpeg
                        && ExoPlayerHolder.isDecoderError(error)) {
                    showInfo(ch.name + " 硬解异常，自动切换 FFmpeg 软解...");
                    playChannelWithDecoder(playingGroupIdx, playingChannelIdx, activeLineIdx,
                            ExoPlayerHolder.DECODER_FFMPEG_PREFER, true);
                    return;
                }
                if (activeLineIdx + 1 < ch.urls.size()) {
                    showInfo(ch.name + " 切至备用线路 " + (activeLineIdx + 2) + "...");
                    playChannel(playingGroupIdx, playingChannelIdx, activeLineIdx + 1);
                } else {
                    showInfo("「" + ch.name + "」暂不可播，可切换频道或外部播放");
                }
            }
        });
        player.setMediaItem(ExoPlayerHolder.buildMediaItem(activeStreamUrl, ch.headers, false));
        player.prepare();
        if (canAutoStartPlayback()) {
            player.play();
        } else {
            player.setPlayWhenReady(false);
            pausedByLifecycle = true;
        }
    }

    private void stepChannel(int delta) {
        if (groups.isEmpty() || playingGroupIdx < 0 || playingGroupIdx >= groups.size()) return;
        Models.LiveGroupItem g = groups.get(playingGroupIdx);
        if (g.channels.isEmpty()) return;
        int next = (playingChannelIdx + delta + g.channels.size()) % g.channels.size();
        playChannel(playingGroupIdx, next, 0);
    }

    private void stepLine(int delta) {
        Models.LiveChannelItem ch = currentChannel();
        if (ch == null || ch.urls.size() <= 1) return;
        int next = (activeLineIdx + delta + ch.urls.size()) % ch.urls.size();
        playChannel(playingGroupIdx, playingChannelIdx, next);
    }

    private void commitDigitZap() {
        String s = digitBuf.toString();
        digitBuf.setLength(0);
        digitOverlay.setVisibility(View.GONE);
        if (s.isEmpty() || groups.isEmpty()) return;
        try {
            int num = Integer.parseInt(s);
            Models.LiveGroupItem g = groups.get(playingGroupIdx);
            if (num >= 1 && num <= g.channels.size()) {
                playChannel(playingGroupIdx, num - 1, 0);
            }
        } catch (Throwable ignored) {
        }
    }

    /**
     * In-window Right-Edge Settings & Live Source Inspector Sheet (Apple HIG):
     * Zero AlertDialog system-bar pop-in, IME-safe ScrollView, Segmented Decoder Control,
     * Repo Live Sources, Custom M3U/TXT URL editor, and External Player launcher.
     */
    private void showLiveSettingsSideSheet() {
        sideSheetReturnFocusView = getCurrentFocus();
        setDrawerVisible(false);
        setHudVisible(false);
        dismissSideSheet(false);
        if (rootContainer == null) return;
        if (playerView != null) {
            playerView.setFocusable(false);
        }

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0x66060910);
        scrim.setClickable(true);
        scrim.setOnClickListener(v -> dismissSideSheet(true));

        int screenW = getResources().getDisplayMetrics().widthPixels;
        int drawerW = BuildConfig.IS_TV
                ? Theme.dp(this, 440)
                : (Theme.isTablet(this)
                ? Theme.dp(this, 380)
                : Math.max(Theme.dp(this, 300), Math.min(Theme.dp(this, 356), Math.round(screenW * (isLandscape ? 0.46f : 0.88f)))));

        LinearLayout drawer = new LinearLayout(this);
        drawer.setOrientation(LinearLayout.VERTICAL);
        drawer.setClickable(true);
        drawer.setBackground(Theme.leftRoundedDrawerBg(this, 0xF20E131E, 0x26FFFFFF, 20f));
        int baseL = Theme.dp(this, 14);
        int baseT = Theme.dp(this, 10);
        int baseR = Theme.dp(this, 14);
        int baseB = Theme.dp(this, 12);
        drawer.setPadding(baseL, baseT, baseR, baseB);
        ViewCompat.setOnApplyWindowInsetsListener(drawer, (v, insets) -> {
            Insets sys = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsetsCompat.Type.ime());
            v.setPadding(baseL, baseT + sys.top, baseR + sys.right, baseB + Math.max(sys.bottom, ime.bottom));
            return insets;
        });

        // Header
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView titleTv = Theme.makeTitle(this, "直播设置与源", 15.5f);
        header.addView(titleTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        ImageView closeBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_SECONDARY, 0x18FFFFFF, "关闭");
        closeBtn.setOnClickListener(v -> dismissSideSheet(true));
        header.addView(closeBtn, new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40)));
        drawer.addView(header);

        View sep = new View(this);
        sep.setBackgroundColor(0x18FFFFFF);
        LinearLayout.LayoutParams sepLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        sepLp.topMargin = Theme.dp(this, 8);
        sepLp.bottomMargin = Theme.dp(this, 8);
        drawer.addView(sep, sepLp);

        ScrollView scroll = new ScrollView(this);
        scroll.setVerticalScrollBarEnabled(true);
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);

        // 1. Decoder Segmented Control
        TextView decLbl = Theme.makeMuted(this, "解码方式（Media3）", 11.5f);
        decLbl.setTypeface(Typeface.DEFAULT_BOLD);
        body.addView(decLbl);

        LinearLayout decTrack = new LinearLayout(this);
        decTrack.setOrientation(LinearLayout.HORIZONTAL);
        decTrack.setBackground(Theme.roundedRect(0x14FFFFFF, 0x1AFFFFFF, 0.6f, 10f, this));
        int sp = Theme.dp(this, 3);
        decTrack.setPadding(sp, sp, sp, sp);
        String[] decLabels = new String[]{"智能硬解", "纯硬解", "FFmpeg 软解"};
        int[] decValues = new int[]{ExoPlayerHolder.DECODER_AUTO, ExoPlayerHolder.DECODER_HW_ONLY, ExoPlayerHolder.DECODER_FFMPEG_PREFER};
        List<TextView> segViews = new ArrayList<>();
        Runnable refreshSeg = () -> {
            for (int i = 0; i < segViews.size(); i++) {
                boolean active = (liveDecoderMode == decValues[i]);
                TextView tv = segViews.get(i);
                tv.setBackground(Theme.focusableCardBg(this, Color.TRANSPARENT, active, 7.5f));
                tv.setTextColor(active ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_SECONDARY);
                tv.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
            }
        };
        for (int i = 0; i < decLabels.length; i++) {
            final int val = decValues[i];
            TextView tv = new TextView(this);
            tv.setText(decLabels[i]);
            tv.setTextSize(12f);
            tv.setGravity(Gravity.CENTER);
            tv.setFocusable(true);
            tv.setClickable(true);
            tv.setOnClickListener(v -> {
                liveDecoderMode = val;
                ExoPlayerHolder.savePreferredDecoder(this, liveDecoderMode);
                refreshSeg.run();
                playChannel(playingGroupIdx, playingChannelIdx, activeLineIdx);
            });
            segViews.add(tv);
            decTrack.addView(tv, new LinearLayout.LayoutParams(0, Theme.dp(this, 34), 1f));
        }
        refreshSeg.run();
        LinearLayout.LayoutParams dtLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 40));
        dtLp.topMargin = Theme.dp(this, 6);
        body.addView(decTrack, dtLp);

        // 2. External Player Row
        Button extBtn = Theme.makeChipButton(this, "外部播放器打开当前频道 (MX / VLC / Kodi)", false);
        extBtn.setOnClickListener(v -> {
            dismissSideSheet(false);
            Models.LiveChannelItem ch = currentChannel();
            ExoPlayerHolder.openExternalPlayer(this, activeStreamUrl, ch != null ? ch.name : "直播");
        });
        LinearLayout.LayoutParams extLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        extLp.topMargin = Theme.dp(this, 10);
        body.addView(extBtn, extLp);

        // 3. Built-in Repo Live Sources
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        if (repo != null && !repo.lives.isEmpty()) {
            TextView repoLbl = Theme.makeMuted(this, "仓库内置直播源（" + repo.lives.size() + "）", 11.5f);
            repoLbl.setTypeface(Typeface.DEFAULT_BOLD);
            LinearLayout.LayoutParams rlLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlLp.topMargin = Theme.dp(this, 14);
            rlLp.bottomMargin = Theme.dp(this, 6);
            body.addView(repoLbl, rlLp);

            LinearLayout repoGroup = new LinearLayout(this);
            repoGroup.setOrientation(LinearLayout.VERTICAL);
            repoGroup.setBackground(Theme.insetGroupedBg(this));
            Theme.clipRounded(repoGroup, 12f);
            for (int i = 0; i < repo.lives.size(); i++) {
                final int idx = i;
                if (i > 0) {
                    View d = new View(this);
                    d.setBackgroundColor(0x14FFFFFF);
                    repoGroup.addView(d, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1));
                }
                TextView row = new TextView(this);
                row.setText(repo.lives.get(i).name);
                row.setTextColor(Theme.TEXT_PRIMARY);
                row.setTextSize(13.5f);
                row.setSingleLine(true);
                row.setEllipsize(TextUtils.TruncateAt.END);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setFocusable(true);
                row.setClickable(true);
                row.setBackground(Theme.focusableCardBg(this, Color.TRANSPARENT, false, 8f));
                row.setMinimumHeight(Theme.dp(this, 42));
                row.setPadding(Theme.dp(this, 12), Theme.dp(this, 8), Theme.dp(this, 12), Theme.dp(this, 8));
                Theme.attachPressFeedback(row, 0.985f);
                row.setOnClickListener(v -> {
                    dismissSideSheet(true);
                    CoreBridge.getKv("custom_live_url", (ok, env, err) -> {
                        if (isFinishing()) return;
                        String customUrl = (ok && env != null && !env.isNull("data")) ? env.optString("data", "") : "";
                        int offset = !customUrl.trim().isEmpty() ? 1 : 0;
                        loadLiveSources(idx + offset);
                    });
                });
                repoGroup.addView(row, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            }
            body.addView(repoGroup);
        }

        // 4. Custom M3U / TXT Live Source Editor (in-window, IME-safe!)
        TextView customLbl = Theme.makeMuted(this, "独立自定义直播源 (M3U / TXT)", 11.5f);
        customLbl.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams clLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clLp.topMargin = Theme.dp(this, 14);
        clLp.bottomMargin = Theme.dp(this, 6);
        body.addView(customLbl, clLp);

        EditText nameEt = Theme.makeInput(this, "直播源名称（选填）");
        EditText urlEt = Theme.makeInput(this, "http(s):// M3U 或 TXT 直播源地址");
        CoreBridge.getKv("custom_live_name", (ok, env, err) -> {
            if (ok && env != null && !env.isNull("data") && !isFinishing()) {
                nameEt.setText(env.optString("data", ""));
            }
        });
        CoreBridge.getKv("custom_live_url", (ok, env, err) -> {
            if (ok && env != null && !env.isNull("data") && !isFinishing()) {
                urlEt.setText(env.optString("data", ""));
            }
        });
        body.addView(nameEt);
        LinearLayout.LayoutParams uLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        uLp.topMargin = Theme.dp(this, 8);
        body.addView(urlEt, uLp);

        Button saveBtn = Theme.makePrimaryButton(this, "保存并加载自定义源");
        saveBtn.setOnClickListener(v -> {
            String newUrl = urlEt.getText().toString().trim();
            String newName = nameEt.getText().toString().trim();
            dismissSideSheet(true);
            CoreBridge.setKv("custom_live_name", newName, (ok1, e1, er1) ->
                    CoreBridge.setKv("custom_live_url", newUrl, (ok2, e2, er2) -> {
                        if (!isFinishing()) loadLiveSources(0);
                    }));
        });
        LinearLayout.LayoutParams sbLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        sbLp.topMargin = Theme.dp(this, 10);
        body.addView(saveBtn, sbLp);

        scroll.addView(body);
        drawer.addView(scroll, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        scrim.setTag(drawer);
        scrim.addView(drawer, new FrameLayout.LayoutParams(drawerW, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.END));
        activeSideSheet = scrim;
        rootContainer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        ViewCompat.requestApplyInsets(drawer);

        scrim.setAlpha(0f);
        drawer.setTranslationX(drawerW);
        scrim.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
        drawer.animate().translationX(0f).setDuration(220).setInterpolator(Theme.easeOut()).start();
        if (BuildConfig.IS_TV && !segViews.isEmpty()) {
            int focusIdx = 0;
            for (int i = 0; i < decValues.length; i++) {
                if (decValues[i] == liveDecoderMode) {
                    focusIdx = i;
                    break;
                }
            }
            segViews.get(focusIdx).requestFocus();
        }
    }

    private void dismissSideSheet(boolean animate) {
        if (activeSideSheet != null && rootContainer != null) {
            final FrameLayout closing = activeSideSheet;
            activeSideSheet = null;
            Object tag = closing.getTag();
            if (animate && tag instanceof View) {
                View drawer = (View) tag;
                int dist = drawer.getWidth() > 0 ? drawer.getWidth() : Theme.dp(this, 340);
                closing.animate().cancel();
                drawer.animate().cancel();
                closing.animate().alpha(0f).setDuration(150).setInterpolator(Theme.easeOut()).start();
                drawer.animate().translationX(dist).setDuration(170).setInterpolator(Theme.easeOut())
                        .withEndAction(() -> {
                            if (closing.getParent() == rootContainer) rootContainer.removeView(closing);
                        }).start();
            } else {
                closing.animate().cancel();
                if (closing.getParent() == rootContainer) rootContainer.removeView(closing);
            }
            if (playerView != null && !isDrawerOpen()) {
                playerView.setFocusable(true);
            }
            if (sideSheetReturnFocusView != null && sideSheetReturnFocusView.isAttachedToWindow()
                    && sideSheetReturnFocusView.getVisibility() == View.VISIBLE) {
                sideSheetReturnFocusView.requestFocus();
            } else if (playerView != null && !isDrawerOpen()) {
                playerView.requestFocus();
            }
            sideSheetReturnFocusView = null;
        }
        hideSystemBars();
    }

    private boolean isDrawerOpen() {
        return drawerScrim != null && drawerScrim.getVisibility() == View.VISIBLE;
    }

    private void setDrawerVisible(boolean show) {
        if (drawerScrim == null) return;
        drawerScrim.animate().cancel();
        if (playerView != null) {
            playerView.setFocusable(!show && activeSideSheet == null);
        }
        if (show) {
            browsingGroupIdx = playingGroupIdx;
            renderGroupsAndChannels();
            drawerScrim.setVisibility(View.VISIBLE);
            drawerScrim.setAlpha(0f);
            drawerScrim.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
            if (playingChannelIdx >= 0 && playingChannelIdx < channelButtons.size()) {
                channelButtons.get(playingChannelIdx).requestFocus();
            } else if (!groupButtons.isEmpty()) {
                groupButtons.get(Math.max(0, Math.min(browsingGroupIdx, groupButtons.size() - 1))).requestFocus();
            }
        } else {
            drawerScrim.animate().alpha(0f).setDuration(140).setInterpolator(Theme.easeOut())
                    .withEndAction(() -> drawerScrim.setVisibility(View.GONE)).start();
        }
    }

    private void toggleDrawer() {
        setDrawerVisible(!isDrawerOpen());
    }

    private void showInfo(String text) {
        infoBanner.animate().cancel();
        infoBanner.setText(text);
        infoBanner.setAlpha(1f);
        infoBanner.setVisibility(View.VISIBLE);
        handler.removeCallbacks(hideInfoTask);
        handler.postDelayed(hideInfoTask, 4200L);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (activeSideSheet != null) {
            if (keyCode == KeyEvent.KEYCODE_BACK || keyCode == KeyEvent.KEYCODE_MENU) {
                dismissSideSheet(true);
                return true;
            }
            return super.onKeyDown(keyCode, event);
        }
        if (keyCode >= KeyEvent.KEYCODE_0 && keyCode <= KeyEvent.KEYCODE_9) {
            digitBuf.append((char) ('0' + (keyCode - KeyEvent.KEYCODE_0)));
            digitOverlay.setText(digitBuf.toString());
            digitOverlay.setVisibility(View.VISIBLE);
            handler.removeCallbacks(commitDigitsTask);
            handler.postDelayed(commitDigitsTask, 1200L);
            return true;
        }
        if (!isDrawerOpen()) {
            if (keyCode == KeyEvent.KEYCODE_DPAD_CENTER || keyCode == KeyEvent.KEYCODE_ENTER) {
                toggleDrawer();
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_UP || keyCode == KeyEvent.KEYCODE_PAGE_UP) {
                stepChannel(-1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_DOWN || keyCode == KeyEvent.KEYCODE_PAGE_DOWN) {
                stepChannel(1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_LEFT) {
                stepLine(-1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_DPAD_RIGHT) {
                stepLine(1);
                return true;
            } else if (keyCode == KeyEvent.KEYCODE_MENU) {
                showLiveSettingsSideSheet();
                return true;
            }
        }
        return super.onKeyDown(keyCode, event);
    }

    private void releasePlayer() {
        if (player != null) {
            try {
                player.release();
            } catch (Throwable ignored) {
            }
            player = null;
        }
    }

    @Override
    protected void onDestroy() {
        handler.removeCallbacksAndMessages(null);
        releasePlayer();
        super.onDestroy();
    }
}
