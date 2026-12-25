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
import android.provider.Settings;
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

import androidx.activity.OnBackPressedCallback;
import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.annotation.NonNull;
import androidx.annotation.OptIn;
import androidx.appcompat.app.AppCompatActivity;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.Tracks;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;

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
    public static final String EXTRA_RETURN_TO_DETAIL = "extra_return_to_detail";

    private static final long REBUFFER_SPINNER_DELAY_MS = 380L;
    private static final long TICK_INTERVAL_MS = 150L;

    private final String playerOwnerToken =
            "player@" + System.identityHashCode(this) + ":" + System.nanoTime();
    private boolean returnToDetailAllowed = false;
    private boolean handedOffBackToDetail = false;
    private Player.Listener activePlayerListener;
    private final ActivePlaybackSession.OwnerDetachCallback playerDetachCallback =
            this::detachForcedFromSession;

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
    private TextView externalSubtitleView;
    private int activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_AUTO;
    private ExternalSubtitleEngine.CueTrack activeExternalSubTrack;
    private ExternalSubtitleEngine.CancelToken externalSubCancel;
    private long externalSubReqSeq = 0L;
    private String lastExternalSubText = "";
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
    private Button prevEpBtn;
    private Button nextEpBtn;
    private Button epPickerBtn;
    private Button subtitleBtn;
    private Button engineBtn;
    private Button speedBtn;
    private Button scaleBtn;
    private Button qualityBtn;
    private Button lockBtn;
    private LinearLayout bottomBarRef;
    private ImageView unlockFloatingBtn;
    private LinearLayout actionRowRef;
    private boolean pausedByLifecycle = false;
    private boolean inForeground = false;

    private boolean canAutoStartPlayback() {
        return inForeground || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
    }

    // Centered focus-trapped TV modal & QR overlays
    private FrameLayout activeModalOverlay;
    private View modalReturnFocusView;
    private FrameLayout qrOverlayScrim;

    // Mobile local external subtitle file picker (SAF)
    private ActivityResultLauncher<String[]> subtitleFilePicker;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private final Runnable showLoadingSpinnerTask = () -> {
        if (!isFinishing() && loadingSpinner != null) {
            loadingSpinner.setVisibility(View.VISIBLE);
        }
    };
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
    private final Runnable pendingSingleTapTask = () -> {
        if (!screenLocked && activeModalOverlay == null) {
            setOsdVisible(!osdVisible);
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
                renderExternalSubtitleAt(pos);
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
            handler.postDelayed(this, TICK_INTERVAL_MS);
        }
    };

    private void showLoadingSpinnerImmediate() {
        handler.removeCallbacks(showLoadingSpinnerTask);
        if (loadingSpinner != null) {
            loadingSpinner.setVisibility(View.VISIBLE);
        }
    }

    private void scheduleLoadingSpinnerDebounced() {
        if (loadingSpinner == null || loadingSpinner.getVisibility() == View.VISIBLE) return;
        handler.removeCallbacks(showLoadingSpinnerTask);
        handler.postDelayed(showLoadingSpinnerTask, REBUFFER_SPINNER_DELAY_MS);
    }

    private void hideLoadingSpinnerNow() {
        handler.removeCallbacks(showLoadingSpinnerTask);
        if (loadingSpinner != null) {
            loadingSpinner.setVisibility(View.GONE);
        }
    }

    public static void launch(
            Context ctx,
            Models.VodDetailItem detail,
            int lineIdx,
            int epIdx,
            long startPosMs,
            String preUrl,
            HashMap<String, String> preHeaders) {
        launch(ctx, detail, lineIdx, epIdx, startPosMs, preUrl, preHeaders, null, null, false);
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
        launch(ctx, detail, lineIdx, epIdx, startPosMs, preUrl, preHeaders, preVariants, preSubtitles, false);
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
            ArrayList<Models.SubtitleItem> preSubtitles,
            boolean returnToDetailAllowed) {
        Intent it = new Intent(ctx, PlayerActivity.class);
        it.putExtra(EXTRA_DETAIL, detail);
        it.putExtra(EXTRA_LINE_INDEX, lineIdx);
        it.putExtra(EXTRA_EPISODE_INDEX, epIdx);
        it.putExtra(EXTRA_START_POS, startPosMs);
        it.putExtra(EXTRA_RETURN_TO_DETAIL, returnToDetailAllowed);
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

        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                if (qrOverlayScrim != null) {
                    dismissCenteredQrOverlay(true);
                    return;
                }
                if (activeModalOverlay != null) {
                    dismissTvModalPanel(true);
                    return;
                }
                if (osdVisible) {
                    setOsdVisible(false);
                    return;
                }
                long now = System.currentTimeMillis();
                if (now - lastBackPressAt < 2000L) {
                    finishWithOptionalHandoff();
                } else {
                    lastBackPressAt = now;
                    Toast.makeText(PlayerActivity.this, "再按一次返回退出播放", Toast.LENGTH_SHORT).show();
                }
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
        returnToDetailAllowed = getIntent().getBooleanExtra(EXTRA_RETURN_TO_DETAIL, false);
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

        // Apple TV / Infuse-style 0ms seamless handoff: reuse the live ExoPlayer from DetailActivity!
        ActivePlaybackSession claimed = (playerEngine == ExoPlayerHolder.ENGINE_EXO)
                ? ActivePlaybackSession.get().claimForPlayer(
                        playerOwnerToken, playerDetachCallback,
                        detail.siteKey, detail.vodId, lineIndex, episodeIndex, decoderMode)
                : null;
        if (claimed != null && claimed.getPlayer() != null) {
            attachClaimedExoSession(claimed);
            return;
        }

        if (preUrl != null && !preUrl.trim().isEmpty()) {
            currentResolvedUrl = preUrl.trim();
            currentHeaders = preHeaders != null ? preHeaders : new HashMap<>();
            if (ImageHelper.looksLikeQrImageUrl(currentResolvedUrl)) {
                hideLoadingSpinnerNow();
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

        // Decoupled high-contrast overlay for external SRT / VTT / ASS subtitles (0ms instant switch!)
        externalSubtitleView = new TextView(this);
        externalSubtitleView.setTextColor(0xFFF8FAFC);
        externalSubtitleView.setTypeface(Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD));
        externalSubtitleView.setGravity(Gravity.CENTER);
        externalSubtitleView.setBackground(Theme.roundedRect(0xA6080B12, 0, 0f, 8f, this));
        externalSubtitleView.setPadding(Theme.dp(this, 14), Theme.dp(this, 6), Theme.dp(this, 14), Theme.dp(this, 6));
        externalSubtitleView.setShadowLayer(4f, 0f, 2f, 0xDD000000);
        externalSubtitleView.setVisibility(View.GONE);
        ExoPlayerHolder.applyExternalSubtitleTextSize(externalSubtitleView, subtitleSizePreset, BuildConfig.IS_TV);
        FrameLayout.LayoutParams extSubLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        extSubLp.bottomMargin = Theme.dp(this, BuildConfig.IS_TV ? 48 : 36);
        extSubLp.leftMargin = Theme.dp(this, 32);
        extSubLp.rightMargin = Theme.dp(this, 32);
        root.addView(externalSubtitleView, extSubLp);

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
        backBtn.setOnClickListener(v -> finishWithOptionalHandoff());
        leftPill.addView(backBtn, new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40)));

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
            LinearLayout topRightPill = new LinearLayout(this);
            topRightPill.setOrientation(LinearLayout.HORIZONTAL);
            topRightPill.setGravity(Gravity.CENTER_VERTICAL);
            topRightPill.setBackground(Theme.roundedRect(0x620C101A, 0x36FFFFFF, 0.75f, 22f, this));
            topRightPill.setPadding(Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 4));

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                ImageView pipBtn = Theme.makeIconButton(this, Icons.Name.PIP, Theme.TEXT_PRIMARY, 0x00000000, "画中画");
                pipBtn.setOnClickListener(v -> enterPipNow());
                topRightPill.addView(pipBtn, new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40)));
            }

            ImageView lockTopBtn = Theme.makeIconButton(this, Icons.Name.LOCK, Theme.TEXT_PRIMARY, 0x00000000, "锁定屏幕");
            lockTopBtn.setOnClickListener(v -> setScreenLocked(true));
            topRightPill.addView(lockTopBtn, new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40)));
            topBar.addView(topRightPill);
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
        bottomBarRef = bottomBar;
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
        actScroll.setHorizontalFadingEdgeEnabled(true);
        actScroll.setFadingEdgeLength(Theme.dp(this, 20));
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.setGravity(Gravity.CENTER_VERTICAL);
        actionRowRef = actions;

        playPauseBtn = Theme.makePrimaryButton(this, "暂停");
        playPauseBtn.setId(View.generateViewId());
        playPauseBtn.setMinHeight(Theme.dp(this, 40));
        playPauseBtn.setMinimumHeight(Theme.dp(this, 40));
        playPauseBtn.setOnClickListener(v -> togglePlayPause());
        addActionBtn(actions, playPauseBtn);

        boolean hasMultiEp = detail != null && !detail.playLines.isEmpty()
                && detail.playLines.get(lineIndex).episodes.size() > 1;

        if (BuildConfig.IS_TV) {
            prevEpBtn = Theme.makeChipButton(this, "上一集", false);
            prevEpBtn.setVisibility(hasMultiEp ? View.VISIBLE : View.GONE);
            prevEpBtn.setOnClickListener(v -> stepEpisode(-1));
            addActionBtn(actions, prevEpBtn);
        }

        nextEpBtn = Theme.makeChipButton(this, "下一集", false);
        nextEpBtn.setVisibility(hasMultiEp ? View.VISIBLE : View.GONE);
        nextEpBtn.setOnClickListener(v -> stepEpisode(1));
        addActionBtn(actions, nextEpBtn);

        epPickerBtn = Theme.makeChipButton(this, "选集", false);
        epPickerBtn.setVisibility(hasMultiEp ? View.VISIBLE : View.GONE);
        epPickerBtn.setOnClickListener(v -> showEpisodePicker(epPickerBtn));
        addActionBtn(actions, epPickerBtn);

        Button lineBtn = Theme.makeChipButton(this, "换线路", false);
        lineBtn.setVisibility(detail != null && detail.playLines.size() > 1 ? View.VISIBLE : View.GONE);
        lineBtn.setOnClickListener(v -> showLinePicker(lineBtn));
        addActionBtn(actions, lineBtn);

        subtitleBtn = Theme.makeChipButton(this, "字幕", false);
        subtitleBtn.setOnClickListener(v -> showSubtitlePicker(subtitleBtn));
        addActionBtn(actions, subtitleBtn);

        engineBtn = Theme.makeChipButton(this, ExoPlayerHolder.engineAndDecoderBadge(playerEngine, decoderMode), false);
        engineBtn.setOnClickListener(v -> showPlayerEngineDialog(engineBtn));
        addActionBtn(actions, engineBtn);

        if (BuildConfig.IS_TV) {
            speedBtn = Theme.makeChipButton(this, "1.0x", false);
            Theme.applyTabularNums(speedBtn);
            speedBtn.setOnClickListener(v -> cycleSpeed());
            addActionBtn(actions, speedBtn);

            scaleBtn = Theme.makeChipButton(this, "适应", false);
            scaleBtn.setOnClickListener(v -> cycleScaling());
            addActionBtn(actions, scaleBtn);
        }

        qualityBtn = Theme.makeChipButton(this, "画质", false);
        qualityBtn.setVisibility(View.GONE);
        qualityBtn.setOnClickListener(v -> showQualityPicker(qualityBtn));
        addActionBtn(actions, qualityBtn);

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
            unlockFloatingBtn = Theme.makeIconButton(this, Icons.Name.UNLOCK, Theme.ACCENT_AMBER, 0xCC0D111A, "解锁屏幕");
            unlockFloatingBtn.setVisibility(View.GONE);
            unlockFloatingBtn.setOnClickListener(v -> setScreenLocked(false));
            FrameLayout.LayoutParams uLp = new FrameLayout.LayoutParams(Theme.dp(this, 44), Theme.dp(this, 44), Gravity.START | Gravity.CENTER_VERTICAL);
            int baseLeft = Theme.dp(this, 20);
            uLp.leftMargin = baseLeft;
            root.addView(unlockFloatingBtn, uLp);
            ViewCompat.setOnApplyWindowInsetsListener(unlockFloatingBtn, (v, insets) -> {
                Insets cut = insets.getInsets(WindowInsetsCompat.Type.displayCutout() | WindowInsetsCompat.Type.systemBars());
                FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) v.getLayoutParams();
                if (lp != null && lp.leftMargin != baseLeft + cut.left) {
                    lp.leftMargin = baseLeft + cut.left;
                    v.setLayoutParams(lp);
                }
                return insets;
            });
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
        ExoPlayerHolder.applyExternalSubtitleTextSize(systemSubtitleView, subtitleSizePreset, BuildConfig.IS_TV);
        ExoPlayerHolder.applyExternalSubtitleTextSize(externalSubtitleView, subtitleSizePreset, BuildConfig.IS_TV);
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
        showLoadingSpinnerImmediate();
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
                clearExternalSubtitle(true);
                if (ImageHelper.looksLikeQrImageUrl(currentResolvedUrl)) {
                    hideLoadingSpinnerNow();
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
                hideLoadingSpinnerNow();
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

    /**
     * 0ms zero-reload takeover of the live {@link ExoPlayer} already playing in {@code DetailActivity}.
     * Rebinds only the rendering surface and listeners — zero network reconnect, zero audio drop!
     */
    private void attachClaimedExoSession(ActivePlaybackSession claimed) {
        activeHistoryLineIdx = lineIndex;
        activeHistoryEpIdx = episodeIndex;
        currentResolvedUrl = claimed.getResolvedUrl();
        currentHeaders = claimed.getHeadersCopy();
        forceLocalProxy = claimed.isForceLocalProxy();
        decoderMode = claimed.getDecoderMode();
        currentVariants = claimed.getVariantsCopy();
        currentSubtitles = claimed.getSubtitlesCopy();
        activeExternalSubIdx = claimed.getActiveExternalSubIdx();
        userDisabledSubtitles = claimed.isUserDisabledSubtitles();

        if (qualityBtn != null && currentVariants.size() > 1) {
            qualityBtn.setVisibility(View.VISIBLE);
            qualityBtn.setText(currentVariants.get(0).label);
            updateActionRowFocusChain();
        }
        updateEngineBtnVisual();

        player = claimed.getPlayer();
        int curState = player.getPlaybackState();
        boolean alreadyReady = claimed.isPrepared() || curState == Player.STATE_READY;
        hasPreparedCurrent = alreadyReady;
        systemSurfaceView.setVisibility(View.GONE);
        systemSubtitleView.setVisibility(View.GONE);
        playerView.setVisibility(View.VISIBLE);

        // Fullscreen always ensures audible output even if inline preview was muted
        player.setVolume(1f);
        if (curState == Player.STATE_BUFFERING) {
            if (alreadyReady) {
                scheduleLoadingSpinnerDebounced();
            } else {
                showLoadingSpinnerImmediate();
            }
        } else {
            hideLoadingSpinnerNow();
            if (alreadyReady) hideCenterBanner();
        }

        bindExoPlayerViewAndListener(player, currentResolvedUrl, currentHeaders, pendingResumeMs);

        // If preview ended at final frame, rewind smoothly to 0; otherwise continue seamlessly
        if (curState == Player.STATE_ENDED) {
            player.seekTo(0L);
            player.play();
        } else if (!player.getPlayWhenReady()) {
            player.play();
        }
        if (playPauseBtn != null) {
            playPauseBtn.setText((player.isPlaying() || player.getPlayWhenReady()) ? "暂停" : "播放");
        }

        applyInitialExternalSubtitleIfNeeded();
        updateSubtitleBtnVisual();
        handler.removeCallbacks(tickTask);
        handler.post(tickTask);
        scheduleHideOsd();
    }

    private void detachForcedFromSession() {
        handler.removeCallbacks(tickTask);
        handler.removeCallbacks(showLoadingSpinnerTask);
        cancelExternalSubtitleLoad();
        if (player != null) {
            if (activePlayerListener != null) {
                try {
                    player.removeListener(activePlayerListener);
                } catch (Throwable ignored) {
                }
                activePlayerListener = null;
            }
            if (playerView != null) {
                playerView.setPlayer(null);
            }
            player = null;
        }
        hasPreparedCurrent = false;
    }

    private void startExoPlayback(String url, HashMap<String, String> headers, long resumeMs) {
        releasePlayer();
        activeHistoryLineIdx = lineIndex;
        activeHistoryEpIdx = episodeIndex;
        hasPreparedCurrent = false;
        systemSurfaceView.setVisibility(View.GONE);
        systemSubtitleView.setVisibility(View.GONE);
        playerView.setVisibility(View.VISIBLE);
        showLoadingSpinnerImmediate();

        player = ExoPlayerHolder.create(this, headers, decoderMode);
        String playFlag = (detail != null && lineIndex >= 0 && lineIndex < detail.playLines.size())
                ? detail.playLines.get(lineIndex).flag : "";
        ActivePlaybackSession.get().register(
                playerOwnerToken,
                playerDetachCallback,
                player,
                detail != null ? detail.siteKey : "",
                detail != null ? detail.vodId : "",
                playFlag,
                lineIndex,
                episodeIndex,
                url,
                headers,
                forceLocalProxy,
                decoderMode,
                currentVariants,
                currentSubtitles,
                activeExternalSubIdx,
                userDisabledSubtitles);

        boolean willUseExternalSub = !userDisabledSubtitles && !currentSubtitles.isEmpty()
                && (activeExternalSubIdx >= 0 || activeExternalSubIdx == ActivePlaybackSession.EXT_SUB_AUTO);
        if (userDisabledSubtitles || willUseExternalSub) {
            ExoPlayerHolder.disableSubtitles(player);
        }

        bindExoPlayerViewAndListener(player, url, headers, resumeMs);

        player.setMediaItem(ExoPlayerHolder.buildMediaItem(url, headers, forceLocalProxy));
        if (resumeMs > 2000L) {
            player.seekTo(resumeMs);
        }
        player.prepare();
        if (canAutoStartPlayback()) {
            player.play();
        } else {
            player.setPlayWhenReady(false);
            pausedByLifecycle = true;
            if (playPauseBtn != null) playPauseBtn.setText("播放");
        }

        applyInitialExternalSubtitleIfNeeded();
        handler.removeCallbacks(tickTask);
        handler.post(tickTask);
        scheduleHideOsd();
    }

    private void bindExoPlayerViewAndListener(
            ExoPlayer targetPlayer,
            String url,
            HashMap<String, String> headers,
            long fallbackRetryPosMs) {
        playerView.setPlayer(targetPlayer);
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), subtitleSizePreset, BuildConfig.IS_TV);
        ExoPlayerHolder.applyExternalSubtitleTextSize(externalSubtitleView, subtitleSizePreset, BuildConfig.IS_TV);
        targetPlayer.setPlaybackParameters(new PlaybackParameters(currentSpeed));

        if (activePlayerListener != null) {
            try {
                targetPlayer.removeListener(activePlayerListener);
            } catch (Throwable ignored) {
            }
        }
        activePlayerListener = new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int playbackState) {
                if (playbackState == Player.STATE_READY) {
                    hasPreparedCurrent = true;
                    ActivePlaybackSession.get().markPrepared(playerOwnerToken, true);
                    hideLoadingSpinnerNow();
                    hideCenterBanner();
                    playPauseBtn.setText(targetPlayer.isPlaying() ? "暂停" : "播放");
                    updateSubtitleBtnVisual();
                } else if (playbackState == Player.STATE_BUFFERING) {
                    if (hasPreparedCurrent) {
                        scheduleLoadingSpinnerDebounced();
                    } else {
                        showLoadingSpinnerImmediate();
                    }
                } else if (playbackState == Player.STATE_IDLE) {
                    hideLoadingSpinnerNow();
                } else if (playbackState == Player.STATE_ENDED) {
                    hideLoadingSpinnerNow();
                    if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                        stepEpisode(1);
                    }
                }
            }

            @Override
            public void onTracksChanged(@NonNull Tracks tracks) {
                updateSubtitleBtnVisual();
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                playPauseBtn.setText(isPlaying ? "暂停" : "播放");
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                hideLoadingSpinnerNow();
                long retryPos = hasPreparedCurrent && player != null
                        ? Math.max(0L, player.getCurrentPosition())
                        : fallbackRetryPosMs;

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
        };
        targetPlayer.addListener(activePlayerListener);
    }

    private void applyInitialExternalSubtitleIfNeeded() {
        if (userDisabledSubtitles
                || currentSubtitles.isEmpty()
                || activeExternalSubIdx == ActivePlaybackSession.EXT_SUB_EMBEDDED) {
            clearExternalSubtitle(false);
            return;
        }
        int targetIdx = (activeExternalSubIdx >= 0 && activeExternalSubIdx < currentSubtitles.size())
                ? activeExternalSubIdx
                : 0;
        activateExternalSubtitleTrack(targetIdx, false);
    }

    /**
     * Switches to an external SRT/VTT/ASS subtitle track in 0ms without touching or restarting ExoPlayer.
     */
    private void activateExternalSubtitleTrack(int idx, boolean showBanner) {
        if (idx < 0 || idx >= currentSubtitles.size()) return;
        Models.SubtitleItem sub = currentSubtitles.get(idx);
        if (sub == null || sub.url == null || sub.url.trim().isEmpty()) return;

        cancelExternalSubtitleLoad();
        final long mySeq = ++externalSubReqSeq;
        userDisabledSubtitles = false;
        activeExternalSubIdx = idx;

        // Disable embedded Media3 / System text track cleanly without touching video stream
        if (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null) {
            ExoPlayerHolder.disableSubtitles(player);
        } else if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null) {
            try {
                if (systemSelectedSubTrackIdx >= 0) systemPlayer.deselectTrack(systemSelectedSubTrackIdx);
            } catch (Throwable ignored) {
            }
            systemSelectedSubTrackIdx = -1;
            if (systemSubtitleView != null) {
                systemSubtitleView.setText("");
                systemSubtitleView.setVisibility(View.GONE);
            }
        }

        final String label = externalSubtitleLabel(sub, idx);
        syncSessionSubtitleState();
        updateSubtitleBtnVisual();

        ExternalSubtitleEngine.CueTrack cached =
                ExternalSubtitleEngine.getCached(sub.url, currentResolvedUrl, currentHeaders);
        if (cached != null) {
            activeExternalSubTrack = cached;
            lastExternalSubText = "";
            renderExternalSubtitleAt(getActivePositionMs());
            if (showBanner) {
                showCenterBanner("字幕：" + label);
                hideCenterBannerDelayed();
            }
            return;
        }

        activeExternalSubTrack = null;
        lastExternalSubText = "";
        if (externalSubtitleView != null) {
            externalSubtitleView.setText("");
            externalSubtitleView.setVisibility(View.GONE);
        }
        if (showBanner) {
            showCenterBanner("加载字幕：" + label);
            hideCenterBannerDelayed();
        }
        externalSubCancel = ExternalSubtitleEngine.loadAsync(
                this, sub.url, currentResolvedUrl, currentHeaders,
                new ExternalSubtitleEngine.Callback() {
                    @Override
                    public void onLoaded(ExternalSubtitleEngine.CueTrack track) {
                        if (isFinishing() || mySeq != externalSubReqSeq) return;
                        externalSubCancel = null;
                        activeExternalSubTrack = track;
                        lastExternalSubText = "";
                        renderExternalSubtitleAt(getActivePositionMs());
                        if (showBanner) {
                            showCenterBanner("字幕：" + label + "（" + track.size() + " 条）");
                            hideCenterBannerDelayed();
                        }
                    }

                    @Override
                    public void onError(String message) {
                        if (isFinishing() || mySeq != externalSubReqSeq) return;
                        externalSubCancel = null;
                        activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
                        syncSessionSubtitleState();
                        updateSubtitleBtnVisual();
                        if (showBanner) {
                            showCenterBanner("字幕加载失败：" + message);
                            hideCenterBannerDelayed();
                        }
                    }
                });
    }

    private void cancelExternalSubtitleLoad() {
        if (externalSubCancel != null) {
            externalSubCancel.cancel();
            externalSubCancel = null;
        }
    }

    private void clearExternalSubtitle(boolean resetIndex) {
        cancelExternalSubtitleLoad();
        externalSubReqSeq++;
        activeExternalSubTrack = null;
        lastExternalSubText = "";
        if (resetIndex) {
            activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_AUTO;
        }
        if (externalSubtitleView != null) {
            externalSubtitleView.setText("");
            externalSubtitleView.setVisibility(View.GONE);
        }
    }

    private void renderExternalSubtitleAt(long posMs) {
        if (externalSubtitleView == null) return;
        if (userDisabledSubtitles || activeExternalSubTrack == null || activeExternalSubIdx < 0) {
            if (externalSubtitleView.getVisibility() != View.GONE) {
                externalSubtitleView.setText("");
                externalSubtitleView.setVisibility(View.GONE);
                lastExternalSubText = "";
            }
            return;
        }
        String line = activeExternalSubTrack.activeTextAt(posMs);
        if (line.equals(lastExternalSubText)) return;
        lastExternalSubText = line;
        if (line.isEmpty()) {
            externalSubtitleView.setVisibility(View.GONE);
        } else {
            externalSubtitleView.setText(line);
            externalSubtitleView.setVisibility(View.VISIBLE);
        }
    }

    private String externalSubtitleLabel(Models.SubtitleItem sub, int index) {
        if (sub != null && sub.name != null && !sub.name.trim().isEmpty()) {
            return sub.name.trim();
        }
        return "外挂字幕 #" + (index + 1);
    }

    private String externalSubtitleDetail(Models.SubtitleItem sub) {
        if (sub == null) return "";
        String lang = ExoPlayerHolder.friendlyLanguage(sub.lang);
        String mime = ExoPlayerHolder.detectSubtitleMime(sub.url, sub.format, sub.name);
        String codec = ExoPlayerHolder.friendlySubtitleCodec(mime);
        if (!lang.isEmpty() && !codec.isEmpty()) return lang + " · " + codec;
        if (!lang.isEmpty()) return lang;
        return codec;
    }

    private void syncSessionSubtitleState() {
        ActivePlaybackSession.get().syncSubtitleState(
                playerOwnerToken, currentSubtitles, activeExternalSubIdx, userDisabledSubtitles);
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
        showLoadingSpinnerImmediate();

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
                hideLoadingSpinnerNow();
                hideCenterBanner();
                fitSystemVideoScaling(p.getVideoWidth(), p.getVideoHeight());
                if (resumeMs > 2000L && p.getDuration() > 0 && resumeMs < p.getDuration() - 3000L) {
                    p.seekTo((int) resumeMs);
                }
                if (canAutoStartPlayback()) {
                    p.start();
                    if (Math.abs(currentSpeed - 1.0f) > 0.05f) {
                        applyActiveSpeed(currentSpeed);
                    }
                    playPauseBtn.setText("暂停");
                } else {
                    pausedByLifecycle = true;
                    playPauseBtn.setText("播放");
                }
                // Auto-select external subtitle first if available; else first timed text track
                if (!userDisabledSubtitles && !currentSubtitles.isEmpty()) {
                    applyInitialExternalSubtitleIfNeeded();
                } else if (!userDisabledSubtitles) {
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
                hideLoadingSpinnerNow();
                showCenterBanner("系统原生内核播放失败(" + what + "/" + extra + ")，建议切回 Media3 或外部播放");
                setOsdVisible(true);
                return true;
            });
            mp.prepareAsync();
            handler.removeCallbacks(tickTask);
            handler.post(tickTask);
            scheduleHideOsd();
        } catch (Throwable t) {
            hideLoadingSpinnerNow();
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
        renderExternalSubtitleAt(safe);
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
        clearExternalSubtitle(true);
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
        if (userDisabledSubtitles) {
            subtitleBtn.setText("字幕 · 关");
            Theme.styleChip(this, subtitleBtn, false);
            return;
        }
        if (activeExternalSubIdx >= 0 && activeExternalSubIdx < currentSubtitles.size()) {
            String name = externalSubtitleLabel(currentSubtitles.get(activeExternalSubIdx), activeExternalSubIdx);
            String shortName = name.length() > 6 ? name.substring(0, 6) : name;
            subtitleBtn.setText("字幕 · " + shortName);
            Theme.styleChip(this, subtitleBtn, true);
            return;
        }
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
            int total = opts.size() + currentSubtitles.size();
            if (disabled && currentSubtitles.isEmpty()) {
                subtitleBtn.setText("字幕 · 关");
                Theme.styleChip(this, subtitleBtn, false);
            } else if (!disabled && active != null) {
                String shortName = active.label.length() > 6 ? active.label.substring(0, 6) : active.label;
                subtitleBtn.setText("字幕 · " + shortName);
                Theme.styleChip(this, subtitleBtn, true);
            } else if (total > 0) {
                subtitleBtn.setText("字幕(" + total + ")");
                Theme.styleChip(this, subtitleBtn, false);
            } else {
                subtitleBtn.setText("字幕");
                Theme.styleChip(this, subtitleBtn, false);
            }
        } else if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null) {
            int total = currentSubtitles.size();
            if (systemSelectedSubTrackIdx >= 0) {
                subtitleBtn.setText("字幕 · 开");
                Theme.styleChip(this, subtitleBtn, true);
            } else if (total > 0) {
                subtitleBtn.setText("字幕(" + total + ")");
                Theme.styleChip(this, subtitleBtn, false);
            } else {
                subtitleBtn.setText("字幕");
                Theme.styleChip(this, subtitleBtn, false);
            }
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
        if (!BuildConfig.IS_TV) {
            showMobileEngineSideSheet();
            return;
        }
        List<ModalChoice> items = new ArrayList<>();
        items.add(ModalChoice.header("播放器内核"));
        items.add(new ModalChoice(
                "Media3 (ExoPlayer) · 推荐",
                "硬解 / FFmpeg / 内嵌与外挂字幕",
                playerEngine == ExoPlayerHolder.ENGINE_EXO,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, decoderMode, forceLocalProxy)));
        items.add(new ModalChoice(
                "系统原生 (MediaPlayer)",
                "轻量系统内核，兼容老设备异常流",
                playerEngine == ExoPlayerHolder.ENGINE_SYSTEM,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_SYSTEM, decoderMode, forceLocalProxy)));
        items.add(new ModalChoice(
                "外部播放器 (MX / VLC / Kodi)",
                "交由本机外部播放器打开",
                false,
                this::openExternalCurrent));

        items.add(ModalChoice.header("解码方式（Media3）"));
        items.add(new ModalChoice(
                "智能硬解（自动回退 FFmpeg）",
                "优先 MediaCodec，遇 AC3/DTS 自动软解",
                playerEngine == ExoPlayerHolder.ENGINE_EXO && decoderMode == ExoPlayerHolder.DECODER_AUTO,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, ExoPlayerHolder.DECODER_AUTO, forceLocalProxy)));
        items.add(new ModalChoice(
                "纯硬解（MediaCodec）",
                "仅硬件解码，最低功耗",
                playerEngine == ExoPlayerHolder.ENGINE_EXO && decoderMode == ExoPlayerHolder.DECODER_HW_ONLY,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, ExoPlayerHolder.DECODER_HW_ONLY, forceLocalProxy)));
        items.add(new ModalChoice(
                "优先软解（FFmpeg）",
                "强制软件解码，解决绿屏/花屏/无声",
                playerEngine == ExoPlayerHolder.ENGINE_EXO && decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER,
                () -> switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, ExoPlayerHolder.DECODER_FFMPEG_PREFER, forceLocalProxy)));

        items.add(ModalChoice.header("流媒体传输"));
        items.add(new ModalChoice(
                "智能直连",
                "直接拉流，起播更快",
                !forceLocalProxy,
                () -> switchEngineAndDecoder(playerEngine, decoderMode, false)));
        items.add(new ModalChoice(
                "本地代理去壳",
                "注入请求头并去壳伪装分片",
                forceLocalProxy,
                () -> switchEngineAndDecoder(playerEngine, decoderMode, true)));

        showChoicePanel("播放与解码", "", items, returnFocus);
    }

    /**
     * Apple HIG Compact-Height Landscape Engine & Decoder Side Sheet:
     * Three crisp Segmented Controls + single dynamic hint + external player row.
     * Fits 100% on a single 390dp-tall landscape screen with ZERO scrolling.
     */
    private void showMobileEngineSideSheet() {
        ScrollView sv = new ScrollView(this);
        sv.setVerticalScrollBarEnabled(false);

        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);

        final TextView hintTv = Theme.makeMuted(this, "", 11.5f);
        hintTv.setLineSpacing(0f, 1.25f);

        final LinearLayout[] decoderSegRef = new LinearLayout[1];
        final Runnable[] refreshEngineSeg = new Runnable[1];
        final Runnable[] refreshDecoderSeg = new Runnable[1];
        final Runnable[] refreshProxySeg = new Runnable[1];

        Runnable updateSummary = () -> {
            if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM) {
                hintTv.setText("系统原生 MediaPlayer · 轻量省电，适合老旧片源；切换至 Media3 可启用 FFmpeg 软解与外挂字幕。");
            } else if (decoderMode == ExoPlayerHolder.DECODER_HW_ONLY) {
                hintTv.setText("Media3 纯硬解 · 仅用硬件 MediaCodec，最低功耗发热"
                        + (forceLocalProxy ? " · 已开启本地代理去壳。" : " · 切换自动在当前进度续播。"));
            } else if (decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER) {
                hintTv.setText("Media3 FFmpeg 优先软解 · 解决 AC3/DTS 无声、花屏或绿屏"
                        + (forceLocalProxy ? " · 已开启本地代理去壳。" : " · 切换自动续播。"));
            } else {
                hintTv.setText("Media3 智能硬解 · 优先硬件解码，遇异常格式自动回退 FFmpeg 软解"
                        + (forceLocalProxy ? " · 已开启本地代理去壳。" : " · 切换自动续播。"));
            }
            if (decoderSegRef[0] != null) {
                decoderSegRef[0].setAlpha(playerEngine == ExoPlayerHolder.ENGINE_EXO ? 1f : 0.45f);
            }
            if (refreshEngineSeg[0] != null) refreshEngineSeg[0].run();
            if (refreshDecoderSeg[0] != null) refreshDecoderSeg[0].run();
            if (refreshProxySeg[0] != null) refreshProxySeg[0].run();
        };

        // 1. Speed Segmented Control (direct 1-tap selection, no 5-tap blind cycling!)
        content.addView(makeSideSectionLabel("播放倍速", false));
        final float[] speedVals = new float[]{0.75f, 1.0f, 1.25f, 1.5f, 2.0f};
        SegmentedRow speedSeg = buildSegmentedRow(
                new String[]{"0.75×", "1.0×", "1.25×", "1.5×", "2.0×"},
                () -> {
                    for (int i = 0; i < speedVals.length; i++) {
                        if (Math.abs(currentSpeed - speedVals[i]) < 0.05f) return i;
                    }
                    return 1;
                },
                idx -> {
                    currentSpeed = speedVals[idx];
                    applyActiveSpeed(currentSpeed);
                    if (speedBtn != null) speedBtn.setText(String.format(Locale.US, "%.2gx", currentSpeed));
                    showCenterBanner(String.format(Locale.US, "倍速 %.2gx", currentSpeed));
                    hideCenterBannerDelayed();
                });
        content.addView(speedSeg.view);

        // 2. Scaling Segmented Control
        content.addView(makeSideSectionLabel("画面比例", true));
        SegmentedRow scaleSeg = buildSegmentedRow(
                new String[]{"适应", "铺满", "裁剪"},
                () -> scalingModeIdx,
                idx -> {
                    scalingModeIdx = idx;
                    if (scaleBtn != null) scaleBtn.setText(ExoPlayerHolder.scalingLabel(scalingModeIdx));
                    playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
                    if (systemPlayer != null && hasPreparedCurrent) {
                        fitSystemVideoScaling(systemPlayer.getVideoWidth(), systemPlayer.getVideoHeight());
                    }
                    showCenterBanner("画面比例：" + ExoPlayerHolder.scalingLabel(scalingModeIdx));
                    hideCenterBannerDelayed();
                });
        content.addView(scaleSeg.view);

        // 3. Engine Segmented Control
        content.addView(makeSideSectionLabel("播放内核", true));
        SegmentedRow engineSeg = buildSegmentedRow(
                new String[]{"Media3 推荐", "系统原生"},
                () -> playerEngine == ExoPlayerHolder.ENGINE_SYSTEM ? 1 : 0,
                idx -> {
                    int next = idx == 1 ? ExoPlayerHolder.ENGINE_SYSTEM : ExoPlayerHolder.ENGINE_EXO;
                    if (next != playerEngine) {
                        switchEngineAndDecoder(next, decoderMode, forceLocalProxy);
                    }
                    updateSummary.run();
                });
        refreshEngineSeg[0] = engineSeg.refresh;
        content.addView(engineSeg.view);

        // 2. Decoder Segmented Control
        content.addView(makeSideSectionLabel("解码方式", true));
        SegmentedRow decoderSeg = buildSegmentedRow(
                new String[]{"智能硬解", "纯硬解", "FFmpeg 软解"},
                () -> {
                    if (decoderMode == ExoPlayerHolder.DECODER_HW_ONLY) return 1;
                    if (decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER) return 2;
                    return 0;
                },
                idx -> {
                    int nextDec = idx == 1 ? ExoPlayerHolder.DECODER_HW_ONLY
                            : (idx == 2 ? ExoPlayerHolder.DECODER_FFMPEG_PREFER : ExoPlayerHolder.DECODER_AUTO);
                    if (playerEngine != ExoPlayerHolder.ENGINE_EXO || nextDec != decoderMode) {
                        switchEngineAndDecoder(ExoPlayerHolder.ENGINE_EXO, nextDec, forceLocalProxy);
                    }
                    updateSummary.run();
                });
        decoderSegRef[0] = decoderSeg.view;
        refreshDecoderSeg[0] = decoderSeg.refresh;
        content.addView(decoderSeg.view);

        // 3. Stream Transport Segmented Control
        content.addView(makeSideSectionLabel("传输方式", true));
        SegmentedRow proxySeg = buildSegmentedRow(
                new String[]{"智能直连", "本地代理去壳"},
                () -> forceLocalProxy ? 1 : 0,
                idx -> {
                    boolean nextProxy = idx == 1;
                    if (nextProxy != forceLocalProxy) {
                        switchEngineAndDecoder(playerEngine, decoderMode, nextProxy);
                    }
                    updateSummary.run();
                });
        refreshProxySeg[0] = proxySeg.refresh;
        content.addView(proxySeg.view);

        // Dynamic 1-line caption
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 10);
        hlp.bottomMargin = Theme.dp(this, 12);
        content.addView(hintTv, hlp);

        // External player inset grouped action row
        List<View> extRows = new ArrayList<>();
        extRows.add(buildDisclosureActionRow(
                Icons.Name.EXTERNAL,
                "外部播放器打开",
                "MX / VLC / Kodi",
                () -> {
                    dismissTvModalPanel(false);
                    openExternalCurrent();
                }));
        content.addView(buildInsetGroup(extRows));

        updateSummary.run();
        sv.addView(content);
        showMobileSideSheet("播放与解码", null, null, sv);
    }

    private void switchEngineAndDecoder(int nextEngine, int nextDecoder, boolean nextProxy) {
        long cur = getActivePositionMs();
        playerEngine = nextEngine;
        decoderMode = nextDecoder;
        forceLocalProxy = nextProxy;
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

    private static final class TrackRowBinding {
        final String key;
        final LinearLayout row;
        final TextView titleTv;
        final ImageView checkIv;

        TrackRowBinding(String key, LinearLayout row, TextView titleTv, ImageView checkIv) {
            this.key = key;
            this.row = row;
            this.titleTv = titleTv;
            this.checkIv = checkIv;
        }
    }

    private void showSubtitlePicker(View returnFocus) {
        if (BuildConfig.IS_TV) {
            showTvSubtitleModal(returnFocus);
        } else {
            showMobileSubtitleSideSheet();
        }
    }

    /**
     * Apple HIG Landscape Subtitle Side Inspector Sheet:
     * - Leaves >55% live video visible on the left for instant subtitle & font-size preview
     * - Pinned top controls: 4-segment Font Size control + Local File / URL import buttons
     * - Scrollable Apple Inset Grouped List (42dp single-line rows, hairline dividers, Chinese prioritized)
     * - Live in-place track & font-size switching without closing the drawer!
     */
    private void showMobileSubtitleSideSheet() {
        List<ExoPlayerHolder.SubtitleTrackOption> embeddedTracks = new ArrayList<>();
        boolean isExo = (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null);
        boolean isSys = (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null);
        boolean exoDisabled = isExo && ExoPlayerHolder.areSubtitlesDisabled(player);

        if (isExo) {
            List<ExoPlayerHolder.SubtitleTrackOption> all = ExoPlayerHolder.extractSubtitleTracks(player);
            for (ExoPlayerHolder.SubtitleTrackOption t : all) {
                if (!t.external) embeddedTracks.add(t);
            }
        }

        // System MediaPlayer timed-text tracks
        List<int[]> sysTrackIndices = new ArrayList<>();
        List<String> sysTrackLabels = new ArrayList<>();
        if (isSys) {
            try {
                MediaPlayer.TrackInfo[] infos = systemPlayer.getTrackInfo();
                int subNo = 0;
                for (int i = 0; i < infos.length; i++) {
                    if (infos[i].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) {
                        subNo++;
                        String lang = ExoPlayerHolder.friendlyLanguage(infos[i].getLanguage());
                        String label = lang.isEmpty() ? ("内嵌字幕 #" + subNo) : (lang + " #" + subNo);
                        sysTrackIndices.add(new int[]{i});
                        sysTrackLabels.add(label);
                    }
                }
            } catch (Throwable ignored) {
            }
        }

        int extCount = currentSubtitles.size();
        int totalCount = extCount + (isExo ? embeddedTracks.size() : sysTrackIndices.size());
        String badge = totalCount > 0 ? (totalCount + " 轨") : "无轨道";

        // ---- Pinned Top Controls (ALWAYS visible above the scrollable track list!) ----
        LinearLayout pinnedTop = new LinearLayout(this);
        pinnedTop.setOrientation(LinearLayout.VERTICAL);

        // Row 1: Font Size Apple HIG Segmented Control (live preview on left video!)
        LinearLayout sizeRow = new LinearLayout(this);
        sizeRow.setOrientation(LinearLayout.HORIZONTAL);
        sizeRow.setGravity(Gravity.CENTER_VERTICAL);
        TextView sizeLbl = Theme.makeMuted(this, "字号", 12f);
        sizeLbl.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams slLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slLp.rightMargin = Theme.dp(this, 8);
        sizeRow.addView(sizeLbl, slLp);

        final int[] presets = new int[]{
                ExoPlayerHolder.SUB_SIZE_SMALL,
                ExoPlayerHolder.SUB_SIZE_NORMAL,
                ExoPlayerHolder.SUB_SIZE_LARGE,
                ExoPlayerHolder.SUB_SIZE_XL
        };
        SegmentedRow sizeSeg = buildSegmentedRow(
                new String[]{"小", "标准", "大", "超大"},
                () -> Math.max(0, Math.min(3, subtitleSizePreset)),
                idx -> {
                    int preset = presets[idx];
                    subtitleSizePreset = preset;
                    ExoPlayerHolder.saveSubtitleSizePreset(this, preset);
                    ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), preset, BuildConfig.IS_TV);
                    applySystemSubtitleSize();
                    showCenterBanner("字幕字号：" + ExoPlayerHolder.subtitleSizeLabel(preset));
                    hideCenterBannerDelayed();
                });
        sizeRow.addView(sizeSeg.view, new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 1f));
        pinnedTop.addView(sizeRow, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Row 2: Compact External Subtitle Import Buttons (never buried below 15 tracks!)
        LinearLayout importRow = new LinearLayout(this);
        importRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams irLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        irLp.topMargin = Theme.dp(this, 7);

        LinearLayout localBtn = makeCompactSideActionPill(Icons.Name.PLUS, "本地字幕", () -> {
            dismissTvModalPanel(false);
            try {
                subtitleFilePicker.launch(new String[]{"*/*"});
            } catch (Throwable t) {
                Toast.makeText(this, "无法打开文件选择器：" + t.getMessage(), Toast.LENGTH_SHORT).show();
            }
        });
        LinearLayout urlBtn = makeCompactSideActionPill(Icons.Name.PLUS, "字幕链接", () -> {
            dismissTvModalPanel(false);
            showExternalSubtitleUrlDialog(subtitleBtn);
        });
        LinearLayout.LayoutParams lbLp = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
        lbLp.rightMargin = Theme.dp(this, 6);
        importRow.addView(localBtn, lbLp);
        importRow.addView(urlBtn, new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f));
        pinnedTop.addView(importRow, irLp);

        // ---- Scrollable Apple HIG Inset Grouped Track List ----
        ScrollView scroll = new ScrollView(this);
        scroll.setVerticalScrollBarEnabled(true);
        LinearLayout listHost = new LinearLayout(this);
        listHost.setOrientation(LinearLayout.VERTICAL);

        final List<TrackRowBinding> bindings = new ArrayList<>();
        final String[] activeKey = new String[]{"off"};
        if (!userDisabledSubtitles && activeExternalSubIdx >= 0 && activeExternalSubIdx < currentSubtitles.size()) {
            activeKey[0] = "ext:" + activeExternalSubIdx;
        } else if (!userDisabledSubtitles && isExo && !exoDisabled) {
            for (ExoPlayerHolder.SubtitleTrackOption t : embeddedTracks) {
                if (t.selected) {
                    activeKey[0] = "exo:" + t.groupIndex + ":" + t.trackIndex;
                    break;
                }
            }
        } else if (!userDisabledSubtitles && isSys && systemSelectedSubTrackIdx >= 0) {
            activeKey[0] = "sys:" + systemSelectedSubTrackIdx;
        }

        Runnable refreshChecks = () -> {
            for (TrackRowBinding b : bindings) {
                boolean sel = b.key.equals(activeKey[0]);
                b.row.setBackgroundColor(sel ? 0x1A4A9EFF : 0x00000000);
                b.titleTv.setTextColor(sel ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
                b.titleTv.setTypeface(sel ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                b.checkIv.setVisibility(sel ? View.VISIBLE : View.INVISIBLE);
            }
        };

        // Top Group: Off switch
        List<View> offGroup = new ArrayList<>();
        TrackRowBinding offBinding = buildCompactTrackRow("off", "关闭字幕", "", () -> {
            userDisabledSubtitles = true;
            clearExternalSubtitle(true);
            if (isExo && player != null) {
                ExoPlayerHolder.disableSubtitles(player);
            } else if (isSys && systemPlayer != null) {
                try {
                    if (systemSelectedSubTrackIdx >= 0) {
                        systemPlayer.deselectTrack(systemSelectedSubTrackIdx);
                    }
                } catch (Throwable ignored) {
                }
                systemSelectedSubTrackIdx = -1;
                systemSubtitleView.setText("");
                systemSubtitleView.setVisibility(View.GONE);
            }
            syncSessionSubtitleState();
            activeKey[0] = "off";
            refreshChecks.run();
            updateSubtitleBtnVisual();
            showCenterBanner("已关闭字幕");
            hideCenterBannerDelayed();
        });
        bindings.add(offBinding);
        offGroup.add(offBinding.row);
        listHost.addView(buildInsetGroup(offGroup));

        final View[] scrollTarget = new View[]{null};

        // Decoupled External Subtitles (0ms instant switch on both Media3 and System engines!)
        if (!currentSubtitles.isEmpty()) {
            listHost.addView(makeSideSectionLabel("外挂字幕 · " + currentSubtitles.size(), true));
            List<View> extViews = new ArrayList<>();
            for (int i = 0; i < currentSubtitles.size(); i++) {
                final int extIdx = i;
                Models.SubtitleItem sub = currentSubtitles.get(i);
                String label = externalSubtitleLabel(sub, i);
                String detailStr = externalSubtitleDetail(sub);
                String key = "ext:" + i;
                TrackRowBinding b = buildCompactTrackRow(key, label, detailStr, () -> {
                    activateExternalSubtitleTrack(extIdx, true);
                    activeKey[0] = key;
                    refreshChecks.run();
                });
                bindings.add(b);
                extViews.add(b.row);
                if (key.equals(activeKey[0])) scrollTarget[0] = b.row;
            }
            listHost.addView(buildInsetGroup(extViews));
        }

        if (isExo) {
            if (!embeddedTracks.isEmpty()) {
                listHost.addView(makeSideSectionLabel("内嵌字幕 · " + embeddedTracks.size(), true));
                List<View> embViews = new ArrayList<>();
                for (ExoPlayerHolder.SubtitleTrackOption t : embeddedTracks) {
                    String key = "exo:" + t.groupIndex + ":" + t.trackIndex;
                    TrackRowBinding b = buildCompactTrackRow(key, t.label, t.detail, () -> {
                        userDisabledSubtitles = false;
                        clearExternalSubtitle(false);
                        activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
                        ExoPlayerHolder.selectSubtitleTrack(player, t.groupIndex, t.trackIndex);
                        syncSessionSubtitleState();
                        activeKey[0] = key;
                        refreshChecks.run();
                        updateSubtitleBtnVisual();
                        showCenterBanner("字幕：" + t.label);
                        hideCenterBannerDelayed();
                    });
                    bindings.add(b);
                    embViews.add(b.row);
                    if (key.equals(activeKey[0])) scrollTarget[0] = b.row;
                }
                listHost.addView(buildInsetGroup(embViews));
            }
        } else if (isSys && !sysTrackIndices.isEmpty()) {
            listHost.addView(makeSideSectionLabel("内嵌字幕 · " + sysTrackIndices.size(), true));
            List<View> sysViews = new ArrayList<>();
            for (int i = 0; i < sysTrackIndices.size(); i++) {
                final int trackIdx = sysTrackIndices.get(i)[0];
                final String label = sysTrackLabels.get(i);
                String key = "sys:" + trackIdx;
                TrackRowBinding b = buildCompactTrackRow(key, label, "系统原生", () -> {
                    try {
                        userDisabledSubtitles = false;
                        clearExternalSubtitle(false);
                        activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
                        systemSubtitleView.setText("");
                        systemSubtitleView.setVisibility(View.GONE);
                        systemPlayer.selectTrack(trackIdx);
                        systemSelectedSubTrackIdx = trackIdx;
                        activeKey[0] = key;
                        refreshChecks.run();
                        updateSubtitleBtnVisual();
                        showCenterBanner("字幕：" + label);
                        hideCenterBannerDelayed();
                    } catch (Throwable t) {
                        Toast.makeText(this, "切换轨道失败：" + t.getMessage(), Toast.LENGTH_SHORT).show();
                    }
                });
                bindings.add(b);
                sysViews.add(b.row);
                if (key.equals(activeKey[0])) scrollTarget[0] = b.row;
            }
            listHost.addView(buildInsetGroup(sysViews));
        }

        if (totalCount == 0) {
            TextView emptyTv = Theme.makeMuted(this, "未检测到片源内嵌字幕，可点上方按钮导入外挂字幕。", 12f);
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            elp.topMargin = Theme.dp(this, 12);
            listHost.addView(emptyTv, elp);
        }

        refreshChecks.run();
        scroll.addView(listHost);
        showMobileSideSheet("字幕", badge, pinnedTop, scroll);

        if (scrollTarget[0] != null) {
            scroll.post(() -> {
                int y = 0;
                View v = scrollTarget[0];
                while (v != null && v != listHost) {
                    y += v.getTop();
                    v = (v.getParent() instanceof View) ? (View) v.getParent() : null;
                }
                scroll.scrollTo(0, Math.max(0, y - Theme.dp(this, 44)));
            });
        }
    }

    /**
     * 10-foot Android TV Subtitle Modal:
     * Pinned top horizontal quick bar ([关字幕] [字号: 标准] [+ 字幕链接]) + compact 44dp track list
     * with Chinese tracks prioritized at top and strict D-pad focus containment.
     */
    private void showTvSubtitleModal(View returnFocus) {
        flushOrCancelTvSeek(true);
        dismissTvModalPanel(false);
        modalReturnFocusView = returnFocus;
        if (osdRoot instanceof ViewGroup) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }

        boolean isExo = (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null);
        boolean isSys = (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null);
        boolean exoDisabled = isExo && ExoPlayerHolder.areSubtitlesDisabled(player);
        List<ExoPlayerHolder.SubtitleTrackOption> tracks = isExo
                ? ExoPlayerHolder.extractSubtitleTracks(player)
                : new ArrayList<>();

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0xCC12161F);
        scrim.setClickable(true);
        scrim.setOnClickListener(v -> dismissTvModalPanel(true));

        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(Theme.roundedRect(0xF6111622, 0x444A9EFF, 1.2f, 20f, this));
        card.setPadding(Theme.dp(this, 20), Theme.dp(this, 16), Theme.dp(this, 20), Theme.dp(this, 16));
        card.setClickable(true);

        // Header
        LinearLayout hdrRow = new LinearLayout(this);
        hdrRow.setOrientation(LinearLayout.HORIZONTAL);
        hdrRow.setGravity(Gravity.CENTER_VERTICAL);
        hdrRow.addView(Theme.makeTitle(this, "字幕", 18f),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        TextView tvTrackCountBadge = makeBadgePill("");
        tvTrackCountBadge.setVisibility(View.GONE);
        hdrRow.addView(tvTrackCountBadge);
        card.addView(hdrRow);

        // Pinned horizontal quick action bar (no pressing DOWN 16 times to resize subtitles!)
        LinearLayout quickBar = new LinearLayout(this);
        quickBar.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams qbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        qbLp.topMargin = Theme.dp(this, 10);
        qbLp.bottomMargin = Theme.dp(this, 10);

        boolean hasActiveExt = !userDisabledSubtitles
                && activeExternalSubIdx >= 0
                && activeExternalSubIdx < currentSubtitles.size();
        boolean currentlyOff = userDisabledSubtitles
                || (!hasActiveExt && ((isExo && (exoDisabled || tracks.isEmpty()))
                || (isSys && systemSelectedSubTrackIdx < 0)));
        Button offBtn = Theme.makeChipButton(this, "关闭字幕", currentlyOff);
        offBtn.setId(View.generateViewId());
        offBtn.setOnClickListener(v -> {
            userDisabledSubtitles = true;
            clearExternalSubtitle(true);
            if (isExo && player != null) {
                ExoPlayerHolder.disableSubtitles(player);
            } else if (isSys && systemPlayer != null) {
                try {
                    if (systemSelectedSubTrackIdx >= 0) systemPlayer.deselectTrack(systemSelectedSubTrackIdx);
                } catch (Throwable ignored) {
                }
                systemSelectedSubTrackIdx = -1;
                systemSubtitleView.setText("");
                systemSubtitleView.setVisibility(View.GONE);
            }
            syncSessionSubtitleState();
            updateSubtitleBtnVisual();
            showCenterBanner("已关闭字幕");
            hideCenterBannerDelayed();
            dismissTvModalPanel(true);
        });

        Button sizeBtn = Theme.makeChipButton(this, "字号 · " + ExoPlayerHolder.subtitleSizeLabel(subtitleSizePreset), false);
        sizeBtn.setId(View.generateViewId());
        sizeBtn.setOnClickListener(v -> {
            subtitleSizePreset = (subtitleSizePreset + 1) % 4;
            ExoPlayerHolder.saveSubtitleSizePreset(this, subtitleSizePreset);
            ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), subtitleSizePreset, BuildConfig.IS_TV);
            applySystemSubtitleSize();
            sizeBtn.setText("字号 · " + ExoPlayerHolder.subtitleSizeLabel(subtitleSizePreset));
            showCenterBanner("字幕字号：" + ExoPlayerHolder.subtitleSizeLabel(subtitleSizePreset));
            hideCenterBannerDelayed();
        });

        Button urlBtn = Theme.makeChipButton(this, "+ 字幕链接", false);
        urlBtn.setId(View.generateViewId());
        urlBtn.setOnClickListener(v -> {
            dismissTvModalPanel(false);
            showExternalSubtitleUrlDialog(returnFocus);
        });

        LinearLayout.LayoutParams qItemLp1 = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
        qItemLp1.rightMargin = Theme.dp(this, 8);
        LinearLayout.LayoutParams qItemLp2 = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
        qItemLp2.rightMargin = Theme.dp(this, 8);
        quickBar.addView(offBtn, qItemLp1);
        quickBar.addView(sizeBtn, qItemLp2);
        quickBar.addView(urlBtn, new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f));
        card.addView(quickBar, qbLp);

        View divider = new View(this);
        divider.setBackgroundColor(Theme.BORDER_HAIRLINE);
        LinearLayout.LayoutParams divLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        divLp.bottomMargin = Theme.dp(this, 8);
        card.addView(divider, divLp);

        int maxListH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.52f);
        MaxHeightScrollView scroll = new MaxHeightScrollView(this, maxListH);
        scroll.setVerticalScrollBarEnabled(true);
        LinearLayout listBox = new LinearLayout(this);
        listBox.setOrientation(LinearLayout.VERTICAL);

        List<View> trackViews = new ArrayList<>();
        View activeFocus = null;

        // Decoupled External Subtitles (0ms instant switch without reloading player!)
        for (int i = 0; i < currentSubtitles.size(); i++) {
            final int extIdx = i;
            Models.SubtitleItem sub = currentSubtitles.get(i);
            String label = externalSubtitleLabel(sub, i);
            String detailStr = externalSubtitleDetail(sub);
            String tag = "外挂" + (detailStr.isEmpty() ? "" : (" · " + detailStr));
            boolean sel = !userDisabledSubtitles && activeExternalSubIdx == i;
            LinearLayout row = buildChoiceRow(new ModalChoice(label, tag, sel, null), () -> {
                activateExternalSubtitleTrack(extIdx, true);
                dismissTvModalPanel(true);
            });
            row.setId(View.generateViewId());
            if (sel && activeFocus == null) activeFocus = row;
            trackViews.add(row);
            LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            rlp.bottomMargin = Theme.dp(this, 5);
            listBox.addView(row, rlp);
        }

        if (isExo) {
            for (ExoPlayerHolder.SubtitleTrackOption t : tracks) {
                if (t.external) continue;
                boolean sel = !userDisabledSubtitles && activeExternalSubIdx < 0 && !exoDisabled && t.selected;
                String tag = "内嵌" + (t.detail.isEmpty() ? "" : (" · " + t.detail));
                LinearLayout row = buildChoiceRow(new ModalChoice(t.label, tag, sel, null), () -> {
                    userDisabledSubtitles = false;
                    clearExternalSubtitle(false);
                    activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
                    ExoPlayerHolder.selectSubtitleTrack(player, t.groupIndex, t.trackIndex);
                    syncSessionSubtitleState();
                    updateSubtitleBtnVisual();
                    showCenterBanner("字幕：" + t.label);
                    hideCenterBannerDelayed();
                    dismissTvModalPanel(true);
                });
                row.setId(View.generateViewId());
                if (sel && activeFocus == null) activeFocus = row;
                trackViews.add(row);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rlp.bottomMargin = Theme.dp(this, 5);
                listBox.addView(row, rlp);
            }
        } else if (isSys) {
            try {
                MediaPlayer.TrackInfo[] infos = systemPlayer.getTrackInfo();
                int subNo = 0;
                for (int i = 0; i < infos.length; i++) {
                    if (infos[i].getTrackType() == MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_TIMEDTEXT) {
                        final int trackIdx = i;
                        subNo++;
                        String lang = ExoPlayerHolder.friendlyLanguage(infos[i].getLanguage());
                        String label = lang.isEmpty() ? ("内嵌字幕 #" + subNo) : (lang + " #" + subNo);
                        boolean sel = !userDisabledSubtitles && activeExternalSubIdx < 0 && systemSelectedSubTrackIdx == trackIdx;
                        LinearLayout row = buildChoiceRow(new ModalChoice(label, "系统原生", sel, null), () -> {
                            try {
                                userDisabledSubtitles = false;
                                clearExternalSubtitle(false);
                                activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
                                systemSubtitleView.setText("");
                                systemSubtitleView.setVisibility(View.GONE);
                                systemPlayer.selectTrack(trackIdx);
                                systemSelectedSubTrackIdx = trackIdx;
                                updateSubtitleBtnVisual();
                                showCenterBanner("字幕：" + label);
                                hideCenterBannerDelayed();
                            } catch (Throwable t) {
                                Toast.makeText(this, "切换轨道失败：" + t.getMessage(), Toast.LENGTH_SHORT).show();
                            }
                            dismissTvModalPanel(true);
                        });
                        row.setId(View.generateViewId());
                        if (sel && activeFocus == null) activeFocus = row;
                        trackViews.add(row);
                        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                        rlp.bottomMargin = Theme.dp(this, 5);
                        listBox.addView(row, rlp);
                    }
                }
            } catch (Throwable ignored) {
            }
        }

        if (!trackViews.isEmpty()) {
            tvTrackCountBadge.setText(trackViews.size() + " 轨");
            tvTrackCountBadge.setVisibility(View.VISIBLE);
        } else {
            TextView emptyTv = Theme.makeMuted(this, "当前片源未检测到内嵌字幕，可使用上方「+ 字幕链接」导入。", 13f);
            emptyTv.setPadding(Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10));
            listBox.addView(emptyTv);
        }

        // Strict D-pad focus wiring between Top Quick Bar <-> Track List
        int firstTrackId = trackViews.isEmpty() ? offBtn.getId() : trackViews.get(0).getId();
        offBtn.setNextFocusLeftId(offBtn.getId());
        offBtn.setNextFocusRightId(sizeBtn.getId());
        offBtn.setNextFocusUpId(offBtn.getId());
        offBtn.setNextFocusDownId(trackViews.isEmpty() ? offBtn.getId() : firstTrackId);

        sizeBtn.setNextFocusLeftId(offBtn.getId());
        sizeBtn.setNextFocusRightId(urlBtn.getId());
        sizeBtn.setNextFocusUpId(sizeBtn.getId());
        sizeBtn.setNextFocusDownId(trackViews.isEmpty() ? sizeBtn.getId() : firstTrackId);

        urlBtn.setNextFocusLeftId(sizeBtn.getId());
        urlBtn.setNextFocusRightId(urlBtn.getId());
        urlBtn.setNextFocusUpId(urlBtn.getId());
        urlBtn.setNextFocusDownId(trackViews.isEmpty() ? urlBtn.getId() : firstTrackId);

        for (int i = 0; i < trackViews.size(); i++) {
            View cur = trackViews.get(i);
            cur.setNextFocusLeftId(cur.getId());
            cur.setNextFocusRightId(cur.getId());
            cur.setNextFocusUpId(i == 0 ? offBtn.getId() : trackViews.get(i - 1).getId());
            cur.setNextFocusDownId(i + 1 < trackViews.size() ? trackViews.get(i + 1).getId() : cur.getId());
        }

        scroll.addView(listBox);
        card.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        int cardW = Math.min(Theme.dp(this, 540), Math.round(getResources().getDisplayMetrics().widthPixels * 0.72f));
        scrim.addView(card, new FrameLayout.LayoutParams(
                cardW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        activeModalOverlay = scrim;
        rootContainer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        final View targetFocus = activeFocus != null ? activeFocus : (trackViews.isEmpty() ? offBtn : trackViews.get(0));
        targetFocus.post(() -> {
            targetFocus.requestFocus();
            if (targetFocus != offBtn) {
                scroll.smoothScrollTo(0, Math.max(0, targetFocus.getTop() - Theme.dp(this, 44)));
            }
        });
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
        if (!BuildConfig.IS_TV) {
            // In-window IME-safe Side Sheet (zero system-bar pop-in, never crushed by landscape keyboard!)
            ScrollView sv = new ScrollView(this);
            LinearLayout box = new LinearLayout(this);
            box.setOrientation(LinearLayout.VERTICAL);

            TextView lbl = makeSideSectionLabel("外挂字幕直链 (.srt / .ass / .vtt)", false);
            box.addView(lbl);

            EditText urlEt = Theme.makeInput(this, "粘贴 http(s):// 字幕直链");
            box.addView(urlEt);

            Button loadBtn = Theme.makePrimaryButton(this, "加载并启用字幕");
            loadBtn.setOnClickListener(v -> {
                String url = urlEt.getText().toString().trim();
                if (url.isEmpty()) return;
                String label = "网络外挂字幕";
                int slash = url.lastIndexOf('/');
                if (slash >= 0 && slash + 1 < url.length()) {
                    String tail = url.substring(slash + 1).split("[?#]", 2)[0];
                    if (!tail.isEmpty() && tail.length() <= 32) label = tail;
                }
                dismissTvModalPanel(false);
                attachAndActivateExternalSubtitle(url, label, "");
            });
            LinearLayout.LayoutParams lLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lLp.topMargin = Theme.dp(this, 12);
            box.addView(loadBtn, lLp);

            sv.addView(box);
            showMobileSideSheet("导入字幕链接", null, null, sv);
            urlEt.post(urlEt::requestFocus);
            return;
        }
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
        Models.SubtitleItem item = new Models.SubtitleItem();
        item.url = url;
        item.name = name;
        item.format = format;
        currentSubtitles.add(item);
        int newIdx = currentSubtitles.size() - 1;
        // 0ms decoupled external subtitle activation — ZERO ExoPlayer reload or buffering!
        activateExternalSubtitleTrack(newIdx, true);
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
        if (BuildConfig.IS_TV) {
            showTvEpisodeGridModal(line, returnFocus);
        } else {
            showMobileEpisodeSideSheet(line);
        }
    }

    /** Mobile Landscape Episode Side Sheet: 20-ep range tabs + 3-column pill grid (15-18 eps visible at once!). */
    private void showMobileEpisodeSideSheet(Models.PlayLine line) {
        int total = line.episodes.size();
        int pageSize = 20;
        int pageCount = Math.max(1, (total + pageSize - 1) / pageSize);
        final int[] curPage = new int[]{Math.min(pageCount - 1, episodeIndex / pageSize)};

        ScrollView gridScroll = new ScrollView(this);
        gridScroll.setVerticalScrollBarEnabled(true);
        LinearLayout gridHost = new LinearLayout(this);
        gridHost.setOrientation(LinearLayout.VERTICAL);
        gridScroll.addView(gridHost);

        Runnable renderGrid = () -> {
            gridHost.removeAllViews();
            int start = curPage[0] * pageSize;
            int end = Math.min(total, start + pageSize);
            int maxLen = 0;
            for (int i = start; i < end; i++) {
                String n = line.episodes.get(i).name;
                if (n != null && n.length() > maxLen) maxLen = n.length();
            }
            int cols = maxLen > 12 ? 1 : (maxLen > 6 ? 2 : 3);
            int gap = Theme.dp(this, 6);
            LinearLayout row = null;
            for (int i = start; i < end; i++) {
                if ((i - start) % cols == 0) {
                    row = new LinearLayout(this);
                    row.setOrientation(LinearLayout.HORIZONTAL);
                    LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    rlp.bottomMargin = gap;
                    gridHost.addView(row, rlp);
                }
                final int idx = i;
                Models.EpisodeItem ep = line.episodes.get(i);
                boolean active = (i == episodeIndex);
                TextView pill = new TextView(this);
                pill.setText(ep.name);
                pill.setSingleLine(true);
                pill.setEllipsize(TextUtils.TruncateAt.END);
                pill.setGravity(cols == 1 ? (Gravity.CENTER_VERTICAL | Gravity.START) : Gravity.CENTER);
                pill.setTextSize(cols == 1 ? 13f : 12.5f);
                pill.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                pill.setTextColor(active ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
                pill.setBackground(Theme.focusableCardBg(this, 0xFF151C2A, active, 10f));
                int ph = Theme.dp(this, cols == 1 ? 12 : 6);
                pill.setPadding(ph, 0, ph, 0);
                Theme.attachPressFeedback(pill, 0.96f);
                pill.setOnClickListener(v -> {
                    dismissTvModalPanel(false);
                    flushOrCancelTvSeek(false);
                    releasePlayer();
                    episodeIndex = idx;
                    resetPerStreamFallbackFlags();
                    resolveAndPlayCurrent(0L);
                });
                LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
                if ((i - start) % cols != cols - 1) plp.rightMargin = gap;
                row.addView(pill, plp);
            }
            if (row != null) {
                int rem = (end - start) % cols;
                if (rem != 0) {
                    for (int k = rem; k < cols; k++) {
                        View sp = new View(this);
                        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
                        if (k != cols - 1) slp.rightMargin = gap;
                        row.addView(sp, slp);
                    }
                }
            }
            gridScroll.scrollTo(0, 0);
        };

        View pinnedRanges = null;
        if (pageCount > 1) {
            HorizontalScrollView hsv = new HorizontalScrollView(this);
            hsv.setHorizontalScrollBarEnabled(false);
            LinearLayout tabRow = new LinearLayout(this);
            tabRow.setOrientation(LinearLayout.HORIZONTAL);
            List<TextView> tabViews = new ArrayList<>();
            Runnable styleTabs = () -> {
                for (int p = 0; p < tabViews.size(); p++) {
                    boolean act = (p == curPage[0]);
                    TextView tv = tabViews.get(p);
                    tv.setBackground(Theme.roundedRect(
                            act ? 0x2E4A9EFF : 0x12FFFFFF,
                            act ? 0x664A9EFF : 0x1AFFFFFF,
                            0.7f, 15f, this));
                    tv.setTextColor(act ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_SECONDARY);
                    tv.setTypeface(act ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                }
            };
            for (int p = 0; p < pageCount; p++) {
                final int pageIdx = p;
                int s = p * pageSize + 1;
                int e = Math.min(total, (p + 1) * pageSize);
                TextView tab = new TextView(this);
                tab.setText(s + "-" + e);
                tab.setTextSize(11.5f);
                Theme.applyTabularNums(tab);
                tab.setGravity(Gravity.CENTER);
                tab.setPadding(Theme.dp(this, 10), Theme.dp(this, 5), Theme.dp(this, 10), Theme.dp(this, 5));
                tab.setOnClickListener(v -> {
                    curPage[0] = pageIdx;
                    styleTabs.run();
                    renderGrid.run();
                });
                tabViews.add(tab);
                LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, Theme.dp(this, 36));
                tlp.rightMargin = Theme.dp(this, 6);
                tabRow.addView(tab, tlp);
            }
            styleTabs.run();
            hsv.addView(tabRow);
            pinnedRanges = hsv;
        }

        renderGrid.run();
        showMobileSideSheet("选集", line.flag + " · " + total + " 集", pinnedRanges, gridScroll);
    }

    /** 10-foot Android TV 4-Column D-pad Grid Episode Modal (with 20-ep range tabs for long series). */
    private void showTvEpisodeGridModal(Models.PlayLine line, View returnFocus) {
        flushOrCancelTvSeek(true);
        dismissTvModalPanel(false);
        modalReturnFocusView = returnFocus;
        if (osdRoot instanceof ViewGroup) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }

        int total = line.episodes.size();
        int pageSize = 24;
        int pageCount = Math.max(1, (total + pageSize - 1) / pageSize);
        final int[] curPage = new int[]{Math.min(pageCount - 1, episodeIndex / pageSize)};

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0xCC12161F);
        scrim.setClickable(true);
        scrim.setOnClickListener(v -> dismissTvModalPanel(true));

        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(Theme.roundedRect(0xF6111622, 0x444A9EFF, 1.2f, 20f, this));
        card.setPadding(Theme.dp(this, 20), Theme.dp(this, 16), Theme.dp(this, 20), Theme.dp(this, 16));
        card.setClickable(true);

        LinearLayout hdrRow = new LinearLayout(this);
        hdrRow.setOrientation(LinearLayout.HORIZONTAL);
        hdrRow.setGravity(Gravity.CENTER_VERTICAL);
        hdrRow.addView(Theme.makeTitle(this, "选集 · " + line.flag, 17.5f),
                new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        hdrRow.addView(makeBadgePill("共 " + total + " 集"));
        card.addView(hdrRow);

        List<Button> rangeBtns = new ArrayList<>();
        if (pageCount > 1) {
            HorizontalScrollView hsv = new HorizontalScrollView(this);
            hsv.setHorizontalScrollBarEnabled(false);
            LinearLayout rangeRow = new LinearLayout(this);
            rangeRow.setOrientation(LinearLayout.HORIZONTAL);
            for (int p = 0; p < pageCount; p++) {
                int s = p * pageSize + 1;
                int e = Math.min(total, (p + 1) * pageSize);
                Button rb = Theme.makeChipButton(this, s + "-" + e, p == curPage[0]);
                rb.setId(View.generateViewId());
                rb.setMinHeight(Theme.dp(this, 32));
                rb.setMinimumHeight(Theme.dp(this, 32));
                rangeBtns.add(rb);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, Theme.dp(this, 32));
                rlp.rightMargin = Theme.dp(this, 8);
                rangeRow.addView(rb, rlp);
            }
            hsv.addView(rangeRow);
            LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            hlp.topMargin = Theme.dp(this, 10);
            card.addView(hsv, hlp);
        }

        View divider = new View(this);
        divider.setBackgroundColor(Theme.BORDER_HAIRLINE);
        LinearLayout.LayoutParams divLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        divLp.topMargin = Theme.dp(this, 10);
        divLp.bottomMargin = Theme.dp(this, 10);
        card.addView(divider, divLp);

        int maxGridH = Math.round(getResources().getDisplayMetrics().heightPixels * 0.54f);
        MaxHeightScrollView scroll = new MaxHeightScrollView(this, maxGridH);
        LinearLayout gridBox = new LinearLayout(this);
        gridBox.setOrientation(LinearLayout.VERTICAL);
        scroll.addView(gridBox);
        card.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        final Runnable[] renderTvGrid = new Runnable[1];
        renderTvGrid[0] = () -> {
            gridBox.removeAllViews();
            for (int p = 0; p < rangeBtns.size(); p++) {
                Theme.styleChip(this, rangeBtns.get(p), p == curPage[0]);
            }
            int start = curPage[0] * pageSize;
            int end = Math.min(total, start + pageSize);
            int maxLen = 0;
            for (int i = start; i < end; i++) {
                String n = line.episodes.get(i).name;
                if (n != null && n.length() > maxLen) maxLen = n.length();
            }
            int cols = maxLen > 12 ? 2 : (maxLen > 7 ? 3 : 4);
            int gap = Theme.dp(this, 8);
            List<View> cells = new ArrayList<>();
            View activeCell = null;
            LinearLayout row = null;

            for (int i = start; i < end; i++) {
                if ((i - start) % cols == 0) {
                    row = new LinearLayout(this);
                    row.setOrientation(LinearLayout.HORIZONTAL);
                    LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    rlp.bottomMargin = gap;
                    gridBox.addView(row, rlp);
                }
                final int idx = i;
                Models.EpisodeItem ep = line.episodes.get(i);
                boolean active = (i == episodeIndex);
                TextView cell = new TextView(this);
                cell.setId(View.generateViewId());
                cell.setFocusable(true);
                cell.setClickable(true);
                cell.setText(ep.name);
                cell.setSingleLine(true);
                cell.setEllipsize(TextUtils.TruncateAt.END);
                cell.setGravity(Gravity.CENTER);
                cell.setTextSize(13.5f);
                cell.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                cell.setTextColor(active ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
                cell.setBackground(Theme.focusableCardBg(this, Theme.BG_ELEVATED, active, 10f));
                cell.setPadding(Theme.dp(this, 8), 0, Theme.dp(this, 8), 0);
                cell.setOnClickListener(v -> {
                    dismissTvModalPanel(true);
                    flushOrCancelTvSeek(false);
                    releasePlayer();
                    episodeIndex = idx;
                    resetPerStreamFallbackFlags();
                    resolveAndPlayCurrent(0L);
                });
                cells.add(cell);
                if (active) activeCell = cell;
                LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(0, Theme.dp(this, 42), 1f);
                if ((i - start) % cols != cols - 1) clp.rightMargin = gap;
                row.addView(cell, clp);
            }
            if (row != null) {
                int rem = (end - start) % cols;
                if (rem != 0) {
                    for (int k = rem; k < cols; k++) {
                        View sp = new View(this);
                        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, Theme.dp(this, 42), 1f);
                        if (k != cols - 1) slp.rightMargin = gap;
                        row.addView(sp, slp);
                    }
                }
            }

            // 2D grid D-pad wiring + range tabs wiring
            int activeRangeId = rangeBtns.isEmpty() ? View.NO_ID : rangeBtns.get(curPage[0]).getId();
            for (int p = 0; p < rangeBtns.size(); p++) {
                Button rb = rangeBtns.get(p);
                rb.setNextFocusLeftId(p > 0 ? rangeBtns.get(p - 1).getId() : rb.getId());
                rb.setNextFocusRightId(p + 1 < rangeBtns.size() ? rangeBtns.get(p + 1).getId() : rb.getId());
                rb.setNextFocusUpId(rb.getId());
                rb.setNextFocusDownId(cells.isEmpty() ? rb.getId() : cells.get(0).getId());
            }
            for (int c = 0; c < cells.size(); c++) {
                View v = cells.get(c);
                int col = c % cols;
                v.setNextFocusLeftId(col > 0 ? cells.get(c - 1).getId() : v.getId());
                v.setNextFocusRightId((col < cols - 1 && c + 1 < cells.size()) ? cells.get(c + 1).getId() : v.getId());
                if (c - cols >= 0) {
                    v.setNextFocusUpId(cells.get(c - cols).getId());
                } else if (activeRangeId != View.NO_ID) {
                    v.setNextFocusUpId(activeRangeId);
                } else {
                    v.setNextFocusUpId(v.getId());
                }
                v.setNextFocusDownId(c + cols < cells.size() ? cells.get(c + cols).getId() : v.getId());
            }

            final View focusTarget = activeCell != null ? activeCell : (cells.isEmpty() ? null : cells.get(0));
            if (focusTarget != null) {
                focusTarget.post(focusTarget::requestFocus);
            }
        };

        for (int p = 0; p < rangeBtns.size(); p++) {
            final int pageIdx = p;
            rangeBtns.get(p).setOnClickListener(v -> {
                curPage[0] = pageIdx;
                renderTvGrid[0].run();
            });
        }

        int cardW = Math.min(Theme.dp(this, 580), Math.round(getResources().getDisplayMetrics().widthPixels * 0.76f));
        scrim.addView(card, new FrameLayout.LayoutParams(
                cardW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        activeModalOverlay = scrim;
        rootContainer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        renderTvGrid[0].run();
    }

    private void showLinePicker(View returnFocus) {
        List<ModalChoice> items = new ArrayList<>();
        for (int i = 0; i < detail.playLines.size(); i++) {
            final int idx = i;
            Models.PlayLine l = detail.playLines.get(i);
            items.add(new ModalChoice(
                    l.flag,
                    l.episodes.size() + " 集",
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
        showChoicePanel("切换线路", detail.playLines.size() + " 条", items, returnFocus);
    }

    private void showQualityPicker(View returnFocus) {
        if (currentVariants.size() <= 1) return;
        List<ModalChoice> items = new ArrayList<>();
        for (Models.QualityVariant q : currentVariants) {
            items.add(new ModalChoice(
                    q.label,
                    "",
                    q.url.equals(currentResolvedUrl),
                    () -> {
                        long curPos = getActivePositionMs();
                        currentResolvedUrl = q.url;
                        if (qualityBtn != null) qualityBtn.setText(q.label);
                        startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, curPos);
                    }));
        }
        showChoicePanel("清晰度", currentVariants.size() + " 档", items, returnFocus);
    }

    // ==================== UNIFIED MODAL RENDERER (TV FOCUS-TRAPPED / MOBILE SIDE INSPECTOR SHEET) ====================

    private void showChoicePanel(String title, String badgeOrSubtitle, List<ModalChoice> items, View returnFocus) {
        handler.removeCallbacks(hideOsdTask);
        if (BuildConfig.IS_TV) {
            showTvModalPanel(title, badgeOrSubtitle, items, returnFocus);
        } else {
            showMobileListSideSheet(title, badgeOrSubtitle, items);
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

        boolean compactLandscape = !BuildConfig.IS_TV && Theme.screenHeightDp(this) < 480;
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(compactLandscape ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        card.setGravity(Gravity.CENTER);
        card.setBackground(Theme.roundedRect(0xF6121723, 0x38FFFFFF, 1f, 20f, this));
        card.setPadding(Theme.dp(this, compactLandscape ? 18 : 22), Theme.dp(this, compactLandscape ? 14 : 20),
                Theme.dp(this, compactLandscape ? 18 : 22), Theme.dp(this, compactLandscape ? 14 : 18));
        card.setClickable(true);

        FrameLayout qrFrame = new FrameLayout(this);
        qrFrame.setBackground(Theme.roundedRect(0xFFFFFFFF, 0, 0f, 14f, this));
        qrFrame.setPadding(Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10));
        ImageView qrImg = new ImageView(this);
        qrImg.setScaleType(ImageView.ScaleType.FIT_CENTER);
        ImageHelper.loadQrImage(qrImg, imageUrl, headers);
        int qrPx = Theme.dp(this, BuildConfig.IS_TV ? 228 : (compactLandscape ? 164 : 196));
        qrFrame.addView(qrImg, new FrameLayout.LayoutParams(qrPx, qrPx, Gravity.CENTER));

        LinearLayout infoCol = new LinearLayout(this);
        infoCol.setOrientation(LinearLayout.VERTICAL);
        infoCol.setGravity(compactLandscape ? Gravity.START : Gravity.CENTER_HORIZONTAL);
        infoCol.addView(Theme.makeTitle(this, title, 16.5f));

        TextView hintTv = Theme.makeMuted(this, hint, 12.5f);
        hintTv.setGravity(compactLandscape ? Gravity.START : Gravity.CENTER);
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hlp.topMargin = Theme.dp(this, 6);
        hlp.bottomMargin = Theme.dp(this, compactLandscape ? 14 : 12);
        infoCol.addView(hintTv, hlp);

        LinearLayout btnRow = new LinearLayout(this);
        btnRow.setOrientation(LinearLayout.HORIZONTAL);
        btnRow.setGravity(compactLandscape ? Gravity.START : Gravity.CENTER);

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

        if (compactLandscape) {
            LinearLayout.LayoutParams qrLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            qrLp.rightMargin = Theme.dp(this, 18);
            card.addView(qrFrame, qrLp);
            infoCol.addView(btnRow, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            card.addView(infoCol, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        } else {
            card.addView(infoCol, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            card.addView(qrFrame, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
            LinearLayout.LayoutParams brLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            brLp.topMargin = Theme.dp(this, 14);
            card.addView(btnRow, brLp);
        }

        int cardW = compactLandscape
                ? Math.min(Theme.dp(this, 540), Math.round(getResources().getDisplayMetrics().widthPixels * 0.84f))
                : Math.min(Theme.dp(this, 380), Math.round(getResources().getDisplayMetrics().widthPixels * 0.86f));
        ScrollView qrScroll = new ScrollView(this);
        qrScroll.addView(card, new FrameLayout.LayoutParams(cardW, ViewGroup.LayoutParams.WRAP_CONTENT));
        scrim.addView(qrScroll, new FrameLayout.LayoutParams(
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
            final FrameLayout closing = activeModalOverlay;
            activeModalOverlay = null;
            Object drawerObj = closing.getTag();
            if (restoreFocus && drawerObj instanceof View) {
                View drawer = (View) drawerObj;
                int dist = drawer.getWidth() > 0 ? drawer.getWidth() : Theme.dp(this, 340);
                closing.animate().cancel();
                drawer.animate().cancel();
                closing.animate().alpha(0f).setDuration(150).setInterpolator(Theme.easeOut()).start();
                drawer.animate().translationX(dist).setDuration(170).setInterpolator(Theme.easeOut())
                        .withEndAction(() -> {
                            if (closing.getParent() == rootContainer) {
                                rootContainer.removeView(closing);
                            }
                        }).start();
            } else {
                closing.animate().cancel();
                if (closing.getParent() == rootContainer) {
                    rootContainer.removeView(closing);
                }
            }
        }
        if (osdRoot instanceof ViewGroup && qrOverlayScrim == null) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        }
        if (restoreFocus && BuildConfig.IS_TV && modalReturnFocusView != null && osdVisible) {
            modalReturnFocusView.requestFocus();
        }
        modalReturnFocusView = null;
        hideSystemBars();
        if (osdVisible) scheduleHideOsd();
    }

    /**
     * Apple HIG Right-Edge Translucent Side Inspector Sheet for Landscape Mobile/Tablet:
     * - Stays inside the immersive fullscreen window (ZERO Android status/nav bar pop-in!)
     * - Leaves >55% live video unobstructed on the left for instant visual feedback
     * - Compact 34dp header + optional pinned top controls + scrollable body
     */
    private void showMobileSideSheet(String title, String badgeText, View pinnedTop, View bodyContent) {
        handler.removeCallbacks(hideOsdTask);
        dismissTvModalPanel(false);
        if (rootContainer == null) return;
        // Apple HIG Deference: fade out transport HUD so the live video & bottom subtitle zone
        // on the left >55% of the screen are 100% unobstructed while picking tracks/sizes!
        if (osdVisible) {
            setOsdVisible(false);
        }

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0x66060910);
        scrim.setClickable(true);
        scrim.setOnClickListener(v -> dismissTvModalPanel(true));

        int screenW = getResources().getDisplayMetrics().widthPixels;
        int drawerW = Theme.isTablet(this)
                ? Theme.dp(this, 380)
                : Math.max(Theme.dp(this, 300), Math.min(Theme.dp(this, 356), Math.round(screenW * 0.44f)));

        LinearLayout drawer = new LinearLayout(this);
        drawer.setOrientation(LinearLayout.VERTICAL);
        drawer.setClickable(true);
        drawer.setBackground(Theme.leftRoundedDrawerBg(this, 0xF00E131E, 0x26FFFFFF, 20f));
        int baseL = Theme.dp(this, 14);
        int baseT = Theme.dp(this, 10);
        int baseR = Theme.dp(this, 14);
        int baseB = Theme.dp(this, 10);
        drawer.setPadding(baseL, baseT, baseR, baseB);
        ViewCompat.setOnApplyWindowInsetsListener(drawer, (v, insets) -> {
            Insets sys = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsetsCompat.Type.ime());
            v.setPadding(baseL, baseT + sys.top, baseR + sys.right, baseB + Math.max(sys.bottom, ime.bottom));
            return insets;
        });

        // Compact single-line header (40dp close target, zero redundant boilerplate subtitle)
        LinearLayout header = new LinearLayout(this);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView titleTv = Theme.makeTitle(this, title, 15.5f);
        titleTv.setSingleLine(true);
        titleTv.setEllipsize(TextUtils.TruncateAt.END);
        header.addView(titleTv);

        if (badgeText != null && !badgeText.isEmpty()) {
            TextView badge = makeBadgePill(badgeText);
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            blp.leftMargin = Theme.dp(this, 8);
            header.addView(badge, blp);
        }

        header.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1f));

        ImageView closeBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_SECONDARY, 0x18FFFFFF, "关闭");
        closeBtn.setPadding(Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10));
        closeBtn.setOnClickListener(v -> dismissTvModalPanel(true));
        header.addView(closeBtn, new LinearLayout.LayoutParams(Theme.dp(this, 40), Theme.dp(this, 40)));
        drawer.addView(header, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 40)));

        if (pinnedTop != null) {
            LinearLayout.LayoutParams pLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            pLp.topMargin = Theme.dp(this, 8);
            drawer.addView(pinnedTop, pLp);
        }

        View sep = new View(this);
        sep.setBackgroundColor(0x18FFFFFF);
        LinearLayout.LayoutParams sepLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
        sepLp.topMargin = Theme.dp(this, 9);
        sepLp.bottomMargin = Theme.dp(this, 8);
        drawer.addView(sep, sepLp);

        drawer.addView(bodyContent, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        scrim.setTag(drawer);
        scrim.addView(drawer, new FrameLayout.LayoutParams(
                drawerW, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.END));

        activeModalOverlay = scrim;
        rootContainer.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        ViewCompat.requestApplyInsets(drawer);

        // Smooth Apple ease-out slide-in from trailing edge
        scrim.setAlpha(0f);
        drawer.setTranslationX(drawerW);
        scrim.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
        drawer.animate().translationX(0f).setDuration(220).setInterpolator(Theme.easeOut()).start();
    }

    /** Renders a generic list of ModalChoices inside the Apple HIG Side Inspector Sheet using Inset Grouped rows. */
    private void showMobileListSideSheet(String title, String badgeText, List<ModalChoice> items) {
        ScrollView scroll = new ScrollView(this);
        scroll.setVerticalScrollBarEnabled(true);
        LinearLayout host = new LinearLayout(this);
        host.setOrientation(LinearLayout.VERTICAL);

        List<View> currentGroup = new ArrayList<>();
        final View[] activeRow = new View[]{null};

        Runnable flushGroup = () -> {
            if (!currentGroup.isEmpty()) {
                host.addView(buildInsetGroup(new ArrayList<>(currentGroup)));
                currentGroup.clear();
            }
        };

        for (ModalChoice item : items) {
            if (item.isSectionHeader) {
                flushGroup.run();
                host.addView(makeSideSectionLabel(item.title, host.getChildCount() > 0));
                continue;
            }
            TrackRowBinding b = buildCompactTrackRow(item.title, item.title, item.subtitle, () -> {
                dismissTvModalPanel(false);
                if (item.onSelect != null) item.onSelect.run();
            });
            if (item.selected) {
                b.row.setBackgroundColor(0x1A4A9EFF);
                b.titleTv.setTextColor(Theme.ACCENT_AMBER_SOFT);
                b.titleTv.setTypeface(Typeface.DEFAULT_BOLD);
                b.checkIv.setVisibility(View.VISIBLE);
                if (activeRow[0] == null) activeRow[0] = b.row;
            }
            currentGroup.add(b.row);
        }
        flushGroup.run();

        scroll.addView(host);
        showMobileSideSheet(title, badgeText, null, scroll);
        if (activeRow[0] != null) {
            scroll.post(() -> {
                int y = 0;
                View v = activeRow[0];
                while (v != null && v != host) {
                    y += v.getTop();
                    v = (v.getParent() instanceof View) ? (View) v.getParent() : null;
                }
                scroll.scrollTo(0, Math.max(0, y - Theme.dp(this, 44)));
            });
        }
    }

    // ---- Apple HIG Side Sheet Micro-Components ----

    private static final class SegmentedRow {
        final LinearLayout view;
        final Runnable refresh;

        SegmentedRow(LinearLayout view, Runnable refresh) {
            this.view = view;
            this.refresh = refresh;
        }
    }

    private interface IntAction {
        void accept(int index);
    }

    private interface IntSupplierCompat {
        int get();
    }

    private SegmentedRow buildSegmentedRow(String[] labels, IntSupplierCompat activeSupplier, IntAction onPick) {
        LinearLayout track = new LinearLayout(this);
        track.setOrientation(LinearLayout.HORIZONTAL);
        track.setGravity(Gravity.CENTER_VERTICAL);
        track.setBackground(Theme.roundedRect(0x14FFFFFF, 0x1AFFFFFF, 0.6f, 10f, this));
        int pad = Theme.dp(this, 3);
        track.setPadding(pad, pad, pad, pad);
        track.setLayoutParams(new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 38)));

        final List<TextView> segs = new ArrayList<>();
        Runnable refresh = () -> {
            int cur = activeSupplier.get();
            for (int i = 0; i < segs.size(); i++) {
                TextView tv = segs.get(i);
                boolean active = (i == cur);
                tv.setBackground(active
                        ? Theme.roundedRect(0x324A9EFF, 0x774A9EFF, 0.75f, 7.5f, this)
                        : null);
                tv.setTextColor(active ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_SECONDARY);
                tv.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
            }
        };

        for (int i = 0; i < labels.length; i++) {
            final int idx = i;
            TextView seg = new TextView(this);
            seg.setText(labels[i]);
            seg.setTextSize(12f);
            seg.setSingleLine(true);
            seg.setEllipsize(TextUtils.TruncateAt.END);
            seg.setGravity(Gravity.CENTER);
            seg.setIncludeFontPadding(false);
            Theme.attachPressFeedback(seg, 0.96f);
            seg.setOnClickListener(v -> {
                onPick.accept(idx);
                refresh.run();
            });
            segs.add(seg);
            track.addView(seg, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f));
        }
        refresh.run();
        return new SegmentedRow(track, refresh);
    }

    private LinearLayout makeCompactSideActionPill(Icons.Name icon, String label, Runnable onClick) {
        LinearLayout pill = new LinearLayout(this);
        pill.setOrientation(LinearLayout.HORIZONTAL);
        pill.setGravity(Gravity.CENTER);
        pill.setClickable(true);
        pill.setFocusable(true);
        pill.setBackground(Theme.roundedRect(0x14FFFFFF, 0x20FFFFFF, 0.6f, 10f, this));
        pill.setPadding(Theme.dp(this, 8), 0, Theme.dp(this, 8), 0);
        Theme.attachPressFeedback(pill, 0.96f);
        pill.setOnClickListener(v -> onClick.run());

        ImageView iv = new ImageView(this);
        iv.setImageDrawable(Icons.of(this, icon, 13.5f, Theme.ACCENT_AMBER_SOFT));
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(Theme.dp(this, 14), Theme.dp(this, 14));
        ilp.rightMargin = Theme.dp(this, 5);
        pill.addView(iv, ilp);

        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextSize(12f);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setTextColor(Theme.TEXT_PRIMARY);
        tv.setSingleLine(true);
        tv.setIncludeFontPadding(false);
        pill.addView(tv);
        return pill;
    }

    private TextView makeSideSectionLabel(String text, boolean topSpace) {
        TextView tv = Theme.makeMuted(this, text, 11.5f);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setTextColor(0xAA9BB0CC);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.topMargin = Theme.dp(this, topSpace ? 10 : 2);
        lp.bottomMargin = Theme.dp(this, 5);
        lp.leftMargin = Theme.dp(this, 2);
        tv.setLayoutParams(lp);
        return tv;
    }

    private TextView makeBadgePill(String label) {
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setTextSize(10.5f);
        tv.setTextColor(Theme.TEXT_MUTED);
        Theme.applyTabularNums(tv);
        tv.setSingleLine(true);
        tv.setIncludeFontPadding(false);
        tv.setBackground(Theme.roundedRect(0x16FFFFFF, 0, 0f, 8f, this));
        tv.setPadding(Theme.dp(this, 7), Theme.dp(this, 2.5f), Theme.dp(this, 7), Theme.dp(this, 2.5f));
        return tv;
    }

    /** Apple HIG Inset Grouped List container with crisp 0.5dp inner hairline dividers. */
    private LinearLayout buildInsetGroup(List<View> rows) {
        LinearLayout group = new LinearLayout(this);
        group.setOrientation(LinearLayout.VERTICAL);
        group.setBackground(Theme.insetGroupedBg(this));
        Theme.clipRounded(group, 12f);
        for (int i = 0; i < rows.size(); i++) {
            if (i > 0) {
                View sep = new View(this);
                sep.setBackgroundColor(0x14FFFFFF);
                LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 1);
                slp.leftMargin = Theme.dp(this, 12);
                group.addView(sep, slp);
            }
            group.addView(rows.get(i), new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }
        return group;
    }

    /** Single-line compact 42dp Apple HIG list row (title + inline muted pill + right checkmark). */
    private TrackRowBinding buildCompactTrackRow(String key, String title, String inlineBadge, Runnable onClick) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setClickable(true);
        row.setFocusable(true);
        row.setMinimumHeight(Theme.dp(this, 42));
        row.setPadding(Theme.dp(this, 12), Theme.dp(this, 8), Theme.dp(this, 11), Theme.dp(this, 8));
        Theme.attachPressFeedback(row, 0.985f);
        row.setOnClickListener(v -> onClick.run());

        TextView titleTv = new TextView(this);
        titleTv.setText(title);
        titleTv.setTextColor(Theme.TEXT_PRIMARY);
        titleTv.setTextSize(13.5f);
        titleTv.setSingleLine(true);
        titleTv.setEllipsize(TextUtils.TruncateAt.END);
        titleTv.setIncludeFontPadding(false);
        row.addView(titleTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (inlineBadge != null && !inlineBadge.isEmpty()) {
            TextView tagTv = new TextView(this);
            tagTv.setText(inlineBadge);
            tagTv.setTextSize(10.5f);
            tagTv.setTextColor(Theme.TEXT_MUTED);
            tagTv.setSingleLine(true);
            tagTv.setIncludeFontPadding(false);
            tagTv.setBackground(Theme.roundedRect(0x14FFFFFF, 0, 0f, 5f, this));
            tagTv.setPadding(Theme.dp(this, 6), Theme.dp(this, 2), Theme.dp(this, 6), Theme.dp(this, 2));
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.leftMargin = Theme.dp(this, 8);
            row.addView(tagTv, tlp);
        }

        ImageView checkIv = new ImageView(this);
        checkIv.setImageDrawable(Icons.of(this, Icons.Name.CHECK, 16f, Theme.ACCENT_AMBER));
        checkIv.setVisibility(View.INVISIBLE);
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 18), Theme.dp(this, 18));
        clp.leftMargin = Theme.dp(this, 8);
        row.addView(checkIv, clp);

        return new TrackRowBinding(key, row, titleTv, checkIv);
    }

    private LinearLayout buildDisclosureActionRow(Icons.Name icon, String title, String trailingMeta, Runnable onClick) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setClickable(true);
        row.setFocusable(true);
        row.setMinimumHeight(Theme.dp(this, 42));
        row.setPadding(Theme.dp(this, 12), Theme.dp(this, 8), Theme.dp(this, 10), Theme.dp(this, 8));
        Theme.attachPressFeedback(row, 0.985f);
        row.setOnClickListener(v -> onClick.run());

        ImageView iv = new ImageView(this);
        iv.setImageDrawable(Icons.of(this, icon, 15.5f, Theme.ACCENT_AMBER_SOFT));
        LinearLayout.LayoutParams ilp = new LinearLayout.LayoutParams(Theme.dp(this, 16), Theme.dp(this, 16));
        ilp.rightMargin = Theme.dp(this, 8);
        row.addView(iv, ilp);

        TextView titleTv = new TextView(this);
        titleTv.setText(title);
        titleTv.setTextColor(Theme.TEXT_PRIMARY);
        titleTv.setTextSize(13.5f);
        titleTv.setSingleLine(true);
        titleTv.setEllipsize(TextUtils.TruncateAt.END);
        row.addView(titleTv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (trailingMeta != null && !trailingMeta.isEmpty()) {
            TextView metaTv = Theme.makeMuted(this, trailingMeta, 11f);
            metaTv.setSingleLine(true);
            LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            mlp.leftMargin = Theme.dp(this, 6);
            row.addView(metaTv, mlp);
        }

        ImageView chev = new ImageView(this);
        chev.setImageDrawable(Icons.of(this, Icons.Name.CHEVRON_RIGHT, 14f, Theme.TEXT_MUTED));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 16), Theme.dp(this, 16));
        clp.leftMargin = Theme.dp(this, 4);
        row.addView(chev, clp);
        return row;
    }

    private LinearLayout buildChoiceRow(ModalChoice item, Runnable onClick) {
        LinearLayout row = new LinearLayout(this);
        row.setOrientation(LinearLayout.HORIZONTAL);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setFocusable(true);
        row.setClickable(true);
        row.setBackground(Theme.focusableCardBg(this, Theme.BG_ELEVATED, item.selected, 10f));
        row.setMinimumHeight(Theme.dp(this, 44));
        row.setPadding(Theme.dp(this, 13), Theme.dp(this, 8), Theme.dp(this, 13), Theme.dp(this, 8));
        row.setOnClickListener(v -> onClick.run());

        TextView t = new TextView(this);
        t.setText(item.title);
        t.setTextColor(item.selected ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
        t.setTextSize(BuildConfig.IS_TV ? 14.5f : 13.5f);
        t.setTypeface(item.selected ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
        t.setSingleLine(true);
        t.setEllipsize(TextUtils.TruncateAt.END);
        row.addView(t, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        if (item.subtitle != null && !item.subtitle.isEmpty()) {
            TextView s = Theme.makeMuted(this, item.subtitle, 11.5f);
            s.setSingleLine(true);
            s.setEllipsize(TextUtils.TruncateAt.END);
            s.setMaxWidth(Theme.dp(this, 230));
            LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            slp.leftMargin = Theme.dp(this, 10);
            row.addView(s, slp);
        }

        if (item.selected) {
            ImageView check = new ImageView(this);
            check.setImageDrawable(Icons.of(this, Icons.Name.CHECK, 17f, Theme.ACCENT_AMBER));
            LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, 18), Theme.dp(this, 18));
            clp.leftMargin = Theme.dp(this, 8);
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
        if (speedBtn != null) {
            speedBtn.setText(String.format(Locale.US, "%.2gx", currentSpeed));
            Theme.styleChip(this, speedBtn, Math.abs(currentSpeed - 1.0f) > 0.05f);
        }
        applyActiveSpeed(currentSpeed);
        showCenterBanner(String.format(Locale.US, "倍速 %.2gx", currentSpeed));
        hideCenterBannerDelayed();
        scheduleHideOsd();
    }

    private void cycleScaling() {
        scalingModeIdx = (scalingModeIdx + 1) % 3;
        if (scaleBtn != null) {
            scaleBtn.setText(ExoPlayerHolder.scalingLabel(scalingModeIdx));
        }
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        if (systemPlayer != null && hasPreparedCurrent) {
            fitSystemVideoScaling(systemPlayer.getVideoWidth(), systemPlayer.getVideoHeight());
        }
        showCenterBanner("画面比例：" + ExoPlayerHolder.scalingLabel(scalingModeIdx));
        hideCenterBannerDelayed();
        scheduleHideOsd();
    }

    private float readCurrentBrightnessFraction() {
        WindowManager.LayoutParams lp = getWindow().getAttributes();
        if (lp.screenBrightness >= 0f) return Math.max(0.05f, Math.min(1f, lp.screenBrightness));
        try {
            int sys = Settings.System.getInt(getContentResolver(), Settings.System.SCREEN_BRIGHTNESS, 128);
            return Math.max(0.05f, Math.min(1f, sys / 255f));
        } catch (Throwable ignored) {
            return 0.5f;
        }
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
                gestureStartBright = readCurrentBrightnessFraction();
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
                handler.removeCallbacks(hold2xTask);
                if (gestureMode == 1 && hasActivePlayer()) {
                    seekActiveTo(gestureSeekTarget);
                } else if (gestureMode == 4 && hasActivePlayer()) {
                    applyActiveSpeed(currentSpeed);
                } else if (gestureMode == 0) {
                    long now = System.currentTimeMillis();
                    if (now - lastTapUpAt < 250L) {
                        handler.removeCallbacks(pendingSingleTapTask);
                        lastTapUpAt = 0L;
                        togglePlayPause();
                    } else {
                        lastTapUpAt = now;
                        handler.removeCallbacks(pendingSingleTapTask);
                        handler.postDelayed(pendingSingleTapTask, 260L);
                    }
                }
                gestureMode = 0;
                hideCenterBannerDelayed();
                return true;

            case MotionEvent.ACTION_CANCEL:
                handler.removeCallbacks(hold2xTask);
                if (gestureMode == 4 && hasActivePlayer()) {
                    applyActiveSpeed(currentSpeed);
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
                finishWithOptionalHandoff();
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
    public void onConfigurationChanged(@NonNull Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        if (bottomBarRef != null) {
            int maxDockPx = Theme.dp(this, BuildConfig.IS_TV ? 860 : 780);
            int screenW = getResources().getDisplayMetrics().widthPixels;
            int dockW = screenW > maxDockPx + Theme.dp(this, 48)
                    ? maxDockPx
                    : ViewGroup.LayoutParams.MATCH_PARENT;
            ViewGroup.LayoutParams lp = bottomBarRef.getLayoutParams();
            if (lp != null && lp.width != dockW) {
                lp.width = dockW;
                bottomBarRef.setLayoutParams(lp);
            }
        }
        hideSystemBars();
    }

    @Override
    protected void onResume() {
        super.onResume();
        inForeground = true;
        hideSystemBars();
        if (pausedByLifecycle && hasActivePlayer()) {
            pausedByLifecycle = false;
            try {
                if (player != null) player.play();
                else if (systemPlayer != null && hasPreparedCurrent) systemPlayer.start();
            } catch (Throwable ignored) {
            }
        }
        if (playPauseBtn != null) {
            playPauseBtn.setText(isActivePlaying() ? "暂停" : "播放");
        }
    }

    private void enterPipNow() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return;
        try {
            dismissTvModalPanel(false);
            setOsdVisible(false);
            PictureInPictureParams params = new PictureInPictureParams.Builder()
                    .setAspectRatio(new Rational(16, 9))
                    .build();
            enterPictureInPictureMode(params);
        } catch (Throwable ignored) {
        }
    }

    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        if (!BuildConfig.IS_TV && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && isActivePlaying()) {
            enterPipNow();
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
        Theme.hideImmersiveBars(this);
    }

    /**
     * Exits fullscreen smoothly: when returning to {@code DetailActivity} with an active healthy
     * Media3 player, detaches only the surface and hands the live {@link ExoPlayer} straight back
     * so inline preview resumes in 0ms without re-resolving or reloading the stream!
     */
    private void finishWithOptionalHandoff() {
        flushOrCancelTvSeek(false);
        if (returnToDetailAllowed
                && playerEngine == ExoPlayerHolder.ENGINE_EXO
                && player != null
                && player.getPlayerError() == null
                && !currentResolvedUrl.isEmpty()
                && ActivePlaybackSession.get().isOwnedBy(playerOwnerToken)) {
            long pos = Math.max(0L, player.getCurrentPosition());
            long dur = ExoPlayerHolder.safeDuration(player);
            if (hasPreparedCurrent && pos > 0L) {
                saveWatchHistory(pos, dur);
            }
            String playFlag = (detail != null && lineIndex >= 0 && lineIndex < detail.playLines.size())
                    ? detail.playLines.get(lineIndex).flag : "";
            ActivePlaybackSession.get().syncMetadata(
                    playerOwnerToken,
                    playFlag,
                    lineIndex,
                    episodeIndex,
                    currentResolvedUrl,
                    currentHeaders,
                    forceLocalProxy,
                    decoderMode,
                    currentVariants,
                    currentSubtitles,
                    activeExternalSubIdx,
                    userDisabledSubtitles,
                    hasPreparedCurrent);
            handler.removeCallbacks(tickTask);
            handler.removeCallbacks(showLoadingSpinnerTask);
            cancelExternalSubtitleLoad();
            if (activePlayerListener != null) {
                try {
                    player.removeListener(activePlayerListener);
                } catch (Throwable ignored) {
                }
                activePlayerListener = null;
            }
            // Reset playback speed to 1.0x when returning to inline preview
            try {
                player.setPlaybackParameters(PlaybackParameters.DEFAULT);
            } catch (Throwable ignored) {
            }
            if (playerView != null) {
                playerView.setPlayer(null);
            }
            if (ActivePlaybackSession.get().beginHandoff(playerOwnerToken, ActivePlaybackSession.HANDOFF_TO_DETAIL)) {
                handedOffBackToDetail = true;
                player = null;
                finish();
                return;
            }
        }
        finish();
    }

    private void releasePlayer() {
        handler.removeCallbacks(tickTask);
        handler.removeCallbacks(showLoadingSpinnerTask);
        flushOrCancelTvSeek(false);
        clearExternalSubtitle(false);
        pendingSystemUrl = "";
        if (player != null) {
            try {
                long pos = Math.max(0L, player.getCurrentPosition());
                long dur = ExoPlayerHolder.safeDuration(player);
                if (hasPreparedCurrent && pos > 0L) {
                    saveWatchHistory(pos, dur);
                }
                if (activePlayerListener != null) {
                    player.removeListener(activePlayerListener);
                    activePlayerListener = null;
                }
                if (playerView != null) {
                    playerView.setPlayer(null);
                }
            } catch (Throwable ignored) {
            }
            if (ActivePlaybackSession.get().isOwnedBy(playerOwnerToken)) {
                ActivePlaybackSession.get().forceReleaseIfOwned(playerOwnerToken);
            } else if (!ActivePlaybackSession.get().isCurrentPlayer(player)) {
                try {
                    player.release();
                } catch (Throwable ignored) {
                }
            }
            player = null;
        } else if (!handedOffBackToDetail) {
            ActivePlaybackSession.get().releaseIfOwned(playerOwnerToken);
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
        inForeground = false;
        if (handedOffBackToDetail || ActivePlaybackSession.get().isHandingOffFrom(playerOwnerToken)) {
            return;
        }
        boolean inPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        boolean wantsPlayback = isActivePlaying()
                || (player != null && player.getPlayWhenReady())
                || (systemPlayer != null && !hasPreparedCurrent);
        if (!inPip && wantsPlayback) {
            pausedByLifecycle = true;
            try {
                if (player != null) player.pause();
                else if (systemPlayer != null && hasPreparedCurrent) systemPlayer.pause();
            } catch (Throwable ignored) {
            }
            if (playPauseBtn != null) playPauseBtn.setText("播放");
            saveWatchHistory(getActivePositionMs(), getActiveDurationMs());
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        boolean inPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        if (!inPip && !handedOffBackToDetail) {
            ActivePlaybackSession.get().pauseIfStillOwnedOnStop(playerOwnerToken);
        }
    }

    @Override
    protected void onDestroy() {
        cancelActivePlayResolve();
        cancelExternalSubtitleLoad();
        handler.removeCallbacksAndMessages(null);
        if (!handedOffBackToDetail) {
            releasePlayer();
        }
        super.onDestroy();
    }
}
