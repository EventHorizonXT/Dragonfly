package dev.dragonfly.android.player;

import android.app.PictureInPictureParams;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Typeface;
import android.media.AudioManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.util.Rational;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.Button;
import android.widget.FrameLayout;
import android.widget.HorizontalScrollView;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.SeekBar;
import android.widget.TextView;
import android.widget.Toast;

import androidx.annotation.NonNull;
import androidx.annotation.OptIn;
import androidx.appcompat.app.AppCompatActivity;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;

import org.json.JSONObject;

import java.util.HashMap;
import java.util.Locale;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.ui.Icons;
import dev.dragonfly.android.ui.Theme;

/**
 * Fullscreen OLED Cinema Media3 ExoPlayer Activity:
 * - Edge-to-Edge display-cutout safe OSD with smooth eased top/bottom vertical scrims (zero harsh bars)
 * - Horizontal-scrollable action bar so controls NEVER clip on narrow phones
 * - Tabular numerals (`tnum`) on seek timestamps so timers never jitter
 * - Smooth 180ms ease-out OSD fade + Dark OLED dialogs for episode/line switching
 * - Mobile gestures (brightness, volume, seek, hold 2.0x) & TV D-Pad controls
 */
@OptIn(markerClass = UnstableApi.class)
public class PlayerActivity extends AppCompatActivity {
    public static final String EXTRA_DETAIL = "extra_detail";
    public static final String EXTRA_LINE_INDEX = "extra_line_index";
    public static final String EXTRA_EPISODE_INDEX = "extra_episode_index";
    public static final String EXTRA_START_POS = "extra_start_pos";
    public static final String EXTRA_PRE_URL = "extra_pre_url";
    public static final String EXTRA_PRE_HEADERS = "extra_pre_headers";

    private Models.VodDetailItem detail;
    private int lineIndex = 0;
    private int episodeIndex = 0;
    private long pendingResumeMs = 0L;
    private String currentResolvedUrl = "";
    private HashMap<String, String> currentHeaders = new HashMap<>();
    private boolean forceLocalProxy = false;
    private int decoderMode = ExoPlayerHolder.DECODER_AUTO;
    private boolean autoSwitchedFfmpeg = false;
    private int scalingModeIdx = 0;
    private float currentSpeed = 1.0f;

    private ExoPlayer player;
    private PlayerView playerView;
    private View osdRoot;
    private TextView titleView;
    private TextView subtitleView;
    private TextView statusCenterView;
    private ProgressBar loadingSpinner;
    private SeekBar seekBar;
    private TextView timePosView;
    private TextView timeDurView;
    private Button playPauseBtn;
    private Button speedBtn;
    private Button scaleBtn;
    private Button decoderBtn;
    private Button proxyBtn;
    private Button qualityBtn;
    private Button lockBtn;
    private ImageView unlockFloatingBtn;

    private final Handler handler = new Handler(Looper.getMainLooper());
    private boolean osdVisible = true;
    private boolean screenLocked = false;
    private boolean userSeeking = false;
    private long lastHistorySaveAt = 0L;
    private long lastBackPressAt = 0L;
    private long lastTapUpAt = 0L;
    private long playReqSeq = 0L;
    private WebViewSniffer.CancelHandle activePlayCancel;
    private java.util.List<Models.QualityVariant> currentVariants = new java.util.ArrayList<>();
    private java.util.List<Models.SubtitleItem> currentSubtitles = new java.util.ArrayList<>();
    private final Runnable hideCenterBannerTask = this::hideCenterBanner;

    // Touch gesture tracking (Mobile)
    private float touchStartX, touchStartY;
    private int gestureMode = 0; // 0=none, 1=seek, 2=brightness, 3=volume, 4=hold2x
    private long gestureStartPos = 0L;
    private long gestureSeekTarget = 0L;
    private float gestureStartBright = 0.5f;
    private int gestureStartVol = 0;
    private int maxAudioVol = 15;
    private AudioManager audioManager;

    private final Runnable hideOsdTask = () -> setOsdVisible(false);
    private final Runnable hold2xTask = () -> {
        if (gestureMode == 0 && player != null && player.isPlaying()) {
            gestureMode = 4;
            player.setPlaybackParameters(new PlaybackParameters(2.0f));
            showCenterBanner("2.0x 倍速播放中");
        }
    };
    private final Runnable tickTask = new Runnable() {
        @Override
        public void run() {
            if (player != null) {
                long pos = Math.max(0L, player.getCurrentPosition());
                long dur = ExoPlayerHolder.safeDuration(player);
                if (!userSeeking) {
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

    public static void launch(Context ctx, Models.VodDetailItem detail, int lineIdx, int epIdx, long startPosMs, String preUrl, HashMap<String, String> preHeaders) {
        Intent it = new Intent(ctx, PlayerActivity.class);
        it.putExtra(EXTRA_DETAIL, detail);
        it.putExtra(EXTRA_LINE_INDEX, lineIdx);
        it.putExtra(EXTRA_EPISODE_INDEX, epIdx);
        it.putExtra(EXTRA_START_POS, startPosMs);
        if (preUrl != null) it.putExtra(EXTRA_PRE_URL, preUrl);
        if (preHeaders != null) it.putExtra(EXTRA_PRE_HEADERS, preHeaders);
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

        if (detail == null || detail.playLines.isEmpty()) {
            Toast.makeText(this, "当前影片暂无可播放剧集", Toast.LENGTH_SHORT).show();
            finish();
            return;
        }
        if (lineIndex >= detail.playLines.size()) lineIndex = 0;
        if (episodeIndex >= detail.playLines.get(lineIndex).episodes.size()) episodeIndex = 0;

        buildUi();

        if (preUrl != null && !preUrl.trim().isEmpty()) {
            currentResolvedUrl = preUrl.trim();
            currentHeaders = preHeaders != null ? preHeaders : new HashMap<>();
            startExoPlayback(currentResolvedUrl, currentHeaders, pendingResumeMs);
        } else {
            resolveAndPlayCurrent(pendingResumeMs);
        }
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xFF000000);

        playerView = new PlayerView(this);
        playerView.setUseController(false);
        playerView.setKeepScreenOn(true);
        playerView.setBackgroundColor(0xFF000000);
        root.addView(playerView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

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

        // Full OSD overlay with smooth eased vertical scrims
        LinearLayout osd = new LinearLayout(this);
        osd.setOrientation(LinearLayout.VERTICAL);
        osdRoot = osd;

        // Top Bar (Apple TV floating translucent pills — leaves middle top open!)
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

        LinearLayout extPill = Theme.makeIconPill(this, Icons.Name.EXTERNAL, "外部播放", null, false);
        extPill.setBackground(Theme.roundedRect(0x620C101A, 0x36FFFFFF, 0.75f, 20f, this));
        extPill.setOnClickListener(v -> ExoPlayerHolder.openExternalPlayer(this, currentResolvedUrl, detail.title));
        topBar.addView(extPill);

        osd.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        View midSpacer = new View(this);
        midSpacer.setClickable(false);
        osd.addView(midSpacer, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // Bottom Floating Apple TV Translucent Liquid Glass Capsule Dock (maximizes video viewport!)
        FrameLayout bottomHost = new FrameLayout(this);
        Theme.applyBottomInsetPadding(bottomHost, 16, 4, 16, 12, false);

        LinearLayout bottomBar = new LinearLayout(this);
        bottomBar.setOrientation(LinearLayout.VERTICAL);
        bottomBar.setBackground(Theme.roundedRect(0x660C101A, 0x38FFFFFF, 0.85f, 24f, this));
        bottomBar.setPadding(Theme.dp(this, 14), Theme.dp(this, 8), Theme.dp(this, 14), Theme.dp(this, 8));

        // Timeline row with tabular numerals (zero jitter!)
        LinearLayout timeRow = new LinearLayout(this);
        timeRow.setOrientation(LinearLayout.HORIZONTAL);
        timeRow.setGravity(Gravity.CENTER_VERTICAL);
        timePosView = Theme.makeTitle(this, "00:00", 12.5f);
        timePosView.setTextColor(Theme.ACCENT_AMBER);
        Theme.applyTabularNums(timePosView);
        seekBar = new SeekBar(this);
        seekBar.setMax(1000);
        seekBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar sb, int progress, boolean fromUser) {
                if (fromUser && player != null) {
                    long dur = ExoPlayerHolder.safeDuration(player);
                    if (dur > 0) {
                        timePosView.setText(Models.formatDuration((dur * progress) / 1000L));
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
                if (player != null) {
                    long dur = ExoPlayerHolder.safeDuration(player);
                    if (dur > 0) {
                        player.seekTo((dur * sb.getProgress()) / 1000L);
                    }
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

        // Scrollable action buttons row (never clips on narrow screens!)
        HorizontalScrollView actScroll = new HorizontalScrollView(this);
        actScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        actions.setGravity(Gravity.CENTER_VERTICAL);

        playPauseBtn = Theme.makePrimaryButton(this, "暂停");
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
        epBtn.setOnClickListener(v -> showEpisodePicker());
        addActionBtn(actions, epBtn);

        Button lineBtn = Theme.makeChipButton(this, "换线路", false);
        lineBtn.setOnClickListener(v -> showLinePicker());
        addActionBtn(actions, lineBtn);

        speedBtn = Theme.makeChipButton(this, "1.0x", false);
        Theme.applyTabularNums(speedBtn);
        speedBtn.setOnClickListener(v -> cycleSpeed());
        addActionBtn(actions, speedBtn);

        scaleBtn = Theme.makeChipButton(this, "适应", false);
        scaleBtn.setOnClickListener(v -> cycleScaling());
        addActionBtn(actions, scaleBtn);

        decoderBtn = Theme.makeChipButton(this, ExoPlayerHolder.decoderLabel(decoderMode), false);
        decoderBtn.setOnClickListener(v -> toggleDecoderMode());
        addActionBtn(actions, decoderBtn);

        proxyBtn = Theme.makeChipButton(this, "直连", false);
        proxyBtn.setOnClickListener(v -> toggleProxyMode());
        addActionBtn(actions, proxyBtn);

        qualityBtn = Theme.makeChipButton(this, "画质", false);
        qualityBtn.setVisibility(View.GONE);
        qualityBtn.setOnClickListener(v -> showQualityPicker());
        addActionBtn(actions, qualityBtn);

        if (!BuildConfig.IS_TV) {
            lockBtn = Theme.makeChipButton(this, "锁屏", false);
            lockBtn.setOnClickListener(v -> setScreenLocked(true));
            addActionBtn(actions, lockBtn);
        }

        actScroll.addView(actions);
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        alp.topMargin = Theme.dp(this, 6);
        bottomBar.addView(actScroll, alp);

        int maxDockPx = Theme.dp(this, 760);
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
        if (BuildConfig.IS_TV && playPauseBtn != null) {
            playPauseBtn.requestFocus();
        }
        scheduleHideOsd();
    }

    private void addActionBtn(LinearLayout row, View btn) {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 8);
        row.addView(btn, lp);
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
                currentVariants = data.variants != null ? data.variants : new java.util.ArrayList<>();
                currentSubtitles = data.subtitles != null ? data.subtitles : new java.util.ArrayList<>();
                if (qualityBtn != null) {
                    qualityBtn.setVisibility(currentVariants.size() > 1 ? View.VISIBLE : View.GONE);
                    if (!currentVariants.isEmpty()) qualityBtn.setText(currentVariants.get(0).label);
                }
                startExoPlayback(currentResolvedUrl, currentHeaders, resumePosMs);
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

    private void showQualityPicker() {
        if (currentVariants.size() <= 1) return;
        String[] labels = new String[currentVariants.size()];
        for (int i = 0; i < currentVariants.size(); i++) {
            Models.QualityVariant q = currentVariants.get(i);
            labels[i] = (q.url.equals(currentResolvedUrl) ? "● " : "   ") + q.label;
        }
        Theme.makeDarkAlert(this)
                .setTitle("切换清晰度")
                .setItems(labels, (d, which) -> {
                    Models.QualityVariant chosen = currentVariants.get(which);
                    long curPos = player != null ? Math.max(0L, player.getCurrentPosition()) : 0L;
                    currentResolvedUrl = chosen.url;
                    if (qualityBtn != null) qualityBtn.setText(chosen.label);
                    startExoPlayback(currentResolvedUrl, currentHeaders, curPos);
                    hideSystemBars();
                })
                .setOnDismissListener(d -> hideSystemBars())
                .show();
    }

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

    private boolean hasPreparedCurrent = false;

    private void startExoPlayback(String url, HashMap<String, String> headers, long resumeMs) {
        releasePlayer();
        hasPreparedCurrent = false;
        loadingSpinner.setVisibility(View.VISIBLE);
        player = ExoPlayerHolder.create(this, headers, decoderMode);
        playerView.setPlayer(player);
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        player.setPlaybackParameters(new PlaybackParameters(currentSpeed));

        player.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int playbackState) {
                if (playbackState == Player.STATE_READY) {
                    hasPreparedCurrent = true;
                    loadingSpinner.setVisibility(View.GONE);
                    hideCenterBanner();
                    playPauseBtn.setText(player.isPlaying() ? "暂停" : "播放");
                } else if (playbackState == Player.STATE_BUFFERING) {
                    loadingSpinner.setVisibility(View.VISIBLE);
                } else if (playbackState == Player.STATE_ENDED) {
                    if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                        stepEpisode(1);
                    }
                }
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                playPauseBtn.setText(isPlaying ? "暂停" : "播放");
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                loadingSpinner.setVisibility(View.GONE);
                long retryPos = hasPreparedCurrent && player != null ? Math.max(0L, player.getCurrentPosition()) : resumeMs;

                // Tier 1: Hardware decoder / audio / container issue -> automatic FFmpeg software fallback!
                if (decoderMode == ExoPlayerHolder.DECODER_AUTO && !autoSwitchedFfmpeg && ExoPlayerHolder.isDecoderError(error)) {
                    decoderMode = ExoPlayerHolder.DECODER_FFMPEG_PREFER;
                    autoSwitchedFfmpeg = true;
                    updateDecoderBtnVisual();
                    showCenterBanner("硬解异常，已自动切换 FFmpeg 软解重试...");
                    handler.post(() -> {
                        if (!isFinishing()) startExoPlayback(url, headers, retryPos);
                    });
                    return;
                }
                // Tier 2: Direct network/CDN issue -> automatic local media proxy retry!
                if (!forceLocalProxy && !url.startsWith("http://127.0.0.1") && !url.startsWith("proxy://")) {
                    forceLocalProxy = true;
                    proxyBtn.setText("代理去壳");
                    Theme.styleChip(PlayerActivity.this, proxyBtn, true);
                    showCenterBanner("直连异常，自动切换本地代理重试...");
                    handler.post(() -> {
                        if (!isFinishing()) startExoPlayback(url, headers, retryPos);
                    });
                    return;
                }
                // Tier 3: Last-chance FFmpeg software fallback if not yet attempted
                if (decoderMode == ExoPlayerHolder.DECODER_AUTO && !autoSwitchedFfmpeg) {
                    decoderMode = ExoPlayerHolder.DECODER_FFMPEG_PREFER;
                    autoSwitchedFfmpeg = true;
                    updateDecoderBtnVisual();
                    showCenterBanner("尝试切换 FFmpeg 软解兜底...");
                    handler.post(() -> {
                        if (!isFinishing()) startExoPlayback(url, headers, retryPos);
                    });
                    return;
                }
                showCenterBanner("播放失败(" + error.errorCode + ")，请切换线路或使用右上角外部播放");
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

    private void togglePlayPause() {
        if (player == null) return;
        if (player.isPlaying()) {
            player.pause();
            showCenterBanner("已暂停");
            saveWatchHistory(Math.max(0L, player.getCurrentPosition()), ExoPlayerHolder.safeDuration(player));
        } else {
            player.play();
            hideCenterBanner();
        }
        scheduleHideOsd();
    }

    private void resetPerStreamFallbackFlags() {
        forceLocalProxy = false;
        autoSwitchedFfmpeg = false;
        decoderMode = ExoPlayerHolder.DECODER_AUTO;
        if (proxyBtn != null) {
            proxyBtn.setText("直连");
            Theme.styleChip(this, proxyBtn, false);
        }
        updateDecoderBtnVisual();
    }

    private void updateDecoderBtnVisual() {
        if (decoderBtn != null) {
            boolean sw = decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER;
            decoderBtn.setText(ExoPlayerHolder.decoderLabel(decoderMode));
            Theme.styleChip(this, decoderBtn, sw);
        }
    }

    private void toggleDecoderMode() {
        decoderMode = (decoderMode == ExoPlayerHolder.DECODER_AUTO)
                ? ExoPlayerHolder.DECODER_FFMPEG_PREFER
                : ExoPlayerHolder.DECODER_AUTO;
        autoSwitchedFfmpeg = (decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER);
        updateDecoderBtnVisual();
        showCenterBanner("解码引擎：" + ExoPlayerHolder.decoderLabel(decoderMode));
        long cur = player != null ? Math.max(0L, player.getCurrentPosition()) : 0L;
        if (!currentResolvedUrl.isEmpty()) {
            startExoPlayback(currentResolvedUrl, currentHeaders, cur);
        }
    }

    private void stepEpisode(int delta) {
        Models.PlayLine line = detail.playLines.get(lineIndex);
        int next = episodeIndex + delta;
        if (next < 0 || next >= line.episodes.size()) {
            Toast.makeText(this, delta > 0 ? "已是最后一集" : "已是第一集", Toast.LENGTH_SHORT).show();
            return;
        }
        episodeIndex = next;
        resetPerStreamFallbackFlags();
        resolveAndPlayCurrent(0L);
    }

    private void showEpisodePicker() {
        Models.PlayLine line = detail.playLines.get(lineIndex);
        String[] names = new String[line.episodes.size()];
        for (int i = 0; i < line.episodes.size(); i++) {
            names[i] = (i == episodeIndex ? "● " : "   ") + line.episodes.get(i).name;
        }
        Theme.makeDarkAlert(this)
                .setTitle("选择剧集（" + line.flag + "）")
                .setItems(names, (d, which) -> {
                    episodeIndex = which;
                    resetPerStreamFallbackFlags();
                    resolveAndPlayCurrent(0L);
                })
                .show();
    }

    private void showLinePicker() {
        String[] names = new String[detail.playLines.size()];
        for (int i = 0; i < detail.playLines.size(); i++) {
            Models.PlayLine l = detail.playLines.get(i);
            names[i] = (i == lineIndex ? "● " : "   ") + l.flag + "（" + l.episodes.size() + "集）";
        }
        Theme.makeDarkAlert(this)
                .setTitle("切换播放线路（自动续播）")
                .setItems(names, (d, which) -> {
                    long curPos = player != null ? Math.max(0L, player.getCurrentPosition()) : 0L;
                    lineIndex = which;
                    Models.PlayLine nextLine = detail.playLines.get(lineIndex);
                    if (episodeIndex >= nextLine.episodes.size()) episodeIndex = 0;
                    resetPerStreamFallbackFlags();
                    resolveAndPlayCurrent(curPos);
                })
                .show();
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
        if (player != null) player.setPlaybackParameters(new PlaybackParameters(currentSpeed));
        showCenterBanner(String.format(Locale.US, "倍速 %.2gx", currentSpeed));
        scheduleHideOsd();
    }

    private void cycleScaling() {
        scalingModeIdx = (scalingModeIdx + 1) % 3;
        scaleBtn.setText(ExoPlayerHolder.scalingLabel(scalingModeIdx));
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        showCenterBanner("画面比例：" + ExoPlayerHolder.scalingLabel(scalingModeIdx));
        scheduleHideOsd();
    }

    private void toggleProxyMode() {
        forceLocalProxy = !forceLocalProxy;
        proxyBtn.setText(forceLocalProxy ? "代理去壳" : "直连");
        Theme.styleChip(this, proxyBtn, forceLocalProxy);
        long cur = player != null ? Math.max(0L, player.getCurrentPosition()) : 0L;
        if (!currentResolvedUrl.isEmpty()) {
            startExoPlayback(currentResolvedUrl, currentHeaders, cur);
        }
    }

    private boolean handleStageTouch(View v, MotionEvent ev) {
        if (BuildConfig.IS_TV) return false;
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
                gestureStartPos = player != null ? Math.max(0L, player.getCurrentPosition()) : 0L;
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
                if (gestureMode == 1 && player != null) {
                    long dur = ExoPlayerHolder.safeDuration(player);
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
                if (gestureMode == 1 && player != null) {
                    player.seekTo(gestureSeekTarget);
                } else if (gestureMode == 4 && player != null) {
                    player.setPlaybackParameters(new PlaybackParameters(currentSpeed));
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
        if (event.getAction() == KeyEvent.ACTION_DOWN && osdVisible) {
            scheduleHideOsd();
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (keyCode == KeyEvent.KEYCODE_DPAD_CENTER || keyCode == KeyEvent.KEYCODE_ENTER || keyCode == KeyEvent.KEYCODE_SPACE) {
            if (!osdVisible) {
                togglePlayPause();
                return true;
            }
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_LEFT && !osdVisible && player != null) {
            long target = Math.max(0L, player.getCurrentPosition() - 15_000L);
            player.seekTo(target);
            showCenterBanner("快退 -15s · " + Models.formatDuration(target));
            hideCenterBannerDelayed();
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_RIGHT && !osdVisible && player != null) {
            long dur = ExoPlayerHolder.safeDuration(player);
            long target = player.getCurrentPosition() + 30_000L;
            if (dur > 0) target = Math.min(dur, target);
            player.seekTo(target);
            showCenterBanner("快进 +30s · " + Models.formatDuration(target));
            hideCenterBannerDelayed();
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_DPAD_DOWN && !osdVisible) {
            setOsdVisible(true);
            playPauseBtn.requestFocus();
            return true;
        } else if (keyCode == KeyEvent.KEYCODE_MENU) {
            showEpisodePicker();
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

    private void setOsdVisible(boolean visible) {
        osdVisible = visible;
        osdRoot.animate().cancel();
        if (visible) {
            osdRoot.setVisibility(View.VISIBLE);
            osdRoot.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
            if (BuildConfig.IS_TV && playPauseBtn != null) {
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
        handler.postDelayed(hideOsdTask, 5000L);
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
        handler.postDelayed(hideCenterBannerTask, 1200L);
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
        if (!BuildConfig.IS_TV && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && player != null && player.isPlaying()) {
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
            setOsdVisible(false);
            if (unlockFloatingBtn != null) unlockFloatingBtn.setVisibility(View.GONE);
        }
    }

    private void saveWatchHistory(long posMs, long durMs) {
        if (detail == null || detail.playLines.isEmpty()) return;
        Models.PlayLine line = detail.playLines.get(lineIndex);
        Models.EpisodeItem ep = line.episodes.get(episodeIndex);
        try {
            JSONObject obj = new JSONObject();
            obj.put("id", detail.siteKey + "::" + detail.vodId);
            obj.put("site_key", detail.siteKey);
            obj.put("vod_id", detail.vodId);
            obj.put("title", detail.title);
            obj.put("poster", detail.poster);
            obj.put("play_flag", line.flag);
            obj.put("episode_index", episodeIndex);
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
            hasPreparedCurrent = false;
        }
    }

    @Override
    protected void onPause() {
        super.onPause();
        boolean inPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        if (!inPip && player != null && player.isPlaying()) {
            player.pause();
            saveWatchHistory(Math.max(0L, player.getCurrentPosition()), ExoPlayerHolder.safeDuration(player));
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
