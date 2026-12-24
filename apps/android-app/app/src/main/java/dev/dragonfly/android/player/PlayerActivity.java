package dev.dragonfly.android.player;

import android.app.PictureInPictureParams;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.database.Cursor;
import android.graphics.Color;
import android.graphics.Typeface;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.media.PlaybackParams;
import android.media.TimedText;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.OpenableColumns;
import android.text.TextUtils;
import android.util.Rational;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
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
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;

import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.annotation.NonNull;
import androidx.annotation.OptIn;
import androidx.appcompat.app.AppCompatActivity;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.Tracks;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;

import com.google.android.material.bottomsheet.BottomSheetDialog;

import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.ui.Icons;
import dev.dragonfly.android.ui.ImageHelper;
import dev.dragonfly.android.ui.Theme;

/**
 * Fullscreen OLED Cinema Player supporting Mobile, Tablet, and 10-foot Android TV:
 * - Full Embedded + External Subtitle management (MKV/MP4/HLS embedded tracks + spider/WebDAV subs
 *   + local SAF `.srt/.ass/.ssa/.vtt` file picker + remote subtitle URL + Cinema typography/size)
 * - Unified "播放器与解码" selector: Media3 (Auto / HW-Only / FFmpeg SW) + System MediaPlayer + External Player
 * - Dedicated TV Remote Ergonomics: accumulative ←/→ seek, ↑ episode list, ↓ control dock,
 *   MENU quick settings hub, strict D-pad focus-trapped centered gray-scrim modal panels,
 *   auto-focus active item, and clean focus restoration on Back.
 */
@OptIn(markerClass = UnstableApi.class)
public class PlayerActivity extends AppCompatActivity {
    public static final String EXTRA_DETAIL = "extra_detail";
    public static final String EXTRA_LINE_INDEX = "extra_line_index";
    public static final String EXTRA_EPISODE_INDEX = "extra_episode_index";
    public static final String EXTRA_START_POS = "extra_start_pos";
    public static final String EXTRA_PRE_URL = "extra_pre_url";
    public static final String EXTRA_PRE_HEADERS = "extra_pre_headers";
    public static final String EXTRA_PRE_VARIANTS = "extra_pre_variants";
    public static final String EXTRA_PRE_SUBTITLES = "extra_pre_subtitles";

    private Models.VodDetailItem detail;
    private int lineIndex = 0;
    private int episodeIndex = 0;
    private int activeHistoryLineIdx = 0;
    private int activeHistoryEpIdx = 0;
    private long pendingResumeMs = 0L;
    private String currentResolvedUrl = "";
    private HashMap<String, String> currentHeaders = new HashMap<>();
    private boolean forceLocalProxy = false;
    private int playerEngine = ExoPlayerHolder.ENGINE_EXO;
    private int decoderMode = ExoPlayerHolder.DECODER_AUTO;
    private int subtitleSizePreset = ExoPlayerHolder.SUB_SIZE_NORMAL;
    private boolean userDisabledSubtitles = false;
    private boolean autoSwitchedFfmpeg = false;
    private int scalingModeIdx = 0;
    private float currentSpeed = 1.0f;

    // Dual in-app engine views
    private FrameLayout rootContainer;
    private ExoPlayer player;
    private PlayerView playerView;
    private SurfaceView systemSurfaceView;
    private MediaPlayer systemPlayer;
    private boolean systemSurfaceReady = false;
    private int systemSelectedSubTrackIdx = -1;
    private TextView systemSubtitleView;
    private String pendingSystemUrl = "";
    private long pendingSystemResumeMs = 0L;

    private View osdRoot;
    private TextView titleView;
    private TextView subtitleView;
    private TextView statusCenterView;
    private ProgressBar loadingSpinner;
    private SeekBar seekBar;
    private TextView timePosView;
    private TextView timeDurView;
    private Button playPauseBtn;
    private Button subtitleBtn;
    private Button engineBtn;
    private Button speedBtn;
    private Button scaleBtn;
    private Button qualityBtn;
    private Button lockBtn;
    private ImageView unlockFloatingBtn;
    private LinearLayout actionRowRef;

    // Centered focus-trapped TV modal & QR overlays
    private FrameLayout activeModalOverlay;
    private View modalReturnFocusView;
    private FrameLayout qrOverlayScrim;

    // Mobile local external subtitle file picker (SAF)
    private ActivityResultLauncher<String[]> subtitleFilePicker;
    private int pendingSelectExternalSubIdx = -1;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private boolean osdVisible = true;
    private boolean screenLocked = false;
    private boolean userSeeking = false;
    private boolean hasPreparedCurrent = false;
    private long lastHistorySaveAt = 0L;
    private long lastBackPressAt = 0L;
    private long lastTapUpAt = 0L;
    private long playReqSeq = 0L;
    private WebViewSniffer.CancelHandle activePlayCancel;
    private ArrayList<Models.QualityVariant> currentVariants = new ArrayList<>();
    private ArrayList<Models.SubtitleItem> currentSubtitles = new ArrayList<>();
    private final Runnable hideCenterBannerTask = this::hideCenterBanner;

    // TV accumulative D-pad seek state (smooth rapid ←/→ without stuttering)
    private boolean tvSeekPending = false;
    private long tvSeekAccumTargetMs = 0L;
    private final Runnable commitTvSeekTask = () -> {
        if (!tvSeekPending) return;
        tvSeekPending = false;
        seekActiveTo(tvSeekAccumTargetMs);
        hideCenterBannerDelayed();
    };

    // Touch gesture tracking (Mobile)
    private float touchStartX, touchStartY;
    private int gestureMode = 0; // 0=none, 1=seek, 2=brightness, 3=volume, 4=hold2x
    private long gestureStartPos = 0L;
    private long gestureSeekTarget = 0L;
    private float gestureStartBright = 0.5f;
    private int gestureStartVol = 0;
    private int maxAudioVol = 15;
    private AudioManager audioManager;

    private final Runnable hideOsdTask = () -> {
        if (activeModalOverlay == null) {
            setOsdVisible(false);
        }
    };
    private final Runnable hold2xTask = () -> {
        if (gestureMode == 0 && isActivePlaying()) {
            gestureMode = 4;
            applyActiveSpeed(2.0f);
            showCenterBanner("2.0x 倍速播放中");
        }
    };
    private final Runnable tickTask = new Runnable() {
        @Override
        public void run() {
            if (hasActivePlayer()) {
                long pos = getActivePositionMs();
                long dur = getActiveDurationMs();
                if (!userSeeking && !tvSeekPending) {
                    timePosView.setText(Models.formatDuration(pos));
                    timeDurView.setText(Models.formatDuration(dur));
                    if (dur > 0) {
                        seekBar.setMax(1000);
                        seekBar.setProgress((int) ((pos * 1000L) / dur));
                    }
                }
                long now = System.currentTimeMillis();
                if (pos > 3000L && now - lastHistorySaveAt > 10_000L) {
                    lastHistorySaveAt = now;
                    saveWatchHistory(pos, dur);
                }
            }
            handler.postDelayed(this, 500L);
        }
    };

    public static void launch(
            Context ctx,
            Models.VodDetailItem detail,
            int lineIdx,
            int epIdx,
            long startPosMs,
            String preUrl,
            HashMap<String, String> preHeaders) {
        launch(ctx, detail, lineIdx, epIdx, startPosMs, preUrl, preHeaders, null, null);
    }

    public static void launch(
            Context ctx,
            Models.VodDetailItem detail,
            int lineIdx,
            int epIdx,
            long startPosMs,
            String preUrl,
            HashMap<String, String> preHeaders,
            ArrayList<Models.QualityVariant> preVariants,
            ArrayList<Models.SubtitleItem> preSubtitles) {
        Intent it = new Intent(ctx, PlayerActivity.class);
        it.putExtra(EXTRA_DETAIL, detail);
        it.putExtra(EXTRA_LINE_INDEX, lineIdx);
        it.putExtra(EXTRA_EPISODE_INDEX, epIdx);
        it.putExtra(EXTRA_START_POS, startPosMs);
        if (preUrl != null) it.putExtra(EXTRA_PRE_URL, preUrl);
        if (preHeaders != null) it.putExtra(EXTRA_PRE_HEADERS, preHeaders);
        if (preVariants != null && !preVariants.isEmpty()) it.putExtra(EXTRA_PRE_VARIANTS, preVariants);
        if (preSubtitles != null && !preSubtitles.isEmpty()) it.putExtra(EXTRA_PRE_SUBTITLES, preSubtitles);
        ctx.startActivity(it);
    }

    @SuppressWarnings("unchecked")
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Theme.setupEdgeToEdge(this);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE);
        hideSystemBars();

        subtitleFilePicker = registerForActivityResult(
                new ActivityResultContracts.OpenDocument(),
                uri -> {
                    hideSystemBars();
                    if (uri != null) {
                        onLocalSubtitlePicked(uri);
                    }
                });

        playerEngine = ExoPlayerHolder.loadPreferredEngine(this);
        decoderMode = ExoPlayerHolder.loadPreferredDecoder(this);
        subtitleSizePreset = ExoPlayerHolder.loadSubtitleSizePreset(this);

        audioManager = (AudioManager) getSystemService(AUDIO_SERVICE);
        if (audioManager != null) {
            maxAudioVol = Math.max(1, audioManager.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
        }

        detail = (Models.VodDetailItem) getIntent().getSerializableExtra(EXTRA_DETAIL);
        lineIndex = Math.max(0, getIntent().getIntExtra(EXTRA_LINE_INDEX, 0));
        episodeIndex = Math.max(0, getIntent().getIntExtra(EXTRA_EPISODE_INDEX, 0));
        pendingResumeMs = Math.max(0L, getIntent().getLongExtra(EXTRA_START_POS, 0L));
        String preUrl = getIntent().getStringExtra(EXTRA_PRE_URL);
        HashMap<String, String> preHeaders = (HashMap<String, String>) getIntent().getSerializableExtra(EXTRA_PRE_HEADERS);
        ArrayList<Models.QualityVariant> preVariants =
                (ArrayList<Models.QualityVariant>) getIntent().getSerializableExtra(EXTRA_PRE_VARIANTS);
        ArrayList<Models.SubtitleItem> preSubtitles =
                (ArrayList<Models.SubtitleItem>) getIntent().getSerializableExtra(EXTRA_PRE_SUBTITLES);

        if (detail == null || detail.playLines.isEmpty()) {
            Toast.makeText(this, "当前影片暂无可播放剧集", Toast.LENGTH_SHORT).show();
            finish();
            return;
        }
        if (lineIndex >= detail.playLines.size()) lineIndex = 0;
        if (episodeIndex >= detail.playLines.get(lineIndex).episodes.size()) episodeIndex = 0;
        activeHistoryLineIdx = lineIndex;
        activeHistoryEpIdx = episodeIndex;
        if (preVariants != null) currentVariants = new ArrayList<>(preVariants);
        if (preSubtitles != null) currentSubtitles = new ArrayList<>(preSubtitles);

        buildUi();

        if (preUrl != null && !preUrl.trim().isEmpty()) {
            currentResolvedUrl = preUrl.trim();
            currentHeaders = preHeaders != null ? preHeaders : new HashMap<>();
            if (ImageHelper.looksLikeQrImageUrl(currentResolvedUrl)) {
                loadingSpinner.setVisibility(View.GONE);
                showCenteredQrOverlay(
                        currentResolvedUrl,
                        currentHeaders,
                        "网盘扫码授权",
                        "请使用对应网盘 App 扫描二维码，授权完成后点击下方按钮重新加载",
                        pendingResumeMs);
                return;
            }
            if (qualityBtn != null && currentVariants.size() > 1) {
                qualityBtn.setVisibility(View.VISIBLE);
                qualityBtn.setText(currentVariants.get(0).label);
                updateActionRowFocusChain();
            }
            startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, pendingResumeMs);
        } else {
            resolveAndPlayCurrent(pendingResumeMs);
        }
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xFF000000);
        rootContainer = root;

        // 1. Media3 ExoPlayer stage (with Cinema SubtitleView)
        playerView = new PlayerView(this);
        playerView.setUseController(false);
        playerView.setKeepScreenOn(true);
        playerView.setBackgroundColor(0xFF000000);
        ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), subtitleSizePreset, BuildConfig.IS_TV);
        root.addView(playerView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // 2. Android System MediaPlayer SurfaceView (shown when user picks "系统原生")
        systemSurfaceView = new SurfaceView(this);
        systemSurfaceView.setVisibility(View.GONE);
        systemSurfaceView.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override
            public void surfaceCreated(@NonNull SurfaceHolder holder) {
                systemSurfaceReady = true;
                if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && !pendingSystemUrl.isEmpty()) {
                    String u = pendingSystemUrl;
                    long r = pendingSystemResumeMs;
                    pendingSystemUrl = "";
                    startSystemMediaPlayer(u, currentHeaders, r);
                }
            }

            @Override
            public void surfaceChanged(@NonNull SurfaceHolder holder, int format, int width, int height) {
            }

            @Override
            public void surfaceDestroyed(@NonNull SurfaceHolder holder) {
                systemSurfaceReady = false;
                if (systemPlayer != null) {
                    long savedPos = getActivePositionMs();
                    String savedUrl = currentResolvedUrl;
                    try {
                        systemPlayer.setDisplay(null);
                    } catch (Throwable ignored) {
                    }
                    releasePlayer();
                    if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && !savedUrl.isEmpty()) {
                        pendingSystemUrl = savedUrl;
                        pendingSystemResumeMs = savedPos;
                    }
                }
            }
        });
        root.addView(systemSurfaceView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER));

        // Subtitle overlay for System MediaPlayer timed-text tracks
        systemSubtitleView = new TextView(this);
        systemSubtitleView.setTextColor(0xFFF8FAFC);
        systemSubtitleView.setTypeface(Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD));
        systemSubtitleView.setGravity(Gravity.CENTER);
        systemSubtitleView.setBackground(Theme.roundedRect(0xA6080B12, 0, 0f, 8f, this));
        systemSubtitleView.setPadding(Theme.dp(this, 14), Theme.dp(this, 6), Theme.dp(this, 14), Theme.dp(this, 6));
        systemSubtitleView.setShadowLayer(4f, 0f, 2f, 0xDD000000);
        systemSubtitleView.setVisibility(View.GONE);
        applySystemSubtitleSize();
        FrameLayout.LayoutParams sysSubLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        sysSubLp.bottomMargin = Theme.dp(this, 36);
        sysSubLp.leftMargin = Theme.dp(this, 32);
        sysSubLp.rightMargin = Theme.dp(this, 32);
        root.addView(systemSubtitleView, sysSubLp);

        View gestureLayer = new View(this);
        gestureLayer.setOnTouchListener(this::handleStageTouch);
        root.addView(gestureLayer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Center Loading + Frosted Gesture HUD
        LinearLayout centerBox = new LinearLayout(this);
        centerBox.setOrientation(LinearLayout.VERTICAL);
        centerBox.setGravity(Gravity.CENTER);
        loadingSpinner = new ProgressBar(this);
        loadingSpinner.setVisibility(View.VISIBLE);
        centerBox.addView(loadingSpinner);

        statusCenterView = new TextView(this);
        statusCenterView.setTextColor(Theme.TEXT_PRIMARY);
        statusCenterView.setTextSize(14.5f);
        statusCenterView.setTypeface(Typeface.DEFAULT_BOLD);
        Theme.applyTabularNums(statusCenterView);
        statusCenterView.setBackground(Theme.roundedRect(0xD80D111A, Theme.BORDER_ACTIVE, 0.8f, 22f, this));
        statusCenterView.setPadding(Theme.dp(this, 18), Theme.dp(this, 9), Theme.dp(this, 18), Theme.dp(this, 9));
        statusCenterView.setVisibility(View.GONE);
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clp.topMargin = Theme.dp(this, 10);
        centerBox.addView(statusCenterView, clp);
        root.addView(centerBox, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        // Full OSD overlay
        LinearLayout osd = new LinearLayout(this);
        osd.setOrientation(LinearLayout.VERTICAL);
        osdRoot = osd;

        // Top Bar (Apple TV floating translucent pill)
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        Theme.applyTopInsetPadding(topBar, 18, 10, 18, 8);

        LinearLayout leftPill = new LinearLayout(this);
        leftPill.setOrientation(LinearLayout.HORIZONTAL);
        leftPill.setGravity(Gravity.CENTER_VERTICAL);
        leftPill.setBackground(Theme.roundedRect(0x620C101A, 0x36FFFFFF, 0.75f, 22f, this));
        leftPill.setPadding(Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 14), Theme.dp(this, 4));

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, 0x22FFFFFF, "返回");
        if (BuildConfig.IS_TV) backBtn.setFocusable(false);
        backBtn.setOnClickListener(v -> finish());
        leftPill.addView(backBtn, new LinearLayout.LayoutParams(Theme.dp(this, 34), Theme.dp(this, 34)));

        LinearLayout titleCol = new LinearLayout(this);
        titleCol.setOrientation(LinearLayout.VERTICAL);
        titleView = Theme.makeTitle(this, detail.title, 14.5f);
        titleView.setSingleLine(true);
        titleView.setEllipsize(TextUtils.TruncateAt.END);
        subtitleView = Theme.makeMuted(this, currentEpisodeLabel(), 11f);
        subtitleView.setTextColor(0xCCFFFFFF);
        subtitleView.setSingleLine(true);
        subtitleView.setEllipsize(TextUtils.TruncateAt.END);
        Theme.applyTabularNums(subtitleView);
        titleCol.addView(titleView);
        titleCol.addView(subtitleView);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tlp.leftMargin = Theme.dp(this, 10);
        leftPill.addView(titleCol, tlp);

        LinearLayout.LayoutParams lpLeft = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        lpLeft.rightMargin = Theme.dp(this, 12);
        FrameLayout leftHolder = new FrameLayout(this);
        leftHolder.addView(leftPill, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.START | Gravity.CENTER_VERTICAL));
        topBar.addView(leftHolder, lpLeft);

        if (!BuildConfig.IS_TV) {
            LinearLayout extPill = Theme.makeIconPill(this, Icons.Name.EXTERNAL, "外部播放", null, false);
            extPill.setBackground(Theme.roundedRect(0x620C101A, 0x36FFFFFF, 0.75f, 20f, this));
            extPill.setOnClickListener(v -> openExternalCurrent());
            topBar.addView(extPill);
        }

        osd.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        View midSpacer = new View(this);
        midSpacer.setClickable(false);
        osd.addView(midSpacer, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // Bottom Floating Translucent Liquid Glass Capsule Dock
        FrameLayout bottomHost = new FrameLayout(this);
        Theme.applyBottomInsetPadding(bottomHost, 16, 4, 16, 12, false);

        LinearLayout bottomBar = new LinearLayout(this);
        bottomBar.setOrientation(LinearLayout.VERTICAL);
        bottomBar.setBackground(Theme.roundedRect(0x740C101A, 0x38FFFFFF, 0.85f, 24f, this));
        bottomBar.setPadding(Theme.dp(this, 14), Theme.dp(this, 8), Theme.dp(this, 14), Theme.dp(this, 8));

        // Timeline row
        LinearLayout timeRow = new LinearLayout(this);
        timeRow.setOrientation(LinearLayout.HORIZONTAL);
        timeRow.setGravity(Gravity.CENTER_VERTICAL);
        timePosView = Theme.makeTitle(this, "00:00", 12.5f);
        timePosView.setTextColor(Theme.ACCENT_AMBER);
        Theme.applyTabularNums(timePosView);
        seekBar = new SeekBar(this);
        seekBar.setId(View.generateViewId());
        seekBar.setMax(1000);
        seekBar.setFocusable(BuildConfig.IS_TV);
        seekBar.setKeyProgressIncrement(25);
        if (BuildConfig.IS_TV) {
            seekBar.setBackground(Theme.focusableCardBg(this, 0x00000000, false, 8f));
            seekBar.setPadding(Theme.dp(this, 8), Theme.dp(this, 6), Theme.dp(this, 8), Theme.dp(this, 6));
        }
        seekBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar sb, int progress, boolean fromUser) {
                if (fromUser && hasActivePlayer()) {
                    long dur = getActiveDurationMs();
                    if (dur > 0) {
                        long target = (dur * progress) / 1000L;
                        timePosView.setText(Models.formatDuration(target));
                        if (BuildConfig.IS_TV && !userSeeking) {
                            tvSeekAccumTargetMs = target;
                            tvSeekPending = true;
                            showCenterBanner("跳转 · " + Models.formatDuration(target)
                                    + " / " + Models.formatDuration(dur));
                            handler.removeCallbacks(commitTvSeekTask);
                            handler.postDelayed(commitTvSeekTask, 320L);
                            scheduleHideOsd();
                        }
                    }
                }
            }

            @Override
            public void onStartTrackingTouch(SeekBar sb) {
                userSeeking = true;
                handler.removeCallbacks(hideOsdTask);
            }

            @Override
            public void onStopTrackingTouch(SeekBar sb) {
                userSeeking = false;
                long dur = getActiveDurationMs();
                if (dur > 0) {
                    seekActiveTo((dur * sb.getProgress()) / 1000L);
                }
                scheduleHideOsd();
            }
        });
        timeDurView = Theme.makeMuted(this, "00:00", 12.5f);
        Theme.applyTabularNums(timeDurView);
        timeRow.addView(timePosView);
        LinearLayout.LayoutParams sblp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        sblp.leftMargin = Theme.dp(this, 10);
        sblp.rightMargin = Theme.dp(this, 10);
        timeRow.addView(seekBar, sblp);
        timeRow.addView(timeDurView);
        bottomBar.addView(timeRow, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Scrollable action buttons row (unified Subtitle + Engine/Decoder controls + clean TV D-pad focus!)
        HorizontalScrollView actScroll = new HorizontalScrollView(this);
        actScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.setGravity(Gravity.CENTER_VERTICAL);
        actionRowRef = actions;

        playPauseBtn = Theme.makePrimaryButton(this, "暂停");
        playPauseBtn.setId(View.generateViewId());
        playPauseBtn.setMinHeight(Theme.dp(this, 36));
        playPauseBtn.setMinimumHeight(Theme.dp(this, 36));
        playPauseBtn.setOnClickListener(v -> togglePlayPause());
        addActionBtn(actions, playPauseBtn);

        Button prevBtn = Theme.makeChipButton(this, "上一集", false);
        prevBtn.setOnClickListener(v -> stepEpisode(-1));
        addActionBtn(actions, prevBtn);

        Button nextBtn = Theme.makeChipButton(this, "下一集", false);
        nextBtn.setOnClickListener(v -> stepEpisode(1));
        addActionBtn(actions, nextBtn);

        Button epBtn = Theme.makeChipButton(this, "选集", false);
        epBtn.setOnClickListener(v -> showEpisodePicker(epBtn));
        addActionBtn(actions, epBtn);

        Button lineBtn = Theme.makeChipButton(this, "换线路", false);
        lineBtn.setOnClickListener(v -> showLinePicker(lineBtn));
        addActionBtn(actions, lineBtn);

        subtitleBtn = Theme.makeChipButton(this, "字幕", false);
        subtitleBtn.setOnClickListener(v -> showSubtitlePicker(subtitleBtn));
        addActionBtn(actions, subtitleBtn);

        engineBtn = Theme.makeChipButton(this, ExoPlayerHolder.engineAndDecoderBadge(playerEngine, decoderMode), false);
        engineBtn.setOnClickListener(v -> showPlayerEngineDialog(engineBtn));
        addActionBtn(actions, engineBtn);

        speedBtn = Theme.makeChipButton(this, "1.0x", false);
        Theme.applyTabularNums(speedBtn);
        speedBtn.setOnClickListener(v -> cycleSpeed());
        addActionBtn(actions, speedBtn);

        scaleBtn = Theme.makeChipButton(this, "适应", false);
        scaleBtn.setOnClickListener(v -> cycleScaling());
        addActionBtn(actions, scaleBtn);

        qualityBtn = Theme.makeChipButton(this, "画质", false);
        qualityBtn.setVisibility(View.GONE);
        qualityBtn.setOnClickListener(v -> showQualityPicker(qualityBtn));
        addActionBtn(actions, qualityBtn);

        if (!BuildConfig.IS_TV) {
            lockBtn = Theme.makeChipButton(this, "锁屏", false);
            lockBtn.setOnClickListener(v -> setScreenLocked(true));
            addActionBtn(actions, lockBtn);
        }

        // Bind clean TV D-pad focus: SeekBar ↕ Action Row (clamped left/right so focus never escapes!)
        if (BuildConfig.IS_TV) {
            seekBar.setNextFocusDownId(playPauseBtn.getId());
            seekBar.setNextFocusUpId(seekBar.getId());
            updateActionRowFocusChain();
        }

        actScroll.addView(actions);
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        alp.topMargin = Theme.dp(this, 6);
        bottomBar.addView(actScroll, alp);

        if (BuildConfig.IS_TV) {
            TextView tvHint = Theme.makeMuted(this,
                    "←/→ 快进退 · OK 暂停 · ↑ 选集 · ↓ 操控栏 · 菜单 快捷设置(字幕/内核) · 返回 隐藏/退出", 11f);
            tvHint.setGravity(Gravity.CENTER);
            tvHint.setTextColor(0xA8C5D0E2);
            LinearLayout.LayoutParams thLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            thLp.topMargin = Theme.dp(this, 6);
            bottomBar.addView(tvHint, thLp);
        }

        int maxDockPx = Theme.dp(this, BuildConfig.IS_TV ? 860 : 780);
        int screenW = getResources().getDisplayMetrics().widthPixels;
        int dockW = screenW > maxDockPx + Theme.dp(this, 48)
                ? maxDockPx
                : ViewGroup.LayoutParams.MATCH_PARENT;
        bottomHost.addView(bottomBar, new FrameLayout.LayoutParams(
                dockW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER_HORIZONTAL | Gravity.BOTTOM));

        osd.addView(bottomHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        root.addView(osd, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        if (!BuildConfig.IS_TV) {
            unlockFloatingBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.ACCENT_AMBER, 0xCC0D111A, "解锁屏幕");
            unlockFloatingBtn.setVisibility(View.GONE);
            unlockFloatingBtn.setOnClickListener(v -> setScreenLocked(false));
            FrameLayout.LayoutParams uLp = new FrameLayout.LayoutParams(Theme.dp(this, 44), Theme.dp(this, 44), Gravity.START | Gravity.CENTER_VERTICAL);
            uLp.leftMargin = Theme.dp(this, 24);
            root.addView(unlockFloatingBtn, uLp);
        }

        setContentView(root);
        updateEngineBtnVisual();
        updateSubtitleBtnVisual();
        if (BuildConfig.IS_TV && playPauseBtn != null) {
            playPauseBtn.requestFocus();
        }
        scheduleHideOsd();
    }

    private void addActionBtn(LinearLayout row, View btn) {
        if (btn.getId() == View.NO_ID) {
            btn.setId(View.generateViewId());
        }
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 8);
        row.addView(btn, lp);
    }

    /** Clamps TV D-pad focus horizontally within visible action-row buttons and links Up -> SeekBar. */
    private void updateActionRowFocusChain() {
        if (!BuildConfig.IS_TV || actionRowRef == null || seekBar == null) return;
        List<View> visible = new ArrayList<>();
        for (int i = 0; i < actionRowRef.getChildCount(); i++) {
            View child = actionRowRef.getChildAt(i);
            if (child.getVisibility() == View.VISIBLE && child.isFocusable()) {
                if (child.getId() == View.NO_ID) child.setId(View.generateViewId());
                visible.add(child);
            }
        }
        for (int i = 0; i < visible.size(); i++) {
            View cur = visible.get(i);
            cur.setNextFocusUpId(seekBar.getId());
            cur.setNextFocusDownId(cur.getId());
            cur.setNextFocusLeftId(i > 0 ? visible.get(i - 1).getId() : cur.getId());
            cur.setNextFocusRightId(i + 1 < visible.size() ? visible.get(i + 1).getId() : cur.getId());
        }
    }

    private void applySystemSubtitleSize() {
        if (systemSubtitleView == null) return;
        float sp;
        if (subtitleSizePreset == ExoPlayerHolder.SUB_SIZE_SMALL) {
            sp = BuildConfig.IS_TV ? 19f : 14f;
        } else if (subtitleSizePreset == ExoPlayerHolder.SUB_SIZE_LARGE) {
            sp = BuildConfig.IS_TV ? 28f : 21f;
        } else if (subtitleSizePreset == ExoPlayerHolder.SUB_SIZE_XL) {
            sp = BuildConfig.IS_TV ? 34f : 25f;
        } else {
            sp = BuildConfig.IS_TV ? 24f : 17.5f;
        }
        systemSubtitleView.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
    }

    private String currentEpisodeLabel() {
        Models.PlayLine line = detail.playLines.get(lineIndex);
        Models.EpisodeItem ep = line.episodes.get(episodeIndex);
        return line.flag + " · " + ep.name + " (" + (episodeIndex + 1) + "/" + line.episodes.size() + ")";
    }

    private void cancelActivePlayResolve() {
        if (activePlayCancel != null) {
            activePlayCancel.cancel();
            activePlayCancel = null;
        }
    }

    private void resolveAndPlayCurrent(long resumePosMs) {
        cancelActivePlayResolve();
        final long mySeq = ++playReqSeq;
        Models.PlayLine line = detail.playLines.get(lineIndex);
        Models.EpisodeItem ep = line.episodes.get(episodeIndex);
        subtitleView.setText(currentEpisodeLabel());
        loadingSpinner.setVisibility(View.VISIBLE);
        showCenterBanner("正在解析：" + ep.name);

        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        Models.SiteItem site = repo != null ? repo.findSite(detail.siteKey) : null;
        activePlayCancel = HybridSpiderService.get().resolvePlay(this, site, line.flag, ep.url, new HybridSpiderService.ResultCallback<Models.PlayResolved>() {
            @Override
            public void onSuccess(Models.PlayResolved data) {
                if (isFinishing() || mySeq != playReqSeq) return;
                activePlayCancel = null;
                currentResolvedUrl = data.url;
                currentHeaders = data.headers != null ? data.headers : new HashMap<>();
                currentVariants = data.variants != null ? new ArrayList<>(data.variants) : new ArrayList<>();
                currentSubtitles = data.subtitles != null ? new ArrayList<>(data.subtitles) : new ArrayList<>();
                if (ImageHelper.looksLikeQrImageUrl(currentResolvedUrl)) {
                    loadingSpinner.setVisibility(View.GONE);
                    hideCenterBanner();
                    showCenteredQrOverlay(
                            currentResolvedUrl,
                            currentHeaders,
                            "网盘扫码授权",
                            "请使用对应网盘 App 扫描二维码，授权完成后点击下方按钮重新加载",
                            resumePosMs);
                    return;
                }
                dismissCenteredQrOverlay(false);
                if (qualityBtn != null) {
                    qualityBtn.setVisibility(currentVariants.size() > 1 ? View.VISIBLE : View.GONE);
                    if (!currentVariants.isEmpty()) qualityBtn.setText(currentVariants.get(0).label);
                    updateActionRowFocusChain();
                }
                startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, resumePosMs);
            }

            @Override
            public void onError(String message) {
                if (isFinishing() || mySeq != playReqSeq) return;
                activePlayCancel = null;
                loadingSpinner.setVisibility(View.GONE);
                showCenterBanner("解析失败：" + message);
                Toast.makeText(PlayerActivity.this, "解析失败，可点击「换线路」尝试其他源", Toast.LENGTH_LONG).show();
                setOsdVisible(true);
            }
        });
    }

    private void startPlaybackWithCurrentEngine(String url, HashMap<String, String> headers, long resumeMs) {
        if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM) {
            startSystemMediaPlayer(url, headers, resumeMs);
        } else {
            startExoPlayback(url, headers, resumeMs);
        }
    }

    private void startExoPlayback(String url, HashMap<String, String> headers, long resumeMs) {
        releasePlayer();
        activeHistoryLineIdx = lineIndex;
        activeHistoryEpIdx = episodeIndex;
        hasPreparedCurrent = false;
        systemSurfaceView.setVisibility(View.GONE);
        systemSubtitleView.setVisibility(View.GONE);
        playerView.setVisibility(View.VISIBLE);
        loadingSpinner.setVisibility(View.VISIBLE);

        player = ExoPlayerHolder.create(this, headers, decoderMode);
        if (userDisabledSubtitles && pendingSelectExternalSubIdx < 0) {
            ExoPlayerHolder.disableSubtitles(player);
        }
        playerView.setPlayer(player);
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), subtitleSizePreset, BuildConfig.IS_TV);
        player.setPlaybackParameters(new PlaybackParameters(currentSpeed));

        player.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int playbackState) {
                if (playbackState == Player.STATE_READY) {
                    hasPreparedCurrent = true;
                    loadingSpinner.setVisibility(View.GONE);
                    hideCenterBanner();
                    playPauseBtn.setText(player.isPlaying() ? "暂停" : "播放");
                    updateSubtitleBtnVisual();
                } else if (playbackState == Player.STATE_BUFFERING) {
                    loadingSpinner.setVisibility(View.VISIBLE);
                } else if (playbackState == Player.STATE_ENDED) {
                    if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                        stepEpisode(1);
                    }
                }
            }

            @Override
            public void onTracksChanged(@NonNull Tracks tracks) {
                if (pendingSelectExternalSubIdx >= 0) {
                    int idx = pendingSelectExternalSubIdx;
                    if (ExoPlayerHolder.selectExternalSubtitleByIndex(player, idx)) {
                        pendingSelectExternalSubIdx = -1;
                    }
                }
                updateSubtitleBtnVisual();
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                playPauseBtn.setText(isPlaying ? "暂停" : "播放");
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                loadingSpinner.setVisibility(View.GONE);
                long retryPos = hasPreparedCurrent && player != null ? Math.max(0L, player.getCurrentPosition()) : resumeMs;

                // Tier 1: Auto mode only — hardware decoder / audio / container error -> automatic FFmpeg software fallback!
                // Strictly honors explicit DECODER_HW_ONLY ("纯硬解") without overriding the user's choice.
                if (decoderMode == ExoPlayerHolder.DECODER_AUTO
                        && !autoSwitchedFfmpeg
                        && ExoPlayerHolder.isDecoderError(error)) {
                    decoderMode = ExoPlayerHolder.DECODER_FFMPEG_PREFER;
                    autoSwitchedFfmpeg = true;
                    updateEngineBtnVisual();
                    showCenterBanner("硬解异常，已自动切换 FFmpeg 软解重试...");
                    handler.post(() -> {
                        if (!isFinishing()) startExoPlayback(url, headers, retryPos);
                    });
                    return;
                }
                // Tier 2: Direct network/CDN issue -> automatic local media proxy retry!
                if (!forceLocalProxy && !WebViewSniffer.isLocalProxyUrl(url)) {
                    forceLocalProxy = true;
                    updateEngineBtnVisual();
                    showCenterBanner("直连异常，自动切换本地代理重试...");
                    handler.post(() -> {
                        if (!isFinishing()) startExoPlayback(url, headers, retryPos);
                    });
                    return;
                }
                showCenterBanner("播放失败(" + error.errorCode + ")，请点击「播放器·解码」切换内核或外部播放");
                setOsdVisible(true);
            }
        });

        player.setMediaItem(ExoPlayerHolder.buildMediaItem(url, headers, forceLocalProxy, currentSubtitles));
        if (resumeMs > 2000L) {
            player.seekTo(resumeMs);
        }
        player.prepare();
        player.play();

        handler.removeCallbacks(tickTask);
        handler.post(tickTask);
        scheduleHideOsd();
    }

    private void startSystemMediaPlayer(String url, HashMap<String, String> headers, long resumeMs) {
        releasePlayer();
        activeHistoryLineIdx = lineIndex;
        activeHistoryEpIdx = episodeIndex;
        hasPreparedCurrent = false;
        systemSelectedSubTrackIdx = -1;
        playerView.setVisibility(View.GONE);
        systemSurfaceView.setVisibility(View.VISIBLE);
        systemSubtitleView.setVisibility(View.GONE);
        loadingSpinner.setVisibility(View.VISIBLE);

        if (!systemSurfaceReady
                || systemSurfaceView.getHolder().getSurface() == null
                || !systemSurfaceView.getHolder().getSurface().isValid()) {
            pendingSystemUrl = url;
            pendingSystemResumeMs = resumeMs;
            return;
        }
        try {
            String playUrl = (!WebViewSniffer.isLocalProxyUrl(url) && (forceLocalProxy || (headers != null && !headers.isEmpty())))
                    ? LocalProxyServer.registerMedia(url, headers)
                    : LocalProxyServer.normalizeProxyScheme(url);

            MediaPlayer mp = new MediaPlayer();
            systemPlayer = mp;
            mp.setDisplay(systemSurfaceView.getHolder());
            mp.setAudioStreamType(AudioManager.STREAM_MUSIC);
            mp.setDataSource(this, Uri.parse(playUrl));
            mp.setOnTimedTextListener((p, text) -> handler.post(() -> {
                if (systemSubtitleView == null) return;
                String s = (text != null && text.getText() != null) ? text.getText().trim() : "";
                if (s.isEmpty()) {
                    systemSubtitleView.setVisibility(View.GONE);
                } else {
                    systemSubtitleView.setText(s);
                    systemSubtitleView.setVisibility(View.VISIBLE);
                }
            }));
            mp.setOnPreparedListener(p -> {
                hasPreparedCurrent = true;
                loadingSpinner.setVisibility(View.GONE);
                hideCenterBanner();
                fitSystemVideoScaling(p.getVideoWidth(), p.getVideoHeight());
                if (resumeMs > 2000L && p.getDuration() > 0 && resumeMs < p.getDuration() - 3000L) {
                    p.seekTo((int) resumeMs);
                }
                p.start();
                if (Math.abs(currentSpeed - 1.0f) > 0.05f) {
                    applyActiveSpeed(currentSpeed);
                }
                playPauseBtn.setText("暂停");
                // Auto-select first timed text track if available and user did not disable subtitles
                if (!userDisabledSubtitles) {
                    try {
                        MediaPlayer.TrackInfo[] infos = p.getTrackInfo();
                        for (int i = 0; i < infos.length; i++) {
                            if (infos[i].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) {
                                p.selectTrack(i);
                                systemSelectedSubTrackIdx = i;
                                break;
                            }
                        }
                    } catch (Throwable ignored) {
                    }
                }
                updateSubtitleBtnVisual();
            });
            mp.setOnCompletionListener(p -> {
                if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                    stepEpisode(1);
                }
            });
            mp.setOnErrorListener((p, what, extra) -> {
                loadingSpinner.setVisibility(View.GONE);
                showCenterBanner("系统原生内核播放失败(" + what + "/" + extra + ")，建议切回 Media3 或外部播放");
                setOsdVisible(true);
                return true;
            });
            mp.prepareAsync();
            handler.removeCallbacks(tickTask);
            handler.post(tickTask);
            scheduleHideOsd();
        } catch (Throwable t) {
            loadingSpinner.setVisibility(View.GONE);
            showCenterBanner("系统原生起播异常：" + t.getMessage());
            setOsdVisible(true);
        }
    }

    private void fitSystemVideoScaling(int videoW, int videoH) {
        if (videoW <= 0 || videoH <= 0 || systemSurfaceView == null) return;
        int sw = getResources().getDisplayMetrics().widthPixels;
        int sh = getResources().getDisplayMetrics().heightPixels;
        int tw = sw;
        int th = sh;
        if (scalingModeIdx == 0) {
            float vr = (float) videoW / (float) videoH;
            float sr = (float) sw / (float) sh;
            if (vr > sr) th = Math.round(sw / vr);
            else tw = Math.round(sh * vr);
        } else if (scalingModeIdx == 2) {
            float vr = (float) videoW / (float) videoH;
            float sr = (float) sw / (float) sh;
            if (vr > sr) tw = Math.round(sh * vr);
            else th = Math.round(sw / vr);
        }
        ViewGroup.LayoutParams lp = systemSurfaceView.getLayoutParams();
        lp.width = tw;
        lp.height = th;
        systemSurfaceView.setLayoutParams(lp);
    }

    private boolean hasActivePlayer() {
        return player != null || systemPlayer != null;
    }

    private boolean isActivePlaying() {
        try {
            if (player != null) return player.isPlaying();
            if (systemPlayer != null) return systemPlayer.isPlaying();
        } catch (Throwable ignored) {
        }
        return false;
    }

    private long getActivePositionMs() {
        try {
            if (player != null) return Math.max(0L, player.getCurrentPosition());
            if (systemPlayer != null && hasPreparedCurrent) return Math.max(0L, systemPlayer.getCurrentPosition());
        } catch (Throwable ignored) {
        }
        return 0L;
    }

    private long getActiveDurationMs() {
        try {
            if (player != null) return ExoPlayerHolder.safeDuration(player);
            if (systemPlayer != null && hasPreparedCurrent) return Math.max(0L, systemPlayer.getDuration());
        } catch (Throwable ignored) {
        }
        return 0L;
    }

    private void seekActiveTo(long targetMs) {
        long safe = Math.max(0L, targetMs);
        try {
            if (player != null) {
                player.seekTo(safe);
            } else if (systemPlayer != null && hasPreparedCurrent) {
                systemPlayer.seekTo((int) safe);
            }
        } catch (Throwable ignored) {
        }
    }

    private void applyActiveSpeed(float speed) {
        try {
            if (player != null) {
                player.setPlaybackParameters(new PlaybackParameters(speed));
            } else if (systemPlayer != null
                    && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M
                    && hasPreparedCurrent
                    && systemPlayer.isPlaying()) {
                // Only mutate MediaPlayer PlaybackParams while playing — calling setPlaybackParams(speed > 0)
                // while paused implicitly resumes playback on Android MediaPlayer!
                PlaybackParams pp = systemPlayer.getPlaybackParams();
                pp.setSpeed(speed);
                systemPlayer.setPlaybackParams(pp);
            }
        } catch (Throwable ignored) {
        }
    }

    private void togglePlayPause() {
        flushOrCancelTvSeek(true);
        if (!hasActivePlayer()) return;
        if (isActivePlaying()) {
            try {
                if (player != null) player.pause();
                else if (systemPlayer != null) systemPlayer.pause();
            } catch (Throwable ignored) {
            }
            playPauseBtn.setText("播放");
            showCenterBanner("已暂停");
            saveWatchHistory(getActivePositionMs(), getActiveDurationMs());
        } else {
            try {
                if (player != null) {
                    player.play();
                } else if (systemPlayer != null) {
                    systemPlayer.start();
                    if (Math.abs(currentSpeed - 1.0f) > 0.05f) {
                        applyActiveSpeed(currentSpeed);
                    }
                }
            } catch (Throwable ignored) {
            }
            playPauseBtn.setText("暂停");
            hideCenterBanner();
        }
        scheduleHideOsd();
    }

    private void openExternalCurrent() {
        String target = currentResolvedUrl;
        if (!target.isEmpty() && !WebViewSniffer.isLocalProxyUrl(target) && !currentHeaders.isEmpty()) {
            target = LocalProxyServer.registerMedia(target, currentHeaders);
        }
        ExoPlayerHolder.openExternalPlayer(this, target, detail.title);
    }

    private void resetPerStreamFallbackFlags() {
        forceLocalProxy = false;
        autoSwitchedFfmpeg = false;
        decoderMode = ExoPlayerHolder.loadPreferredDecoder(this);
        pendingSelectExternalSubIdx = -1;
        updateEngineBtnVisual();
        updateSubtitleBtnVisual();
    }

    private void updateEngineBtnVisual() {
        if (engineBtn == null) return;
        String label = ExoPlayerHolder.engineAndDecoderBadge(playerEngine, decoderMode);
        if (forceLocalProxy && playerEngine == ExoPlayerHolder.ENGINE_EXO) {
            label = label + "·代理";
        }
        boolean highlighted = (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM)
                || (decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER)
                || forceLocalProxy;
        engineBtn.setText(label);
        Theme.styleChip(this, engineBtn, highlighted);
    }

    private void updateSubtitleBtnVisual() {
        if (subtitleBtn == null) return;
        if (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null) {
            boolean disabled = ExoPlayerHolder.areSubtitlesDisabled(player);
            List<ExoPlayerHolder.SubtitleTrackOption> opts = ExoPlayerHolder.extractSubtitleTracks(player);
            ExoPlayerHolder.SubtitleTrackOption active = null;
            for (ExoPlayerHolder.SubtitleTrackOption o : opts) {
                if (o.selected) {
                    active = o;
                    break;
                }
            }
            if (disabled) {
                subtitleBtn.setText("字幕 · 关");
                Theme.styleChip(this, subtitleBtn, false);
            } else if (active != null) {
                String shortName = active.label.length() > 6 ? active.label.substring(0, 6) : active.label;
                subtitleBtn.setText("字幕 · " + shortName);
                Theme.styleChip(this, subtitleBtn, true);
            } else if (!opts.isEmpty()) {
                subtitleBtn.setText("字幕(" + opts.size() + ")");
                Theme.styleChip(this, subtitleBtn, false);
            } else {
                subtitleBtn.setText("字幕");
                Theme.styleChip(this, subtitleBtn, false);
            }
        } else if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null) {
            subtitleBtn.setText(systemSelectedSubTrackIdx >= 0 ? "字幕 · 开" : "字幕");
            Theme.styleChip(this, subtitleBtn, systemSelectedSubTrackIdx >= 0);
        } else {
            subtitleBtn.setText("字幕");
            Theme.styleChip(this, subtitleBtn, false);
        }
    }

    // ==================== UNIFIED PLAYER & DECODER PICKER ====================

    private static final class ModalChoice {
        final String title;
        final String subtitle;
        final boolean selected;
        final boolean isSectionHeader;
        final Runnable onSelect;

        ModalChoice(String title, String subtitle, boolean selected, Runnable onSelect) {
            this.title = title;
            this.subtitle = subtitle;
            this.selected = selected;
            this.isSectionHeader = false;
            this.onSelect = onSelect;
        }

        static ModalChoice header(String title) {
            return new ModalChoice(title);
        }

        private ModalChoice(String headerTitle) {
            this.title = headerTitle;
            this.subtitle = "";
            this.selected = false;
            this.isSectionHeader = true;
            this.onSelect = null;
        }
    }

    private void showPlayerEngineDialog(View returnFocus) {
        List<ModalChoice> items = new ArrayList<>();
        items.add(ModalChoice.header("播放器内核"));
        items.add(new ModalChoice(
                "Media3 (ExoPlayer) · 推荐",
                "完整支持硬解 / FFmpeg 扩展 / 内嵌与外挂字幕 / 4K HDR",
                playerEngine == ExoPlayerHolder.ENGINE_EXO,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, decoderMode, forceLocalProxy)));
        items.add(new ModalChoice(
                "系统原生 (MediaPlayer)",
                "轻量级系统内核，适合老设备或个别异常流兼容播放",
                playerEngine == ExoPlayerHolder.ENGINE_SYSTEM,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_SYSTEM, decoderMode, forceLocalProxy)));
        items.add(new ModalChoice(
                "外部播放器 (MX / VLC / Kodi)",
                "将当前流通过本地代理直链交给本机外部播放器打开",
                false,
                this::openExternalCurrent));

        items.add(ModalChoice.header("解码方式（Media3 内核）"));
        items.add(new ModalChoice(
                "智能硬解（自动回退 FFmpeg）",
                "默认优先 MediaCodec 硬解，遇到 AC3 / DTS / 异常格式自动切换软解",
                playerEngine == ExoPlayerHolder.ENGINE_EXO && decoderMode == ExoPlayerHolder.DECODER_AUTO,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, ExoPlayerHolder.DECODER_AUTO, forceLocalProxy)));
        items.add(new ModalChoice(
                "纯硬解（MediaCodec）",
                "仅启用硬件解码，功耗最低、发热最少",
                playerEngine == ExoPlayerHolder.ENGINE_EXO && decoderMode == ExoPlayerHolder.DECODER_HW_ONLY,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, ExoPlayerHolder.DECODER_HW_ONLY, forceLocalProxy)));
        items.add(new ModalChoice(
                "优先软解（FFmpeg）",
                "强制优先使用 NextLib FFmpeg 软件解码，解决绿屏/花屏/无声",
                playerEngine == ExoPlayerHolder.ENGINE_EXO && decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, ExoPlayerHolder.DECODER_FFMPEG_PREFER, forceLocalProxy)));

        items.add(ModalChoice.header("流媒体传输"));
        items.add(new ModalChoice(
                "智能直连",
                "直接拉取片源流地址，首帧起播更快",
                !forceLocalProxy,
                () -> switchEngineAndDecoder(playerEngine, decoderMode, false)));
        items.add(new ModalChoice(
                "本地代理去壳",
                "通过 127.0.0.1 本地代理注入 Referer/Cookie 并剥离伪装分片头",
                forceLocalProxy,
                () -> switchEngineAndDecoder(playerEngine, decoderMode, true)));

        showChoicePanel("播放器与解码设置", "切换后自动在当前进度续播并记住偏好", items, returnFocus);
    }

    private void switchEngineAndDecoder(int nextEngine, int nextDecoder, boolean nextProxy) {
        long cur = getActivePositionMs();
        playerEngine = nextEngine;
        decoderMode = nextDecoder;
        forceLocalProxy = nextProxy;
        pendingSelectExternalSubIdx = -1;
        autoSwitchedFfmpeg = (nextDecoder == ExoPlayerHolder.DECODER_FFMPEG_PREFER);
        ExoPlayerHolder.savePreferredEngine(this, playerEngine);
        ExoPlayerHolder.savePreferredDecoder(this, decoderMode);
        updateEngineBtnVisual();
        showCenterBanner("已切换：" + ExoPlayerHolder.engineAndDecoderBadge(playerEngine, decoderMode)
                + (forceLocalProxy ? " · 本地代理" : ""));
        hideCenterBannerDelayed();
        if (!currentResolvedUrl.isEmpty()) {
            startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, cur);
        }
    }

    // ==================== EMBEDDED + EXTERNAL SUBTITLE PICKER ====================

    private void showSubtitlePicker(View returnFocus) {
        List<ModalChoice> items = new ArrayList<>();

        if (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null) {
            List<ExoPlayerHolder.SubtitleTrackOption> tracks = ExoPlayerHolder.extractSubtitleTracks(player);
            boolean disabled = ExoPlayerHolder.areSubtitlesDisabled(player);

            items.add(ModalChoice.header("字幕开关与内嵌/外挂轨道"));
            items.add(new ModalChoice(
                    "关闭字幕",
                    "隐藏所有内嵌与外挂字幕轨道",
                    disabled || tracks.isEmpty(),
                    () -> {
                        userDisabledSubtitles = true;
                        ExoPlayerHolder.disableSubtitles(player);
                        updateSubtitleBtnVisual();
                        showCenterBanner("已关闭字幕");
                        hideCenterBannerDelayed();
                    }));

            List<ExoPlayerHolder.SubtitleTrackOption> embedded = new ArrayList<>();
            List<ExoPlayerHolder.SubtitleTrackOption> external = new ArrayList<>();
            for (ExoPlayerHolder.SubtitleTrackOption t : tracks) {
                if (t.external) external.add(t);
                else embedded.add(t);
            }

            if (!embedded.isEmpty()) {
                items.add(ModalChoice.header("内嵌字幕轨道（" + embedded.size() + "）"));
                for (ExoPlayerHolder.SubtitleTrackOption t : embedded) {
                    items.add(new ModalChoice(
                            t.label,
                            t.detail,
                            !disabled && t.selected,
                            () -> {
                                userDisabledSubtitles = false;
                                ExoPlayerHolder.selectSubtitleTrack(player, t.groupIndex, t.trackIndex);
                                updateSubtitleBtnVisual();
                                showCenterBanner("已切换字幕：" + t.label);
                                hideCenterBannerDelayed();
                            }));
                }
            }

            if (!external.isEmpty()) {
                items.add(ModalChoice.header("外挂字幕轨道（" + external.size() + "）"));
                for (ExoPlayerHolder.SubtitleTrackOption t : external) {
                    items.add(new ModalChoice(
                            t.label,
                            t.detail,
                            !disabled && t.selected,
                            () -> {
                                userDisabledSubtitles = false;
                                ExoPlayerHolder.selectSubtitleTrack(player, t.groupIndex, t.trackIndex);
                                updateSubtitleBtnVisual();
                                showCenterBanner("已切换外挂字幕：" + t.label);
                                hideCenterBannerDelayed();
                            }));
                }
            } else if (embedded.isEmpty()) {
                items.add(ModalChoice.header("当前片源未检测到内嵌字幕，可在下方加载外挂字幕"));
            }
        } else if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null) {
            items.add(ModalChoice.header("系统原生内核内嵌字幕轨"));
            items.add(new ModalChoice(
                    "关闭字幕",
                    "关闭定时文本字幕轨道",
                    systemSelectedSubTrackIdx < 0,
                    () -> {
                        userDisabledSubtitles = true;
                        try {
                            if (systemSelectedSubTrackIdx >= 0) {
                                systemPlayer.deselectTrack(systemSelectedSubTrackIdx);
                            }
                        } catch (Throwable ignored) {
                        }
                        systemSelectedSubTrackIdx = -1;
                        systemSubtitleView.setText("");
                        systemSubtitleView.setVisibility(View.GONE);
                        updateSubtitleBtnVisual();
                        showCenterBanner("已关闭字幕");
                        hideCenterBannerDelayed();
                    }));
            try {
                MediaPlayer.TrackInfo[] infos = systemPlayer.getTrackInfo();
                int subNo = 0;
                for (int i = 0; i < infos.length; i++) {
                    if (infos[i].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) {
                        final int trackIdx = i;
                        subNo++;
                        String lang = ExoPlayerHolder.friendlyLanguage(infos[i].getLanguage());
                        String label = lang.isEmpty() ? ("内嵌字幕 #" + subNo) : (lang + " (#" + subNo + ")");
                        items.add(new ModalChoice(
                                label,
                                "系统原生内嵌轨道",
                                systemSelectedSubTrackIdx == trackIdx,
                                () -> {
                                    try {
                                        userDisabledSubtitles = false;
                                        systemSubtitleView.setText("");
                                        systemSubtitleView.setVisibility(View.GONE);
                                        systemPlayer.selectTrack(trackIdx);
                                        systemSelectedSubTrackIdx = trackIdx;
                                        updateSubtitleBtnVisual();
                                        showCenterBanner("已切换字幕：" + label);
                                        hideCenterBannerDelayed();
                                    } catch (Throwable t) {
                                        Toast.makeText(this, "切换轨道失败：" + t.getMessage(), Toast.LENGTH_SHORT).show();
                                    }
                                }));
                    }
                }
            } catch (Throwable ignored) {
            }
        }

        // External subtitle loading actions (Local File on Phone/Tablet + URL on BOTH Mobile & TV)
        items.add(ModalChoice.header("添加外挂字幕（自动切换至 Media3 渲染）"));
        if (!BuildConfig.IS_TV) {
            items.add(new ModalChoice(
                    "+ 加载本地字幕文件",
                    "支持 .srt / .ass / .ssa / .vtt / .ttml（从系统文件管理器选取）",
                    false,
                    () -> {
                        try {
                            subtitleFilePicker.launch(new String[]{"*/*"});
                        } catch (Throwable t) {
                            Toast.makeText(this, "无法打开文件选择器：" + t.getMessage(), Toast.LENGTH_SHORT).show();
                        }
                    }));
        }
        items.add(new ModalChoice(
                "+ 输入外挂字幕链接 (URL)",
                "粘贴 http(s):// 字幕直链，自动续播并启用",
                false,
                () -> showExternalSubtitleUrlDialog(returnFocus)));

        // Subtitle font size presets
        items.add(ModalChoice.header("字幕字号（当前：" + ExoPlayerHolder.subtitleSizeLabel(subtitleSizePreset) + "）"));
        int[] presets = new int[]{
                ExoPlayerHolder.SUB_SIZE_SMALL,
                ExoPlayerHolder.SUB_SIZE_NORMAL,
                ExoPlayerHolder.SUB_SIZE_LARGE,
                ExoPlayerHolder.SUB_SIZE_XL
        };
        for (int p : presets) {
            final int preset = p;
            items.add(new ModalChoice(
                    "字号 · " + ExoPlayerHolder.subtitleSizeLabel(preset),
                    preset == ExoPlayerHolder.SUB_SIZE_NORMAL ? "推荐默认清晰阅读比例" : "立即调整当前字幕显示大小",
                    subtitleSizePreset == preset,
                    () -> {
                        subtitleSizePreset = preset;
                        ExoPlayerHolder.saveSubtitleSizePreset(this, preset);
                        ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), preset, BuildConfig.IS_TV);
                        applySystemSubtitleSize();
                        showCenterBanner("字幕字号：" + ExoPlayerHolder.subtitleSizeLabel(preset));
                        hideCenterBannerDelayed();
                    }));
        }

        showChoicePanel("字幕选择（内嵌 / 外挂）", "支持片源自带内嵌轨、网盘外挂字幕与手动导入", items, returnFocus);
    }

    private void onLocalSubtitlePicked(Uri uri) {
        try {
            getContentResolver().takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
        } catch (Throwable ignored) {
        }
        String displayName = queryDisplayName(uri);
        if (displayName.isEmpty()) displayName = "本地外挂字幕.srt";
        attachAndActivateExternalSubtitle(uri.toString(), displayName, "");
    }

    private String queryDisplayName(Uri uri) {
        try (Cursor c = getContentResolver().query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    String n = c.getString(idx);
                    if (n != null && !n.trim().isEmpty()) return n.trim();
                }
            }
        } catch (Throwable ignored) {
        }
        String last = uri.getLastPathSegment();
        return last != null ? last : "";
    }

    private void showExternalSubtitleUrlDialog(View returnFocus) {
        handler.removeCallbacks(hideOsdTask);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(Theme.dp(this, 18), Theme.dp(this, 12), Theme.dp(this, 18), Theme.dp(this, 8));
        EditText urlEt = Theme.makeInput(this, "输入 .srt / .ass / .vtt 字幕直链");
        box.addView(urlEt);

        Theme.makeDarkAlert(this)
                .setTitle("加载外挂字幕 URL")
                .setView(box)
                .setPositiveButton("加载并启用", (d, w) -> {
                    String url = urlEt.getText().toString().trim();
                    if (url.isEmpty()) return;
                    String label = "网络外挂字幕";
                    int slash = url.lastIndexOf('/');
                    if (slash >= 0 && slash + 1 < url.length()) {
                        String tail = url.substring(slash + 1).split("[?#]", 2)[0];
                        if (!tail.isEmpty() && tail.length() <= 32) label = tail;
                    }
                    attachAndActivateExternalSubtitle(url, label, "");
                    hideSystemBars();
                })
                .setNegativeButton("取消", (d, w) -> hideSystemBars())
                .setOnDismissListener(d -> {
                    hideSystemBars();
                    if (BuildConfig.IS_TV && returnFocus != null && osdVisible) returnFocus.requestFocus();
                    if (osdVisible) scheduleHideOsd();
                })
                .show();
    }

    private void attachAndActivateExternalSubtitle(String url, String name, String format) {
        long cur = getActivePositionMs();
        userDisabledSubtitles = false;
        Models.SubtitleItem item = new Models.SubtitleItem();
        item.url = url;
        item.name = name;
        item.format = format;
        currentSubtitles.add(item);
        pendingSelectExternalSubIdx = currentSubtitles.size() - 1;

        // External subtitles (ASS/VTT/SRT/SAF) render best via Media3 ExoPlayer!
        if (playerEngine != ExoPlayerHolder.ENGINE_EXO) {
            playerEngine = ExoPlayerHolder.ENGINE_EXO;
            ExoPlayerHolder.savePreferredEngine(this, playerEngine);
            updateEngineBtnVisual();
        }
        showCenterBanner("已载入外挂字幕：" + name);
        hideCenterBannerDelayed();
        if (!currentResolvedUrl.isEmpty()) {
            startExoPlayback(currentResolvedUrl, currentHeaders, cur);
        }
    }

    // ==================== TV QUICK MENU (MENU KEY) ====================

    private void showTvQuickMenu() {
        List<ModalChoice> items = new ArrayList<>();
        items.add(ModalChoice.header("快捷播放操控"));
        items.add(new ModalChoice("字幕选择（内嵌 / 外挂）",
                subtitleBtn != null ? subtitleBtn.getText().toString() : "选择或导入字幕",
                false, () -> showSubtitlePicker(subtitleBtn)));
        items.add(new ModalChoice("播放器内核与解码方式",
                ExoPlayerHolder.engineAndDecoderBadge(playerEngine, decoderMode)
                        + (forceLocalProxy ? " · 本地代理" : " · 智能直连"),
                false, () -> showPlayerEngineDialog(engineBtn)));
        items.add(new ModalChoice("选择剧集",
                currentEpisodeLabel(),
                false, () -> showEpisodePicker(playPauseBtn)));
        items.add(new ModalChoice("切换播放线路",
                detail.playLines.size() + " 条可用线路（切换自动续播）",
                false, () -> showLinePicker(playPauseBtn)));
        if (currentVariants.size() > 1) {
            items.add(new ModalChoice("切换清晰度",
                    currentVariants.size() + " 档画质",
                    false, () -> showQualityPicker(qualityBtn)));
        }
        items.add(new ModalChoice("切换倍速（当前 " + String.format(Locale.US, "%.2gx", currentSpeed) + "）",
                "循环 0.75x / 1.0x / 1.25x / 1.5x / 2.0x / 3.0x",
                false, this::cycleSpeed));
        items.add(new ModalChoice("画面比例（当前 " + ExoPlayerHolder.scalingLabel(scalingModeIdx) + "）",
                "循环 适应 / 铺满 / 裁剪",
                false, this::cycleScaling));
        showChoicePanel("快捷菜单", "方向键上下选择 · 确认键执行 · 返回键关闭", items, playPauseBtn);
    }

    // ==================== EPISODE / LINE / QUALITY PICKERS ====================

    private void showEpisodePicker(View returnFocus) {
        Models.PlayLine line = detail.playLines.get(lineIndex);
        List<ModalChoice> items = new ArrayList<>();
        for (int i = 0; i < line.episodes.size(); i++) {
            final int idx = i;
            Models.EpisodeItem ep = line.episodes.get(i);
            items.add(new ModalChoice(
                    ep.name,
                    "第 " + (i + 1) + " / " + line.episodes.size() + " 集",
                    i == episodeIndex,
                    () -> {
                        flushOrCancelTvSeek(false);
                        releasePlayer();
                        episodeIndex = idx;
                        resetPerStreamFallbackFlags();
                        resolveAndPlayCurrent(0L);
                    }));
        }
        showChoicePanel("选择剧集（" + line.flag + "）", "共 " + line.episodes.size() + " 集", items, returnFocus);
    }

    private void showLinePicker(View returnFocus) {
        List<ModalChoice> items = new ArrayList<>();
        for (int i = 0; i < detail.playLines.size(); i++) {
            final int idx = i;
            Models.PlayLine l = detail.playLines.get(i);
            items.add(new ModalChoice(
                    l.flag,
                    l.episodes.size() + " 集 · 切换后自动从当前进度续播",
                    i == lineIndex,
                    () -> {
                        flushOrCancelTvSeek(false);
                        long curPos = getActivePositionMs();
                        releasePlayer();
                        lineIndex = idx;
                        Models.PlayLine nextLine = detail.playLines.get(lineIndex);
                        if (episodeIndex >= nextLine.episodes.size()) episodeIndex = 0;
                        resetPerStreamFallbackFlags();
                        resolveAndPlayCurrent(curPos);
                    }));
        }
        showChoicePanel("切换播放线路", "自动保留当前播放进度", items, returnFocus);
    }

    private void showQualityPicker(View returnFocus) {
        if (currentVariants.size() <= 1) return;
        List<ModalChoice> items = new ArrayList<>();
        for (Models.QualityVariant q : currentVariants) {
            items.add(new ModalChoice(
                    q.label,
                    "切换清晰度并续播",
                    q.url.equals(currentResolvedUrl),
                    () -> {
                        long curPos = getActivePositionMs();
                        pendingSelectExternalSubIdx = -1;
                        currentResolvedUrl = q.url;
                        if (qualityBtn != null) qualityBtn.setText(q.label);
                        startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, curPos);
                    }));
        }
        showChoicePanel("切换清晰度", "自动续播", items, returnFocus);
    }

    // ==================== UNIFIED MODAL RENDERER (TV FOCUS-TRAPPED / MOBILE BOTTOMSHEET) ====================

    private void showChoicePanel(String title, String subtitle, List<ModalChoice> items, View returnFocus) {
        handler.removeCallbacks(hideOsdTask);
        if (BuildConfig.IS_TV) {
            showTvModalPanel(title, subtitle, items, returnFocus);
        } else {
            showMobileBottomSheet(title, subtitle, items);
        }
    }

    /** ScrollView that wraps content tightly for small pickers while capping max height for large lists. */
    private static final class MaxHeightScrollView extends ScrollView {
        private final int maxHeightPx;

        MaxHeightScrollView(Context context, int maxHeightPx) {
            super(context);
            this.maxHeightPx = maxHeightPx;
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int cappedSpec = MeasureSpec.makeMeasureSpec(maxHeightPx, MeasureSpec.AT_MOST);
            super.onMeasure(widthMeasureSpec, cappedSpec);
        }
    }

    /**
     * Full-screen centered netdisk QR authorization modal with a clearly visible dark-gray scrim,
     * uncropped uncached QR rendering, and strict TV D-pad focus containment.
     */
    private void showCenteredQrOverlay(
            String imageUrl,
            HashMap<String, String> headers,
            String title,
            String hint,
            long resumePosMs) {
        dismissCenteredQrOverlay(false);
        if (rootContainer == null) return;
        handler.removeCallbacks(hideOsdTask);
        if (osdRoot instanceof ViewGroup) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0xCC1A1D26);
        scrim.setClickable(true);
        scrim.setOnClickListener(v -> dismissCenteredQrOverlay(true));

        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setGravity(Gravity.CENTER_HORIZONTAL);
        card.setBackground(Theme.roundedRect(0xF6121723, 0x38FFFFFF, 1f, 20f, this));
        card.setPadding(Theme.dp(this, 22), Theme.dp(this, 20), Theme.dp(this, 22), Theme.dp(this, 18));
        card.setClickable(true);

        card.addView(Theme.makeTitle(this, title, 17f));

        TextView hintTv = Theme.makeMuted(this, hint, 12.5f);
        hintTv.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 6);
        hlp.bottomMargin = Theme.dp(this, 14);
        card.addView(hintTv, hlp);

        FrameLayout qrFrame = new FrameLayout(this);
        qrFrame.setBackground(Theme.roundedRect(0xFFFFFFFF, 0, 0f, 14f, this));
        qrFrame.setPadding(Theme.dp(this, 12), Theme.dp(this, 12), Theme.dp(this, 12), Theme.dp(this, 12));
        ImageView qrImg = new ImageView(this);
        qrImg.setScaleType(ImageView.ScaleType.FIT_CENTER);
        ImageHelper.loadQrImage(qrImg, imageUrl, headers);
        int qrPx = Theme.dp(this, BuildConfig.IS_TV ? 236 : 196);
        qrFrame.addView(qrImg, new FrameLayout.LayoutParams(qrPx, qrPx, Gravity.CENTER));
        card.addView(qrFrame, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        LinearLayout btnRow = new LinearLayout(this);
        btnRow.setOrientation(LinearLayout.HORIZONTAL);
        btnRow.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        brLp.topMargin = Theme.dp(this, 16);

        Button retryBtn = Theme.makePrimaryButton(this, "已扫码 · 重新加载");
        retryBtn.setId(View.generateViewId());
        retryBtn.setOnClickListener(v -> {
            dismissCenteredQrOverlay(false);
            resolveAndPlayCurrent(resumePosMs);
        });
        btnRow.addView(retryBtn);

        Button closeBtn = Theme.makeChipButton(this, "关闭", false);
        closeBtn.setId(View.generateViewId());
        closeBtn.setOnClickListener(v -> dismissCenteredQrOverlay(true));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clp.leftMargin = Theme.dp(this, 10);
        btnRow.addView(closeBtn, clp);

        retryBtn.setNextFocusLeftId(retryBtn.getId());
        retryBtn.setNextFocusRightId(closeBtn.getId());
        retryBtn.setNextFocusUpId(retryBtn.getId());
        retryBtn.setNextFocusDownId(retryBtn.getId());
        closeBtn.setNextFocusLeftId(retryBtn.getId());
        closeBtn.setNextFocusRightId(closeBtn.getId());
        closeBtn.setNextFocusUpId(closeBtn.getId());
        closeBtn.setNextFocusDownId(closeBtn.getId());

        card.addView(btnRow, brLp);

        int cardW = Math.min(Theme.dp(this, 380), Math.round(getResources().getDisplayMetrics().widthPixels * 0.86f));
        scrim.addView(card, new FrameLayout.LayoutParams(
                cardW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        qrOverlayScrim = scrim;
        rootContainer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        retryBtn.post(retryBtn::requestFocus);
    }

    private void dismissCenteredQrOverlay(boolean restoreFocus) {
        if (qrOverlayScrim != null && rootContainer != null) {
            rootContainer.removeView(qrOverlayScrim);
            qrOverlayScrim = null;
        }
        if (osdRoot instanceof ViewGroup && activeModalOverlay == null) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        }
        if (restoreFocus && BuildConfig.IS_TV && playPauseBtn != null && osdVisible) {
            playPauseBtn.requestFocus();
        }
    }

    /**
     * 10-foot Android TV Centered Focus-Trapped Modal Panel:
     * - Full-screen gray-dark dim scrim (0xCC12161F) so modal hierarchy is unmistakable
     * - Blocks background OSD focus while active, auto-focuses the currently active choice
     * - Strict D-pad focus containment + Back / Menu restores focus cleanly to the trigger button
     */
    private void showTvModalPanel(String title, String subtitle, List<ModalChoice> items, View returnFocus) {
        flushOrCancelTvSeek(true);
        dismissTvModalPanel(false);
        modalReturnFocusView = returnFocus;
        if (osdRoot instanceof ViewGroup) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0xCC12161F);
        scrim.setClickable(true);
        scrim.setOnClickListener(v -> dismissTvModalPanel(true));

        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(Theme.roundedRect(0xF6111622, 0x444A9EFF, 1.2f, 20f, this));
        card.setPadding(Theme.dp(this, 22), Theme.dp(this, 18), Theme.dp(this, 22), Theme.dp(this, 18));
        card.setClickable(true);

        TextView titleTv = Theme.makeTitle(this, title, 18f);
        card.addView(titleTv);
        if (subtitle != null && !subtitle.isEmpty()) {
            TextView subTv = Theme.makeMuted(this, subtitle, 12.5f);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            slp.topMargin = Theme.dp(this, 3);
            card.addView(subTv, slp);
        }

        View divider = new View(this);
        divider.setBackgroundColor(Theme.BORDER_HAIRLINE);
        LinearLayout.LayoutParams divLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        divLp.topMargin = Theme.dp(this, 12);
        divLp.bottomMargin = Theme.dp(this, 10);
        card.addView(divider, divLp);

        int maxListH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.56f);
        MaxHeightScrollView scroll = new MaxHeightScrollView(this, maxListH);
        scroll.setVerticalScrollBarEnabled(true);
        LinearLayout listBox = new LinearLayout(this);
        listBox.setOrientation(LinearLayout.VERTICAL);

        View firstFocusable = null;
        View activeFocusable = null;
        List<View> focusables = new ArrayList<>();

        for (ModalChoice item : items) {
            if (item.isSectionHeader) {
                TextView hdr = Theme.makeMuted(this, item.title, 12f);
                hdr.setTextColor(Theme.ACCENT_AMBER_SOFT);
                hdr.setTypeface(Typeface.DEFAULT_BOLD);
                LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                hlp.topMargin = Theme.dp(this, focusables.isEmpty() ? 2 : 10);
                hlp.bottomMargin = Theme.dp(this, 6);
                listBox.addView(hdr, hlp);
                continue;
            }
            LinearLayout row = buildChoiceRow(item, () -> {
                dismissTvModalPanel(true);
                if (item.onSelect != null) item.onSelect.run();
            });
            row.setId(View.generateViewId());
            if (firstFocusable == null) firstFocusable = row;
            if (item.selected && activeFocusable == null) activeFocusable = row;
            focusables.add(row);

            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.bottomMargin = Theme.dp(this, 7);
            listBox.addView(row, rlp);
        }

        // Strict vertical D-pad focus trap inside modal (left/right & top/bottom cannot escape!)
        for (int i = 0; i < focusables.size(); i++) {
            View cur = focusables.get(i);
            cur.setNextFocusLeftId(cur.getId());
            cur.setNextFocusRightId(cur.getId());
            cur.setNextFocusUpId(i > 0 ? focusables.get(i - 1).getId() : cur.getId());
            cur.setNextFocusDownId(i + 1 < focusables.size() ? focusables.get(i + 1).getId() : cur.getId());
        }

        scroll.addView(listBox);
        card.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        int cardW = Math.min(Theme.dp(this, 520), Math.round(getResources().getDisplayMetrics().widthPixels * 0.72f));
        scrim.addView(card, new FrameLayout.LayoutParams(
                cardW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        activeModalOverlay = scrim;
        rootContainer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        final View targetFocus = activeFocusable != null ? activeFocusable : firstFocusable;
        if (targetFocus != null) {
            targetFocus.post(() -> {
                targetFocus.requestFocus();
                scroll.smoothScrollTo(0, Math.max(0, targetFocus.getTop() - Theme.dp(this, 48)));
            });
        }
    }

    private void dismissTvModalPanel(boolean restoreFocus) {
        if (activeModalOverlay != null && rootContainer != null) {
            rootContainer.removeView(activeModalOverlay);
            activeModalOverlay = null;
        }
        if (osdRoot instanceof ViewGroup && qrOverlayScrim == null) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        }
        if (restoreFocus && modalReturnFocusView != null && osdVisible) {
            modalReturnFocusView.requestFocus();
        }
        modalReturnFocusView = null;
        if (osdVisible) scheduleHideOsd();
    }

    private void showMobileBottomSheet(String title, String subtitle, List<ModalChoice> items) {
        int maxH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.62f);
        MaxHeightScrollView scroll = new MaxHeightScrollView(this, maxH);
        LinearLayout listBox = new LinearLayout(this);
        listBox.setOrientation(LinearLayout.VERTICAL);

        if (subtitle != null && !subtitle.isEmpty()) {
            TextView subTv = Theme.makeMuted(this, subtitle, 12f);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            slp.bottomMargin = Theme.dp(this, 10);
            listBox.addView(subTv, slp);
        }

        final BottomSheetDialog[] holder = new BottomSheetDialog[1];
        for (ModalChoice item : items) {
            if (item.isSectionHeader) {
                TextView hdr = Theme.makeMuted(this, item.title, 12f);
                hdr.setTextColor(Theme.ACCENT_AMBER_SOFT);
                hdr.setTypeface(Typeface.DEFAULT_BOLD);
                LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                hlp.topMargin = Theme.dp(this, 8);
                hlp.bottomMargin = Theme.dp(this, 6);
                listBox.addView(hdr, hlp);
                continue;
            }
            LinearLayout row = buildChoiceRow(item, () -> {
                if (holder[0] != null) holder[0].dismiss();
                if (item.onSelect != null) item.onSelect.run();
            });
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.bottomMargin = Theme.dp(this, 7);
            listBox.addView(row, rlp);
        }
        scroll.addView(listBox);

        FrameLayout wrap = new FrameLayout(this);
        wrap.addView(scroll, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        BottomSheetDialog sheet = Theme.makeDarkSheet(this, title, wrap);
        holder[0] = sheet;
        sheet.setOnDismissListener(d -> {
            hideSystemBars();
            if (osdVisible) scheduleHideOsd();
        });
        sheet.show();
    }

    private LinearLayout buildChoiceRow(ModalChoice item, Runnable onClick) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setFocusable(true);
        row.setClickable(true);
        row.setBackground(Theme.focusableCardBg(this, Theme.BG_ELEVATED, item.selected, 12f));
        row.setPadding(Theme.dp(this, 14), Theme.dp(this, 11), Theme.dp(this, 14), Theme.dp(this, 11));
        row.setOnClickListener(v -> onClick.run());

        LinearLayout textCol = new LinearLayout(this);
        textCol.setOrientation(LinearLayout.VERTICAL);

        TextView t = new TextView(this);
        t.setText(item.title);
        t.setTextColor(item.selected ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
        t.setTextSize(BuildConfig.IS_TV ? 15f : 14f);
        t.setTypeface(Typeface.DEFAULT_BOLD);
        t.setSingleLine(true);
        t.setEllipsize(TextUtils.TruncateAt.END);
        textCol.addView(t);

        if (item.subtitle != null && !item.subtitle.isEmpty()) {
            TextView s = Theme.makeMuted(this, item.subtitle, BuildConfig.IS_TV ? 12f : 11.5f);
            s.setSingleLine(true);
            s.setEllipsize(TextUtils.TruncateAt.END);
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            slp.topMargin = Theme.dp(this, 2);
            textCol.addView(s, slp);
        }

        row.addView(textCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (item.selected) {
            ImageView check = new ImageView(this);
            check.setImageDrawable(Icons.of(this, Icons.Name.CHECK, 18f, Theme.ACCENT_AMBER));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 20), Theme.dp(this, 20));
            clp.leftMargin = Theme.dp(this, 10);
            row.addView(check, clp);
        }
        return row;
    }

    // ==================== PLAYBACK ACTIONS & GESTURES ====================

    private void setScreenLocked(boolean locked) {
        screenLocked = locked;
        if (locked) {
            setOsdVisible(false);
            if (unlockFloatingBtn != null) unlockFloatingBtn.setVisibility(View.VISIBLE);
            showCenterBanner("屏幕已锁定（点击左侧解锁）");
            hideCenterBannerDelayed();
        } else {
            if (unlockFloatingBtn != null) unlockFloatingBtn.setVisibility(View.GONE);
            setOsdVisible(true);
            showCenterBanner("屏幕已解锁");
            hideCenterBannerDelayed();
        }
    }

    private void stepEpisode(int delta) {
        Models.PlayLine line = detail.playLines.get(lineIndex);
        int next = episodeIndex + delta;
        if (next < 0 || next >= line.episodes.size()) {
            Toast.makeText(this, delta > 0 ? "已是最后一集" : "已是第一集", Toast.LENGTH_SHORT).show();
            return;
        }
        flushOrCancelTvSeek(false);
        releasePlayer();
        episodeIndex = next;
        resetPerStreamFallbackFlags();
        resolveAndPlayCurrent(0L);
    }

    private void cycleSpeed() {
        float[] speeds = new float[]{0.75f, 1.0f, 1.25f, 1.5f, 2.0f, 3.0f};
        int idx = 1;
        for (int i = 0; i < speeds.length; i++) {
            if (Math.abs(speeds[i] - currentSpeed) < 0.05f) {
                idx = (i + 1) % speeds.length;
                break;
            }
        }
        currentSpeed = speeds[idx];
        speedBtn.setText(String.format(Locale.US, "%.2gx", currentSpeed));
        Theme.styleChip(this, speedBtn, Math.abs(currentSpeed - 1.0f) > 0.05f);
        applyActiveSpeed(currentSpeed);
        showCenterBanner(String.format(Locale.US, "倍速 %.2gx", currentSpeed));
        hideCenterBannerDelayed();
        scheduleHideOsd();
    }

    private void cycleScaling() {
        scalingModeIdx = (scalingModeIdx + 1) % 3;
        scaleBtn.setText(ExoPlayerHolder.scalingLabel(scalingModeIdx));
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        if (systemPlayer != null && hasPreparedCurrent) {
            fitSystemVideoScaling(systemPlayer.getVideoWidth(), systemPlayer.getVideoHeight());
        }
        showCenterBanner("画面比例：" + ExoPlayerHolder.scalingLabel(scalingModeIdx));
        hideCenterBannerDelayed();
        scheduleHideOsd();
    }

    private boolean handleStageTouch(View v, MotionEvent ev) {
        if (BuildConfig.IS_TV || activeModalOverlay != null) return false;
        if (screenLocked) {
            if (ev.getActionMasked() == MotionEvent.ACTION_UP && unlockFloatingBtn != null) {
                unlockFloatingBtn.setVisibility(View.VISIBLE);
                showCenterBanner("屏幕已锁定");
                hideCenterBannerDelayed();
            }
            return true;
        }
        int w = Math.max(1, v.getWidth());
        int h = Math.max(1, v.getHeight());
        switch (ev.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                touchStartX = ev.getX();
                touchStartY = ev.getY();
                gestureMode = 0;
                gestureStartPos = getActivePositionMs();
                gestureSeekTarget = gestureStartPos;
                WindowManager.LayoutParams lp = getWindow().getAttributes();
                gestureStartBright = lp.screenBrightness < 0 ? 0.5f : lp.screenBrightness;
                gestureStartVol = audioManager != null ? audioManager.getStreamVolume(AudioManager.STREAM_MUSIC) : 0;
                handler.postDelayed(hold2xTask, 450L);
                return true;

            case MotionEvent.ACTION_MOVE:
                if (gestureMode == 4) return true;
                float dx = ev.getX() - touchStartX;
                float dy = ev.getY() - touchStartY;
                if (gestureMode == 0) {
                    if (Math.abs(dx) < 24 && Math.abs(dy) < 24) return true;
                    handler.removeCallbacks(hold2xTask);
                    if (Math.abs(dx) >= Math.abs(dy)) {
                        gestureMode = 1;
                    } else if (touchStartX < w * 0.5f) {
                        gestureMode = 2;
                    } else {
                        gestureMode = 3;
                    }
                }
                if (gestureMode == 1 && hasActivePlayer()) {
                    long dur = getActiveDurationMs();
                    long deltaMs = (long) ((dx / w) * 120_000L);
                    gestureSeekTarget = Math.max(0L, dur > 0 ? Math.min(dur, gestureStartPos + deltaMs) : gestureStartPos + deltaMs);
                    showCenterBanner(Models.formatDuration(gestureSeekTarget) + " / " + Models.formatDuration(dur));
                } else if (gestureMode == 2) {
                    float next = Math.max(0.05f, Math.min(1.0f, gestureStartBright + (-dy / (h * 0.65f))));
                    WindowManager.LayoutParams wlp = getWindow().getAttributes();
                    wlp.screenBrightness = next;
                    getWindow().setAttributes(wlp);
                    showCenterBanner("亮度 " + Math.round(next * 100) + "%");
                } else if (gestureMode == 3 && audioManager != null) {
                    int delta = Math.round((-dy / (h * 0.65f)) * maxAudioVol);
                    int next = Math.max(0, Math.min(maxAudioVol, gestureStartVol + delta));
                    audioManager.setStreamVolume(AudioManager.STREAM_MUSIC, next, 0);
                    showCenterBanner("音量 " + Math.round((next * 100f) / maxAudioVol) + "%");
                }
                return true;

            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_CANCEL:
                handler.removeCallbacks(hold2xTask);
                if (gestureMode == 1 && hasActivePlayer()) {
                    seekActiveTo(gestureSeekTarget);
                } else if (gestureMode == 4 && hasActivePlayer()) {
                    applyActiveSpeed(currentSpeed);
                } else if (gestureMode == 0) {
                    long now = System.currentTimeMillis();
                    if (now - lastTapUpAt < 280L) {
                        lastTapUpAt = 0L;
                        togglePlayPause();
                    } else {
                        lastTapUpAt = now;
                        setOsdVisible(!osdVisible);
                    }
                }
                gestureMode = 0;
                hideCenterBannerDelayed();
                return true;
            default:
                return false;
        }
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (qrOverlayScrim != null) {
            if (event.getAction() == KeyEvent.ACTION_DOWN && event.getKeyCode() == KeyEvent.KEYCODE_BACK) {
                dismissCenteredQrOverlay(true);
                return true;
            }
            return super.dispatchKeyEvent(event);
        }
        if (activeModalOverlay != null) {
            if (event.getAction() == KeyEvent.ACTION_DOWN
                    && (event.getKeyCode() == KeyEvent.KEYCODE_BACK
                    || event.getKeyCode() == KeyEvent.KEYCODE_MENU)) {
                dismissTvModalPanel(true);
                return true;
            }
            return super.dispatchKeyEvent(event);
        }
        if (event.getAction() == KeyEvent.ACTION_DOWN && osdVisible) {
            scheduleHideOsd();
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (qrOverlayScrim != null) {
            if (keyCode == KeyEvent.KEYCODE_BACK) {
                dismissCenteredQrOverlay(true);
                return true;
            }
            return super.onKeyDown(keyCode, event);
        }
        if (activeModalOverlay != null) {
            if (keyCode == KeyEvent.KEYCODE_BACK || keyCode == KeyEvent.KEYCODE_MENU) {
                dismissTvModalPanel(true);
                return true;
            }
            return super.onKeyDown(keyCode, event);
        }
        if (keyCode == KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE || keyCode == KeyEvent.KEYCODE_SPACE) {
            togglePlayPause();
            return true;
        }
        if (keyCode == KeyEvent.KEYCODE_DPAD_CENTER || keyCode == KeyEvent.KEYCODE_ENTER) {
            if (!osdVisible) {
                togglePlayPause();
                return true;
            }
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_LEFT && !osdVisible && hasActivePlayer()) {
            stepTvAccumulativeSeek(-15_000L);
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_RIGHT && !osdVisible && hasActivePlayer()) {
            stepTvAccumulativeSeek(30_000L);
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_UP && !osdVisible) {
            showEpisodePicker(playPauseBtn);
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_DOWN && !osdVisible) {
            setOsdVisible(true);
            playPauseBtn.requestFocus();
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_MENU) {
            showTvQuickMenu();
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_BACK) {
            if (osdVisible) {
                setOsdVisible(false);
                return true;
            }
            long now = System.currentTimeMillis();
            if (now - lastBackPressAt < 2000L) {
                finish();
            } else {
                lastBackPressAt = now;
                Toast.makeText(this, "再按一次返回退出播放", Toast.LENGTH_SHORT).show();
            }
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    private void stepTvAccumulativeSeek(long deltaMs) {
        long dur = getActiveDurationMs();
        long base = tvSeekPending ? tvSeekAccumTargetMs : getActivePositionMs();
        long target = Math.max(0L, base + deltaMs);
        if (dur > 0) target = Math.min(dur, target);
        tvSeekAccumTargetMs = target;
        tvSeekPending = true;
        timePosView.setText(Models.formatDuration(target));
        if (dur > 0) {
            seekBar.setProgress((int) ((target * 1000L) / dur));
        }
        String arrow = deltaMs < 0 ? "快退" : "快进";
        showCenterBanner(arrow + " · " + Models.formatDuration(target)
                + (dur > 0 ? (" / " + Models.formatDuration(dur)) : ""));
        handler.removeCallbacks(commitTvSeekTask);
        handler.postDelayed(commitTvSeekTask, 420L);
    }

    private void flushOrCancelTvSeek(boolean commit) {
        handler.removeCallbacks(commitTvSeekTask);
        if (tvSeekPending) {
            tvSeekPending = false;
            if (commit && hasActivePlayer()) {
                seekActiveTo(tvSeekAccumTargetMs);
                hideCenterBannerDelayed();
            }
        }
    }

    private void setOsdVisible(boolean visible) {
        if (visible) {
            flushOrCancelTvSeek(true);
        }
        osdVisible = visible;
        osdRoot.animate().cancel();
        if (visible) {
            osdRoot.setVisibility(View.VISIBLE);
            osdRoot.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
            if (BuildConfig.IS_TV && playPauseBtn != null && activeModalOverlay == null) {
                playPauseBtn.requestFocus();
            }
            scheduleHideOsd();
        } else {
            osdRoot.animate().alpha(0f).setDuration(150).setInterpolator(Theme.easeOut())
                    .withEndAction(() -> osdRoot.setVisibility(View.GONE)).start();
            handler.removeCallbacks(hideOsdTask);
        }
    }

    private void scheduleHideOsd() {
        handler.removeCallbacks(hideOsdTask);
        if (activeModalOverlay == null) {
            handler.postDelayed(hideOsdTask, BuildConfig.IS_TV ? 6000L : 5000L);
        }
    }

    private void showCenterBanner(String text) {
        handler.removeCallbacks(hideCenterBannerTask);
        statusCenterView.setText(text);
        statusCenterView.setVisibility(View.VISIBLE);
    }

    private void hideCenterBanner() {
        handler.removeCallbacks(hideCenterBannerTask);
        statusCenterView.setVisibility(View.GONE);
    }

    private void hideCenterBannerDelayed() {
        handler.removeCallbacks(hideCenterBannerTask);
        handler.postDelayed(hideCenterBannerTask, 1400L);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) hideSystemBars();
    }

    @Override
    protected void onResume() {
        super.onResume();
        hideSystemBars();
    }

    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (!BuildConfig.IS_TV && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && isActivePlaying()) {
            try {
                PictureInPictureParams params = new PictureInPictureParams.Builder()
                        .setAspectRatio(new Rational(16, 9))
                        .build();
                enterPictureInPictureMode(params);
            } catch (Throwable ignored) {
            }
        }
    }

    @Override
    public void onPictureInPictureModeChanged(boolean isInPictureInPictureMode, Configuration newConfig) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig);
        if (isInPictureInPictureMode) {
            dismissTvModalPanel(false);
            setOsdVisible(false);
            if (unlockFloatingBtn != null) unlockFloatingBtn.setVisibility(View.GONE);
        }
    }

    private void saveWatchHistory(long posMs, long durMs) {
        if (detail == null || detail.playLines.isEmpty()) return;
        int safeLine = Math.max(0, Math.min(activeHistoryLineIdx, detail.playLines.size() - 1));
        Models.PlayLine line = detail.playLines.get(safeLine);
        if (line.episodes.isEmpty()) return;
        int safeEp = Math.max(0, Math.min(activeHistoryEpIdx, line.episodes.size() - 1));
        Models.EpisodeItem ep = line.episodes.get(safeEp);
        try {
            JSONObject obj = new JSONObject();
            obj.put("id", detail.siteKey + "::" + detail.vodId);
            obj.put("site_key", detail.siteKey);
            obj.put("vod_id", detail.vodId);
            obj.put("title", detail.title);
            obj.put("poster", detail.poster);
            obj.put("play_flag", line.flag);
            obj.put("episode_index", safeEp);
            obj.put("episode_name", ep.name);
            obj.put("position_ms", posMs);
            obj.put("duration_ms", durMs);
            obj.put("intro_skip_ms", 0);
            obj.put("outro_skip_ms", 0);
            obj.put("updated_at", System.currentTimeMillis() / 1000L);
            CoreBridge.saveHistory(obj.toString(), null);
        } catch (Throwable ignored) {
        }
    }

    private void hideSystemBars() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
        );
    }

    private void releasePlayer() {
        handler.removeCallbacks(tickTask);
        flushOrCancelTvSeek(false);
        pendingSystemUrl = "";
        if (player != null) {
            try {
                long pos = Math.max(0L, player.getCurrentPosition());
                long dur = ExoPlayerHolder.safeDuration(player);
                if (hasPreparedCurrent && pos > 0L) {
                    saveWatchHistory(pos, dur);
                }
                player.release();
            } catch (Throwable ignored) {
            }
            player = null;
        }
        if (systemPlayer != null) {
            try {
                if (hasPreparedCurrent) {
                    long pos = Math.max(0L, systemPlayer.getCurrentPosition());
                    long dur = Math.max(0L, systemPlayer.getDuration());
                    if (pos > 0L) saveWatchHistory(pos, dur);
                }
                systemPlayer.release();
            } catch (Throwable ignored) {
            }
            systemPlayer = null;
        }
        hasPreparedCurrent = false;
    }

    @Override
    protected void onPause() {
        super.onPause();
        boolean inPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        if (!inPip && isActivePlaying()) {
            try {
                if (player != null) player.pause();
                else if (systemPlayer != null) systemPlayer.pause();
            } catch (Throwable ignored) {
            }
            saveWatchHistory(getActivePositionMs(), getActiveDurationMs());
        }
    }

    @Override
    protected void onDestroy() {
        cancelActivePlayResolve();
        handler.removeCallbacksAndMessages(null);
        releasePlayer();
        super.onDestroy();
    }
}
