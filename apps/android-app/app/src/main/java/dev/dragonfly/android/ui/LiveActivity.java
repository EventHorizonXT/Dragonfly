package dev.dragonfly.android.ui;

import android.app.PendingIntent;
import android.app.PictureInPictureParams;
import android.app.RemoteAction;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;
import android.media.AudioManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.util.Rational;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.Surface;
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
import androidx.core.content.ContextCompat;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.VideoSize;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;
import androidx.lifecycle.Lifecycle;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.player.ExoPlayerHolder;
import dev.dragonfly.android.player.ActivePlaybackSession;
import dev.dragonfly.android.player.PlaybackFocus;
import dev.dragonfly.android.player.PlaybackBackgroundService;
import dev.dragonfly.android.player.PlaybackUiPolicy;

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
    private static final String ACTION_LIVE_PIP_CONTROL = "dev.dragonfly.android.LIVE_PIP_CONTROL";
    private static final String EXTRA_LIVE_PIP_CMD = "cmd";
    private static final int LIVE_PIP_CMD_TOGGLE = 1;
    private static final int LIVE_PIP_CMD_PREV = 2;
    private static final int LIVE_PIP_CMD_NEXT = 3;
    // H16: Only the latest active LiveActivity instance may prepare a player or deliver live source loads.
    private static final AtomicReference<LiveActivity> ACTIVE_LIVE_INSTANCE = new AtomicReference<>(null);
    private final AtomicBoolean liveActivityActive = new AtomicBoolean(true);
    private long liveLoadSeq = 0L;
    private WebViewSniffer.CancelHandle activeLiveLoadCancel;

    private FrameLayout rootContainer;
    private ExoPlayer player;
    private PlayerView playerView;
    private ProgressBar loadingSpinner;
    private boolean autoPipEnabled = true;
    private boolean backgroundPlaybackEnabled = false;
    private int leaveBehavior = ExoPlayerHolder.LEAVE_AUTO_PIP;
    private boolean liveAutoPlay = true;
    private boolean hasStartedPlayback = false;
    private boolean reverseLandscape = false;
    private LinearLayout standbyPlayOverlay;
    private TextView standbyTitleTv;
    private ImageView flipRotBtn;
    private boolean wasInPipMode = false;
    private boolean pipTransitionRequested = false;
    private int liveVideoW = 16;
    private int liveVideoH = 9;
    private boolean pipReceiverRegistered = false;
    private final BroadcastReceiver livePipReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent == null) return;
            boolean serviceAction = PlaybackBackgroundService.ACTION_CONTROL.equals(intent.getAction());
            if (!serviceAction && !ACTION_LIVE_PIP_CONTROL.equals(intent.getAction())) return;
            if (serviceAction && !intent.getBooleanExtra(PlaybackBackgroundService.EXTRA_IS_LIVE, false)) return;
            if (serviceAction && !PlaybackBackgroundService.accepts(intent, true)) return;
            if (serviceAction && intent.getIntExtra(PlaybackBackgroundService.EXTRA_COMMAND, 0)
                    == PlaybackBackgroundService.COMMAND_FAILED) {
                onServiceFailed();
                return;
            }
            int cmd = serviceAction
                    ? intent.getIntExtra(PlaybackBackgroundService.EXTRA_COMMAND, 0)
                    : intent.getIntExtra(EXTRA_LIVE_PIP_CMD, 0);
            if ((serviceAction && cmd == PlaybackBackgroundService.COMMAND_TOGGLE)
                    || (player != null && !serviceAction && cmd == LIVE_PIP_CMD_TOGGLE)) {
                toggleOutput();
                syncHudPlayState();
                updateLivePipParams();
            } else if ((!serviceAction && cmd == LIVE_PIP_CMD_PREV)) {
                stepChannel(-1);
            } else if (serviceAction && cmd == PlaybackBackgroundService.COMMAND_NEXT) {
                stepChannel(1);
            } else if (!serviceAction && cmd == LIVE_PIP_CMD_NEXT) {
                stepChannel(1);
            } else if (serviceAction && cmd == PlaybackBackgroundService.COMMAND_STOP) {
                stopFromBackgroundNotification();
            }
        }
    };

    // Floating playback HUD (Mobile/Tablet touch controls)
    private FrameLayout liveHud;
    private ImageView sidePipBtn;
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
    private long displayedCatalogGen = 0L;
    private boolean displayedSourceIsCustom = false;
    private boolean catalogLoading = false;
    private boolean playerBuffering = false;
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
    private AudioManager audioManager;
    private boolean becomingNoisyRegistered;
    private boolean backgroundAudioActive, userPaused, interruptedByAudio, pausedByAudioFocus;
    private final androidx.activity.result.ActivityResultLauncher<String> notifications =
            registerForActivityResult(new androidx.activity.result.contract.ActivityResultContracts.RequestPermission(),
                    granted -> {
                        if (!granted) Toast.makeText(this, "可在系统设置开启通知以显示后台播放控制条", Toast.LENGTH_LONG).show();
                    });
    private final PlaybackFocus focus = new PlaybackFocus(new PlaybackFocus.Host() {
        @Override public void pauseForLoss() {
            pausedByAudioFocus = focus.waiting() && !userPaused;
            interruptedByAudio = true;
            pauseOutput();
        }
        @Override public void resumeAfterGain() {
            if (!pausedByAudioFocus || userPaused || isFinishing()) return;
            interruptedByAudio = pausedByAudioFocus = false;
            startOutput();
        }
        @Override public void duck(boolean enabled) {
            float volume = focus.effectiveVolume();
            if (player != null) player.setVolume(volume);
        }
    });

    private final BroadcastReceiver becomingNoisyReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent != null && AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                pausedByLifecycle = false;
                pauseForAudioInterruption();
                showInfo("耳机已拔出，直播已暂停");
            }
        }
    };
    private final Runnable showLiveSpinnerTask = () -> {
        if (!isFinishing() && player != null) {
            playerBuffering = true;
            syncLoadingSpinnerVisibility();
        }
    };

    /** R8-02: Keeps catalog fetch loading strictly decoupled from ExoPlayer stream buffering. */
    private void syncLoadingSpinnerVisibility() {
        if (loadingSpinner != null) {
            loadingSpinner.setVisibility((catalogLoading || playerBuffering) ? View.VISIBLE : View.GONE);
        }
    }
    private boolean inForeground = false;
    /** Locks Media3 terminal errors so STATE_IDLE cannot be mistaken for a playable stream. */
    private boolean exoTerminalError = false;
    private View sideSheetReturnFocusView;

    private boolean canAutoStartPlayback() {
        boolean visible = inForeground || pipTransitionRequested
                || (Build.VERSION.SDK_INT >= 24 && isInPictureInPictureMode());
        return !isFinishing() && !exoTerminalError
                && PlaybackUiPolicy.canStart(visible, backgroundAudioActive,
                userPaused, interruptedByAudio, true);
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
        ACTIVE_LIVE_INSTANCE.set(this);
        liveActivityActive.set(true);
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
        autoPipEnabled = ExoPlayerHolder.loadAutoPipEnabled(this);
        backgroundPlaybackEnabled = ExoPlayerHolder.loadBackgroundPlaybackEnabled(this);
        leaveBehavior = ExoPlayerHolder.loadLeaveBehavior(this);
        liveAutoPlay = ExoPlayerHolder.loadLiveAutoPlay(this);
        audioManager = (AudioManager) getSystemService(AUDIO_SERVICE);
        if (audioManager != null) {
            try {
                ContextCompat.registerReceiver(this, becomingNoisyReceiver,
                        new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                        ContextCompat.RECEIVER_NOT_EXPORTED);
                becomingNoisyRegistered = true;
            } catch (Throwable ignored) {
            }
        }
        if (Build.VERSION.SDK_INT >= 21) {
            ContextCompat.registerReceiver(
                    this, livePipReceiver, PlaybackBackgroundService.controlFilter(),
                    ContextCompat.RECEIVER_NOT_EXPORTED);
            if (!BuildConfig.IS_TV && Build.VERSION.SDK_INT >= 26) {
                ContextCompat.registerReceiver(this, livePipReceiver, new IntentFilter(ACTION_LIVE_PIP_CONTROL),
                        ContextCompat.RECEIVER_NOT_EXPORTED);
            }
            pipReceiverRegistered = true;
        }

        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                // HIG-36: Single-layer predictable Back (SideSheet -> Drawer -> HUD -> Exit cleanly)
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
                finish();
            }
        });

        buildUi();
        if (!BuildConfig.IS_TV) {
            setHudVisible(true);
        }
        loadLiveSources(0);
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        // Manifest singleTask guarantees one live surface. Re-show the HUD on a re-launch
        // instead of creating a second ExoPlayer/Surface stack over the current stream.
        boolean inPip = pipTransitionRequested
                || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
        if (!isFinishing() && !inPip) {
            clearPipWindow();
            setHudVisible(true);
        }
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
        if (flipRotBtn != null) {
            flipRotBtn.setVisibility(isLandscape ? View.VISIBLE : View.GONE);
        }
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
        boolean inPip = pipTransitionRequested
                || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
        if (inPip || isFinishing()) return;
        boolean wants = !exoTerminalError && !userPaused && !interruptedByAudio
                && ((exoReadyForOutput() && player.getPlayWhenReady())
                || (catalogLoading && liveAutoPlay && !exoTerminalError));
        if (wants && backgroundPlaybackEnabled) {
            backgroundAudioActive = true;
            updateBackgroundNotification();
        } else if (wants) {
            pausedByLifecycle = true;
            pauseOutput();
            focus.abandon();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        inForeground = true;
        pipTransitionRequested = false;
        endBackgroundAudio();
        autoPipEnabled = ExoPlayerHolder.loadAutoPipEnabled(this);
        backgroundPlaybackEnabled = ExoPlayerHolder.loadBackgroundPlaybackEnabled(this);
        leaveBehavior = ExoPlayerHolder.loadLeaveBehavior(this);
        boolean stillInPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        if (!stillInPip) {
            wasInPipMode = false;
            clearPipWindow();
        }
        hideSystemBars();
        if (pausedByLifecycle && player != null) startOutput();
        // Preparation may complete before the initial RESUMED callback.  Re-run the
        // foreground start gate so focus is reacquired without overriding user pauses.
        if (!stillInPip && !pausedByLifecycle && !userPaused && !interruptedByAudio
                && exoReadyForOutput() && !player.isPlaying()) {
            startOutput();
        }
        syncHudPlayState();
        updateLivePipParams();
    }

    @Override
    protected void onStop() {
        super.onStop();
        boolean inPip = pipTransitionRequested
                || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
        if (PlaybackUiPolicy.shouldReleasePipAfterStop(wasInPipMode, inPip)) {
            wasInPipMode = false;
            releasePlayer(true);
            clearPipWindow();
            if (!isFinishing()) finish();
        }
    }

    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        // API 31+ uses setAutoEnterEnabled(true) for seamless gesture morph; API 26-30 falls back here
        if (!BuildConfig.IS_TV
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && Build.VERSION.SDK_INT < Build.VERSION_CODES.S
                && autoPipEnabled
                && player != null
                && player.isPlaying()) {
            enterLivePip();
        }
    }

    private boolean isPipSupported() {
        return !BuildConfig.IS_TV
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && getPackageManager().hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE);
    }

    private Rational computeLivePipAspectRatio() {
        int w = liveVideoW > 0 ? liveVideoW : 16;
        int h = liveVideoH > 0 ? liveVideoH : 9;
        float ratio = ExoPlayerHolder.clampPipAspectRatio((float) w / (float) h);
        if (ratio <= ExoPlayerHolder.MIN_PIP_ASPECT_RATIO) return new Rational(100, 239);
        if (ratio >= ExoPlayerHolder.MAX_PIP_ASPECT_RATIO) return new Rational(239, 100);
        return new Rational(w, h);
    }

    private PictureInPictureParams buildLivePipParams() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return null;
        PictureInPictureParams.Builder b = new PictureInPictureParams.Builder()
                .setAspectRatio(computeLivePipAspectRatio());

        List<RemoteAction> actions = new ArrayList<>();
        boolean playing = player != null && player.isPlaying();
        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT
                | (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0);

        Intent prevIt = new Intent(ACTION_LIVE_PIP_CONTROL).setPackage(getPackageName())
                .putExtra(EXTRA_LIVE_PIP_CMD, LIVE_PIP_CMD_PREV);
        actions.add(new RemoteAction(
                Icon.createWithResource(this, android.R.drawable.ic_media_previous),
                "上一台", "切换上一个频道",
                PendingIntent.getBroadcast(this, 201, prevIt, piFlags)));

        Intent toggleIt = new Intent(ACTION_LIVE_PIP_CONTROL).setPackage(getPackageName())
                .putExtra(EXTRA_LIVE_PIP_CMD, LIVE_PIP_CMD_TOGGLE);
        actions.add(new RemoteAction(
                Icon.createWithResource(this, playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play),
                playing ? "暂停" : "播放", playing ? "暂停直播" : "继续直播",
                PendingIntent.getBroadcast(this, 202, toggleIt, piFlags)));

        Intent nextIt = new Intent(ACTION_LIVE_PIP_CONTROL).setPackage(getPackageName())
                .putExtra(EXTRA_LIVE_PIP_CMD, LIVE_PIP_CMD_NEXT);
        actions.add(new RemoteAction(
                Icon.createWithResource(this, android.R.drawable.ic_media_next),
                "下一台", "切换下一个频道",
                PendingIntent.getBroadcast(this, 203, nextIt, piFlags)));
        b.setActions(actions);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            boolean canAuto = autoPipEnabled && playing && !isFinishing();
            b.setAutoEnterEnabled(canAuto);
            b.setSeamlessResizeEnabled(true);
            if (playerView != null && playerView.getWidth() > 0 && playerView.getHeight() > 0) {
                Rect rect = new Rect();
                playerView.getGlobalVisibleRect(rect);
                if (!rect.isEmpty()) b.setSourceRectHint(rect);
            }
        }
        return b.build();
    }

    private void updateLivePipParams() {
        if (!isPipSupported() || isFinishing()) return;
        try {
            PictureInPictureParams params = buildLivePipParams();
            if (params != null) setPictureInPictureParams(params);
        } catch (Throwable ignored) {
        }
    }

    private final String liveOwnerToken = "live@" + System.nanoTime();

    private void publishLivePip() {
        ActivePlaybackSession.get().setPipActive(liveOwnerToken, true, "", "", activeLineIdx,
                playingChannelIdx, ExoPlayerHolder.ENGINE_EXO, true);
    }

    private void clearPipWindow() {
        ActivePlaybackSession.get().setPipActive(liveOwnerToken, false);
    }

    public static void stopLivePipForVod() {
        LiveActivity host = ACTIVE_LIVE_INSTANCE.get();
        if (host != null && ActivePlaybackSession.get().isOwnedByActivePip(host.liveOwnerToken)) {
            host.stopFromBackgroundNotification();
        }
    }

    private void stopFromBackgroundNotification() {
        liveActivityActive.set(false);
        ++liveLoadSeq;
        if (activeLiveLoadCancel != null) activeLiveLoadCancel.cancel();
        handler.removeCallbacksAndMessages(null);
        releasePlayer(true);
        clearPipWindow();
        finish();
    }

    private void enterLivePip() {
        if (!isPipSupported()) return;
        try {
            hidePipOverlaysImmediately();
            PictureInPictureParams params = buildLivePipParams();
            if (params != null) {
                pipTransitionRequested = true;
                publishLivePip();
                boolean entered = enterPictureInPictureMode(params);
                if (!entered) {
                    clearPipWindow();
                    pipTransitionRequested = false;
                    Toast.makeText(this, "画中画不可用，请在系统设置中开启画中画权限", Toast.LENGTH_SHORT).show();
                }
            }
        } catch (Throwable ignored) {
            clearPipWindow();
            pipTransitionRequested = false;
        }
    }

    /** Removes app HUD, drawer and side sheet before the framework captures the PiP source. */
    private void hidePipOverlaysImmediately() {
        dismissSideSheet(false);
        setDrawerVisible(false);
        handler.removeCallbacks(hideHudTask);
        if (liveHud != null) {
            liveHud.animate().cancel();
            liveHud.setAlpha(0f);
            liveHud.setVisibility(View.GONE);
        }
        hudVisible = false;
        if (infoBanner != null) infoBanner.setVisibility(View.GONE);
        if (digitOverlay != null) digitOverlay.setVisibility(View.GONE);
    }

    @Override
    public void onPictureInPictureModeChanged(boolean isInPictureInPictureMode, Configuration newConfig) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig);
        pipTransitionRequested = false;
        if (isInPictureInPictureMode) {
            wasInPipMode = true;
            publishLivePip();
            if (pausedByLifecycle && player != null) startOutput();
            hidePipOverlaysImmediately();
            if (infoBanner != null) infoBanner.setVisibility(View.GONE);
        } else {
            if (PlaybackUiPolicy.shouldReleaseClosedPipImmediately(
                    wasInPipMode, false,
                    getLifecycle().getCurrentState() == Lifecycle.State.CREATED)) {
                wasInPipMode = false;
                releasePlayer(true);
                clearPipWindow();
                if (!isFinishing()) finish();
                return;
            }
            syncHudPlayState();
            updateLivePipParams();
        }
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xFF000000);
        rootContainer = root;

        playerView = (PlayerView) getLayoutInflater().inflate(
                dev.dragonfly.android.R.layout.dragonfly_player_view, root, false);
        playerView.setUseController(false);
        playerView.setBackgroundColor(Color.TRANSPARENT);
        playerView.setKeepContentOnPlayerReset(true);
        playerView.setShutterBackgroundColor(Color.TRANSPARENT);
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

        // Standby Play Overlay (shown when entering Live with liveAutoPlay == false)
        standbyPlayOverlay = new LinearLayout(this);
        standbyPlayOverlay.setOrientation(LinearLayout.VERTICAL);
        standbyPlayOverlay.setGravity(Gravity.CENTER);
        standbyPlayOverlay.setPadding(Theme.dp(this, 24), Theme.dp(this, 20), Theme.dp(this, 24), Theme.dp(this, 20));
        standbyPlayOverlay.setVisibility(View.GONE);

        standbyTitleTv = Theme.makeTitle(this, "电视直播", 22f);
        standbyTitleTv.setGravity(Gravity.CENTER);
        standbyPlayOverlay.addView(standbyTitleTv);

        Button standbyPlayBtn = Theme.makePrimaryButton(this, "点击开始播放");
        standbyPlayBtn.setCompoundDrawablesWithIntrinsicBounds(
                Icons.of(this, Icons.Name.PLAY, 16f, Theme.TEXT_ON_AMBER), null, null, null);
        standbyPlayBtn.setCompoundDrawablePadding(Theme.dp(this, 6));
        standbyPlayBtn.setOnClickListener(v -> playChannel(playingGroupIdx, playingChannelIdx, activeLineIdx));
        LinearLayout.LayoutParams spbLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        spbLp.topMargin = Theme.dp(this, 14);
        standbyPlayOverlay.addView(standbyPlayBtn, spbLp);

        TextView standbyHintTv = Theme.makeMuted(this, "已关闭进入直播自动播放 · 点击播放或打开频道列表选台", 12f);
        standbyHintTv.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams shLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        shLp.topMargin = Theme.dp(this, 8);
        standbyPlayOverlay.addView(standbyHintTv, shLp);

        root.addView(standbyPlayOverlay, new FrameLayout.LayoutParams(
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
        // HIG-15: Honor 5% TV overscan safe insets on top/right for numeric channel-zap badge
        digLp.topMargin = Theme.dp(this, BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 36);
        digLp.rightMargin = Theme.dp(this, BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 36);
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
        // HIG-15: TV 5% overscan safe insets on left/top/bottom of drawer
        int drPadH = BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 14;
        int drPadV = BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 10;
        Theme.applyAllInsetsPadding(drawer, drPadH, drPadV, 14, drPadV);
        drawerPanel = drawer;

        // Clean HIG Drawer Header (48dp touch targets on mobile, HIG-34)
        LinearLayout drawerTop = new LinearLayout(this);
        drawerTop.setOrientation(LinearLayout.HORIZONTAL);
        drawerTop.setGravity(Gravity.CENTER_VERTICAL);
        int hdrBtnDp = BuildConfig.IS_TV ? 42 : 48;

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, Theme.BG_PILL_SUBTLE, "退出直播");
        backBtn.setOnClickListener(v -> finish());
        LinearLayout.LayoutParams bLp = new LinearLayout.LayoutParams(Theme.dp(this, hdrBtnDp), Theme.dp(this, hdrBtnDp));
        bLp.rightMargin = Theme.dp(this, 8);
        drawerTop.addView(backBtn, bLp);

        TextView hdr = Theme.makeTitle(this, "电视直播", 16f);
        hdr.setSingleLine(true);
        hdr.setEllipsize(TextUtils.TruncateAt.END);
        drawerTop.addView(hdr, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        ImageView settingsBtn = Theme.makeIconButton(this, Icons.Name.SLIDERS, Theme.TEXT_SECONDARY, Theme.BG_PILL_SUBTLE, "直播源与解码设置");
        settingsBtn.setOnClickListener(v -> showLiveSettingsSideSheet());
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(Theme.dp(this, hdrBtnDp), Theme.dp(this, hdrBtnDp));
        slp.leftMargin = Theme.dp(this, 6);
        drawerTop.addView(settingsBtn, slp);

        ImageView closeBtn = Theme.makeIconButton(this, Icons.Name.CLOSE, Theme.TEXT_MUTED, Theme.BG_PILL_SUBTLE, "收起频道表");
        closeBtn.setOnClickListener(v -> setDrawerVisible(false));
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(Theme.dp(this, hdrBtnDp), Theme.dp(this, hdrBtnDp));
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
        liveHud = new FrameLayout(this);
        liveHud.setVisibility(View.GONE);

        LinearLayout hudCol = new LinearLayout(this);
        hudCol.setOrientation(LinearLayout.VERTICAL);

        // Top floating pill row (HIG-15: 5% TV overscan safe insets)
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        Theme.applyTopInsetPadding(topBar,
                BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 14,
                BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 10,
                BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 14,
                8);

        LinearLayout leftPill = new LinearLayout(this);
        leftPill.setOrientation(LinearLayout.HORIZONTAL);
        leftPill.setGravity(Gravity.CENTER_VERTICAL);
        leftPill.setBackground(Theme.roundedRect(0x700C101A, 0x36FFFFFF, 0.75f, 22f, this));
        leftPill.setPadding(Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 14), Theme.dp(this, 4));

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, 0x22FFFFFF, "返回");
        backBtn.setOnClickListener(v -> finish());
        leftPill.addView(backBtn, new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48)));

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
        rightIcons.setBackground(Theme.roundedRect(0x700C101A, 0x36FFFFFF, 0.75f, 24f, this));
        rightIcons.setPadding(Theme.dp(this, 2), Theme.dp(this, 2), Theme.dp(this, 2), Theme.dp(this, 2));

        ImageView rotBtn = Theme.makeIconButton(this, Icons.Name.FULLSCREEN, Theme.TEXT_PRIMARY, 0x00000000, "横竖屏切换");
        rotBtn.setOnClickListener(v -> {
            isLandscape = !isLandscape;
            reverseLandscape = false;
            // H11: Request deterministic LANDSCAPE side on entry so 180° flip ALWAYS turns opposite.
            setRequestedOrientation(isLandscape
                    ? ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
                    : ActivityInfo.SCREEN_ORIENTATION_PORTRAIT);
            if (flipRotBtn != null) {
                flipRotBtn.setVisibility(isLandscape ? View.VISIBLE : View.GONE);
            }
            scheduleHideHud();
        });
        // M05: Minimum 48dp touch bounds for Android accessibility guidelines
        rightIcons.addView(rotBtn, new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48)));

        flipRotBtn = Theme.makeIconButton(this, Icons.Name.REFRESH, Theme.TEXT_PRIMARY, 0x00000000, "翻转横屏方向");
        flipRotBtn.setVisibility(isLandscape ? View.VISIBLE : View.GONE);
        flipRotBtn.setOnClickListener(v -> {
            // H11: Resolve both natural-portrait (90<->270) and natural-landscape (0<->180) axes
            // and only announce success after confirming an exact 180-degree change from TWO real display reads!
            final int prevRot = getCurrentDisplayRotation();
            boolean currentlyRev = (prevRot != -1)
                    ? isReverseLandscapeRotation(prevRot)
                    : reverseLandscape;
            reverseLandscape = !currentlyRev;
            setRequestedOrientation(reverseLandscape
                    ? ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
                    : ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
            handler.postDelayed(() -> {
                if (isFinishing() || isDestroyed()) return;
                int newRot = getCurrentDisplayRotation();
                if (prevRot != -1 && newRot != -1 && Math.abs(newRot - prevRot) == 2) {
                    reverseLandscape = isReverseLandscapeRotation(newRot);
                    Toast.makeText(LiveActivity.this, "已翻转横屏方向", Toast.LENGTH_SHORT).show();
                }
            }, 260L);
            scheduleHideHud();
        });
        LinearLayout.LayoutParams frLp = new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48));
        frLp.leftMargin = Theme.dp(this, 2);
        rightIcons.addView(flipRotBtn, frLp);
        topBar.addView(rightIcons);

        hudCol.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        hudCol.addView(new View(this), new LinearLayout.LayoutParams(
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

        // H09: Initialize HUD play/pause button to "播放" in standby and dispatch standby clicks to playChannel!
        hudPlayPauseBtn = Theme.makeChipButton(this, "播放", false);
        hudPlayPauseBtn.setOnClickListener(v -> {
            if (player == null) {
                if (!groups.isEmpty()) {
                    playChannel(playingGroupIdx, playingChannelIdx, activeLineIdx);
                }
            } else {
                toggleOutput();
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
        hudCol.addView(botHost, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        liveHud.addView(hudCol, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Right vertical-center PiP button (symmetric with VOD PlayerActivity!)
        if (isPipSupported()) {
            sidePipBtn = Theme.makeIconButton(this, Icons.Name.PIP, Theme.TEXT_PRIMARY, 0x990C101A, "画中画");
            sidePipBtn.setOnClickListener(v -> enterLivePip());
            FrameLayout.LayoutParams pipLp = new FrameLayout.LayoutParams(
                    Theme.dp(this, 44), Theme.dp(this, 44), Gravity.END | Gravity.CENTER_VERTICAL);
            final int baseRight = Theme.dp(this, 20);
            pipLp.rightMargin = baseRight;
            liveHud.addView(sidePipBtn, pipLp);
            ViewCompat.setOnApplyWindowInsetsListener(sidePipBtn, (v, insets) -> {
                Insets cut = insets.getInsets(WindowInsetsCompat.Type.displayCutout() | WindowInsetsCompat.Type.systemBars());
                FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) v.getLayoutParams();
                if (lp != null && lp.rightMargin != baseRight + cut.right) {
                    lp.rightMargin = baseRight + cut.right;
                    v.setLayoutParams(lp);
                }
                return insets;
            });
        }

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
        if (hudPlayPauseBtn != null) {
            hudPlayPauseBtn.setText(player != null && player.isPlaying() ? "暂停" : "播放");
        }
    }

    @SuppressWarnings("deprecation")
    private int getCurrentDisplayRotation() {
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && getDisplay() != null) {
                return getDisplay().getRotation();
            }
            WindowManager wm = getWindowManager();
            if (wm != null && wm.getDefaultDisplay() != null) {
                return wm.getDefaultDisplay().getRotation();
            }
        } catch (Throwable ignored) {
        }
        // H11: Explicit unavailable marker — never synthesize display angles from requested state!
        return -1;
    }

    private boolean isNaturalLandscapeDevice(int rotation) {
        int w = getResources().getDisplayMetrics().widthPixels;
        int h = getResources().getDisplayMetrics().heightPixels;
        boolean upright = (rotation == Surface.ROTATION_0 || rotation == Surface.ROTATION_180);
        return upright ? (w > h) : (h > w);
    }

    private boolean isReverseLandscapeRotation(int rotation) {
        if (rotation == -1) return reverseLandscape;
        if (isNaturalLandscapeDevice(rotation)) {
            return rotation == Surface.ROTATION_180;
        }
        return rotation == Surface.ROTATION_270;
    }

    private boolean isLiveInstanceUsable() {
        return !isFinishing()
                && !isDestroyed()
                && liveActivityActive.get()
                && ACTIVE_LIVE_INSTANCE.get() == this;
    }

    private long allocateLiveSourceLoadIntent() {
        if (activeLiveLoadCancel != null) {
            activeLiveLoadCancel.cancel();
            activeLiveLoadCancel = null;
        }
        catalogLoading = false;
        syncLoadingSpinnerVisibility();
        return ++liveLoadSeq;
    }

    private void loadLiveSources(int startIndex) {
        if (!isLiveInstanceUsable()) return;
        loadLiveSourcesByUrlWithSeq(null, startIndex, allocateLiveSourceLoadIntent());
    }

    private void loadLiveSourcesWithSeq(int startIndex, final long reqSeq) {
        loadLiveSourcesByUrlWithSeq(null, startIndex, reqSeq);
    }

    private void loadLiveSourcesByUrlWithSeq(final String preferredRepoSourceUrl, int startIndex, final long reqSeq) {
        if (!isLiveInstanceUsable() || reqSeq != liveLoadSeq) return;
        catalogLoading = true;
        syncLoadingSpinnerVisibility();
        showInfo("正在加载直播频道...");
        activeLiveLoadCancel = HybridSpiderService.get().loadLiveCascade(
                startIndex, preferredRepoSourceUrl, new HybridSpiderService.ResultCallback<Models.LiveCatalogPayload>() {
            @Override
            public void onSuccess(Models.LiveCatalogPayload payload) {
                if (!isLiveInstanceUsable() || reqSeq != liveLoadSeq) return;
                activeLiveLoadCancel = null;
                catalogLoading = false;
                groups = payload != null ? payload.groups : new ArrayList<>();
                if (groups.isEmpty()) finishOutput();
                displayedCatalogGen++;
                displayedSourceIsCustom = payload != null && payload.isCustomSource;
                playingGroupIdx = 0;
                playingChannelIdx = 0;
                browsingGroupIdx = 0;
                activeLineIdx = 0;
                renderGroupsAndChannels();
                if (liveAutoPlay || hasStartedPlayback) {
                    syncLoadingSpinnerVisibility();
                    playChannel(0, 0, 0);
                } else {
                    // R4-01: Clear any retired stream URL & player when entering standby on a new source!
                    releasePlayer(true);
                    activeStreamUrl = "";
                    syncLoadingSpinnerVisibility();
                    Models.LiveChannelItem first = currentChannel();
                    if (standbyTitleTv != null) {
                        standbyTitleTv.setText(first != null ? first.name : "电视直播");
                    }
                    if (standbyPlayOverlay != null) {
                        standbyPlayOverlay.setVisibility(View.VISIBLE);
                    }
                    syncHudChannelInfo();
                    syncHudPlayState();
                    showInfo("已加载直播列表 · 请点击播放或选择频道");
                    if (BuildConfig.IS_TV) {
                        setDrawerVisible(true);
                    } else {
                        setHudVisible(true);
                    }
                }
            }

            @Override
            public void onError(String message) {
                if (!isLiveInstanceUsable() || reqSeq != liveLoadSeq) return;
                activeLiveLoadCancel = null;
                catalogLoading = false;
                syncLoadingSpinnerVisibility();
                // R4-01: When all sources have been cleared/removed, explicitly retire old groups & playback!
                if (message != null && message.contains("未配置直播源")) {
                    clearRetiredLivePlaybackAndCatalog();
                }
                if (player == null) finishOutput();
                showInfo(message);
                setDrawerVisible(true);
            }
        });
    }

    /** R4-01: Explicitly stops playback and clears live groups when the user clears the last available source. */
    private void clearRetiredLivePlaybackAndCatalog() {
        releasePlayer(true);
        hasStartedPlayback = false;
        activeStreamUrl = "";
        displayedCatalogGen++;
        displayedSourceIsCustom = false;
        groups = new ArrayList<>();
        playingGroupIdx = 0;
        playingChannelIdx = 0;
        browsingGroupIdx = 0;
        activeLineIdx = 0;
        renderGroupsAndChannels();
        if (standbyTitleTv != null) {
            standbyTitleTv.setText("未配置直播源");
        }
        if (standbyPlayOverlay != null) {
            standbyPlayOverlay.setVisibility(View.GONE);
        }
        syncHudChannelInfo();
        syncHudPlayState();
    }

    private void updateGroupHighlightsInPlace() {
        for (int i = 0; i < groupButtons.size(); i++) {
            boolean active = (i == browsingGroupIdx);
            Button b = groupButtons.get(i);
            b.setSelected(active);
            b.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, active, 10f));
            b.setTextColor(active ? Theme.ACCENT_AMBER : Theme.TEXT_SECONDARY);
        }
    }

    private void renderGroupsAndChannels() {
        // HIG-39: Always synchronize group labels & click targets even when the new source has the exact
        // same group count as the previous source, while preserving focus by stable group identity!
        View focusedBefore = groupListHost.findFocus();
        String focusedGroupName = (focusedBefore != null && focusedBefore.getTag() instanceof String)
                ? (String) focusedBefore.getTag()
                : null;
        boolean sameIdentity = groupButtons.size() == groups.size();
        if (sameIdentity) {
            for (int i = 0; i < groups.size(); i++) {
                String expected = groups.get(i).name;
                if (!expected.equals(groupButtons.get(i).getTag())) {
                    sameIdentity = false;
                    break;
                }
            }
        }
        if (!sameIdentity) {
            groupListHost.removeAllViews();
            groupButtons.clear();
            for (int i = 0; i < groups.size(); i++) {
                final int gIdx = i;
                Models.LiveGroupItem g = groups.get(i);
                Button btn = Theme.makeChipButton(this, g.name, i == browsingGroupIdx);
                btn.setTag(g.name);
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
            if (focusedBefore != null && !groupButtons.isEmpty()) {
                Button match = null;
                if (focusedGroupName != null) {
                    for (Button b : groupButtons) {
                        if (focusedGroupName.equals(b.getTag())) {
                            match = b;
                            break;
                        }
                    }
                }
                if (match != null) {
                    match.requestFocus();
                } else {
                    int idx = Math.max(0, Math.min(browsingGroupIdx, groupButtons.size() - 1));
                    groupButtons.get(idx).requestFocus();
                }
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
        if (!isLiveInstanceUsable()) return;
        if (gIdx < 0 || gIdx >= groups.size()) return;
        Models.LiveGroupItem g = groups.get(gIdx);
        if (cIdx < 0 || cIdx >= g.channels.size()) return;
        Models.LiveChannelItem ch = g.channels.get(cIdx);
        if (ch.urls.isEmpty()) return;

        hasStartedPlayback = true;
        if (standbyPlayOverlay != null) {
            standbyPlayOverlay.setVisibility(View.GONE);
        }
        playingGroupIdx = gIdx;
        playingChannelIdx = cIdx;
        browsingGroupIdx = gIdx;
        activeLineIdx = Math.max(0, Math.min(lineIdx, ch.urls.size() - 1));
        activeStreamUrl = ch.urls.get(activeLineIdx);
        if (ActivePlaybackSession.get().isOwnedByActivePip(liveOwnerToken)) publishLivePip();
        syncHudChannelInfo();

        String modeTag = decoderMode == ExoPlayerHolder.DECODER_FFMPEG_PREFER ? " · FFmpeg软解" : "";
        showInfo(ch.name + "  ·  线路 " + (activeLineIdx + 1) + "/" + ch.urls.size() + modeTag);
        releasePlayer(false);
        livePrepared = false;
        playerBuffering = true;
        syncLoadingSpinnerVisibility();

        exoTerminalError = false;
        final ExoPlayer boundPlayer = ExoPlayerHolder.create(this, ch.headers, decoderMode);
        player = boundPlayer;
        player.setVolume(focus.effectiveVolume());
        playerView.setPlayer(boundPlayer);
        boundPlayer.addListener(new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int state) {
                if (player != boundPlayer || !isLiveInstanceUsable()) return;
                if (state == Player.STATE_READY) {
                    livePrepared = true;
                    handler.removeCallbacks(showLiveSpinnerTask);
                    playerBuffering = false;
                    syncLoadingSpinnerVisibility();
                } else if (state == Player.STATE_BUFFERING) {
                    if (livePrepared) {
                        handler.removeCallbacks(showLiveSpinnerTask);
                        handler.postDelayed(showLiveSpinnerTask, 380L);
                    } else {
                        playerBuffering = true;
                        syncLoadingSpinnerVisibility();
                    }
                } else if (state == Player.STATE_IDLE || state == Player.STATE_ENDED) {
                    if (state == Player.STATE_ENDED) finishOutput();
                    handler.removeCallbacks(showLiveSpinnerTask);
                    playerBuffering = false;
                    syncLoadingSpinnerVisibility();
                }
                syncHudPlayState();
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                if (player != boundPlayer || !isLiveInstanceUsable()) return;
                syncHudPlayState();
                updateLivePipParams();
            }

            @Override
            public void onVideoSizeChanged(@NonNull VideoSize videoSize) {
                if (player != boundPlayer || !isLiveInstanceUsable()) return;
                if (videoSize.width > 0 && videoSize.height > 0) {
                    liveVideoW = videoSize.width;
                    liveVideoH = videoSize.height;
                    updateLivePipParams();
                }
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                if (player != boundPlayer || !isLiveInstanceUsable()) return;
                handler.removeCallbacks(showLiveSpinnerTask);
                playerBuffering = false;
                syncLoadingSpinnerVisibility();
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
                    exoTerminalError = true;
                    try { boundPlayer.setPlayWhenReady(false); } catch (Throwable ignored) {}
                    try { boundPlayer.pause(); } catch (Throwable ignored) {}
                    finishOutput();
                    showInfo("「" + ch.name + "」暂不可播，可切换频道或外部播放");
                }
            }
        });
        player.setMediaItem(ExoPlayerHolder.buildMediaItem(activeStreamUrl, ch.headers, false));
        player.prepare();
        startOutput();
    }

    private boolean requestAudioFocusForPlayback() {
        if (focus.acquire(audioManager)) return true;
        interruptedByAudio = true;
        Toast.makeText(this, "暂时无法获得音频焦点，请稍后继续播放", Toast.LENGTH_SHORT).show();
        return false;
    }

    private boolean exoReadyForOutput() {
        return player != null && PlaybackUiPolicy.canAutoStartExo(exoTerminalError,
                player.getPlaybackState(), player.getPlayerError() == null);
    }

    private void startOutput() {
        if (player != null && !exoReadyForOutput()) return;
        if (exoTerminalError) {
            updateBackgroundNotification();
            return;
        }
        if (player == null) {
            updateBackgroundNotification();
            return;
        }
        if (!canAutoStartPlayback() || !requestAudioFocusForPlayback()) {
            pausedByLifecycle = !userPaused && !interruptedByAudio;
            pauseOutput();
            return;
        }
        pausedByLifecycle = false;
        player.setVolume(focus.effectiveVolume());
        player.play();
        syncHudPlayState();
        updateLivePipParams();
        updateBackgroundNotification();
    }

    private void pauseOutput() {
        if (player != null) player.pause();
        syncHudPlayState();
        updateLivePipParams();
        updateBackgroundNotification();
    }

    private void pauseForAudioInterruption() {
        interruptedByAudio = true;
        pausedByAudioFocus = pausedByLifecycle = false;
        focus.abandon();
        pauseOutput();
    }

    private void endBackgroundAudio() {
        backgroundAudioActive = false;
        PlaybackBackgroundService.stop(this, true);
    }

    private void updateBackgroundNotification() {
        if (!backgroundAudioActive || isFinishing()) return;
        boolean paused = userPaused || interruptedByAudio;
        Models.LiveChannelItem channel = currentChannel();
        String title = channel == null ? "电视直播" : channel.name;
        String label = PlaybackUiPolicy.liveNotificationLabel(paused, player == null, activeLineIdx);
        if (!PlaybackBackgroundService.start(this, title, label, true, paused)) {
            onServiceFailed();
        }
    }

    private void onServiceFailed() {
        if (!backgroundAudioActive) return;
        endBackgroundAudio();
        pauseForAudioInterruption();
        Toast.makeText(this, "后台播放服务不可用，已暂停播放", Toast.LENGTH_LONG).show();
    }

    private void finishOutput() {
        endBackgroundAudio();
        focus.abandon();
        pausedByLifecycle = pausedByAudioFocus = false;
        updateLivePipParams();
    }

    private void toggleOutput() {
        if (userPaused || interruptedByAudio || pausedByLifecycle) {
            if (focus.waiting()) focus.abandon();
            userPaused = interruptedByAudio = pausedByAudioFocus = false;
            startOutput();
        } else {
            userPaused = true;
            pausedByAudioFocus = pausedByLifecycle = false;
            focus.abandon();
            pauseOutput();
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
        // HIG-15: Apply 5% TV overscan safe insets on outer top/right/bottom of TV settings drawer
        int baseL = Theme.dp(this, 16);
        int baseT = Theme.dp(this, BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 10);
        int baseR = Theme.dp(this, BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 14);
        int baseB = Theme.dp(this, BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 12);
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
                syncHudChannelInfo();
                // H09: Only restart playback on decoder switch when playback has already started!
                if (hasStartedPlayback && player != null) {
                    playChannel(playingGroupIdx, playingChannelIdx, activeLineIdx);
                } else {
                    Toast.makeText(this, "已保存解码方式，点击播放后生效", Toast.LENGTH_SHORT).show();
                }
            });
            segViews.add(tv);
            decTrack.addView(tv, new LinearLayout.LayoutParams(0, Theme.dp(this, 34), 1f));
        }
        refreshSeg.run();
        LinearLayout.LayoutParams dtLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 40));
        dtLp.topMargin = Theme.dp(this, 6);
        body.addView(decTrack, dtLp);

        // 1.5 Live Auto-Play Toggle (persisted across restarts)
        Button liveAutoPlayBtn = Theme.makeChipButton(this,
                liveAutoPlay ? "进入直播自动播放：已开启" : "进入直播自动播放：已关闭",
                liveAutoPlay);
        liveAutoPlayBtn.setOnClickListener(v -> {
            liveAutoPlay = !liveAutoPlay;
            ExoPlayerHolder.saveLiveAutoPlay(this, liveAutoPlay);
            liveAutoPlayBtn.setText(liveAutoPlay ? "进入直播自动播放：已开启" : "进入直播自动播放：已关闭");
            liveAutoPlayBtn.setBackground(Theme.focusableCardBg(this,
                    liveAutoPlay ? 0x28F5B841 : 0x14FFFFFF, liveAutoPlay, 10f));
            liveAutoPlayBtn.setTextColor(liveAutoPlay ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
            Toast.makeText(
                    this,
                    liveAutoPlay ? "已开启：进入直播页自动播放" : "已关闭：进入直播页需手动点击播放",
                    Toast.LENGTH_SHORT).show();
        });
        LinearLayout.LayoutParams lapLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lapLp.topMargin = Theme.dp(this, 10);
        body.addView(liveAutoPlayBtn, lapLp);

        // 2. Unified leave behavior. Manual PiP button remains independently available.
        TextView leaveLabel = Theme.makeMuted(this, "离开页面行为", 11.5f);
        leaveLabel.setTypeface(Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams leaveLabelLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        leaveLabelLp.topMargin = Theme.dp(this, 10);
        body.addView(leaveLabel, leaveLabelLp);
        boolean livePipSupported = !BuildConfig.IS_TV && isPipSupported();
        String[] leaveLabels = livePipSupported
                ? new String[]{"自动画中画", "后台听剧", "暂停"}
                : new String[]{"后台听剧", "暂停"};
        LinearLayout leaveTrack = new LinearLayout(this);
        leaveTrack.setOrientation(LinearLayout.HORIZONTAL);
        leaveTrack.setPadding(Theme.dp(this, 3), Theme.dp(this, 3), Theme.dp(this, 3), Theme.dp(this, 3));
        leaveTrack.setBackground(Theme.roundedRect(0x14FFFFFF, 0x1AFFFFFF, 0.6f, 10f, this));
        List<TextView> leaveViews = new ArrayList<>();
        Runnable refreshLeave = () -> {
            int selected = livePipSupported ? leaveBehavior
                    : (leaveBehavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO ? 0 : 1);
            for (int i = 0; i < leaveViews.size(); i++) {
                TextView tv = leaveViews.get(i);
                boolean active = i == selected;
                tv.setBackground(Theme.focusableCardBg(this, Color.TRANSPARENT, active, 7.5f));
                tv.setTextColor(active ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_SECONDARY);
                tv.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
            }
        };
        for (int i = 0; i < leaveLabels.length; i++) {
            final int idx = i;
            TextView tv = new TextView(this);
            tv.setText(leaveLabels[i]);
            tv.setGravity(Gravity.CENTER);
            tv.setTextSize(12f);
            tv.setFocusable(true);
            tv.setClickable(true);
            tv.setOnClickListener(v -> {
                leaveBehavior = livePipSupported ? idx
                        : (idx == 0 ? ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO : ExoPlayerHolder.LEAVE_PAUSE);
                ExoPlayerHolder.saveLeaveBehavior(this, leaveBehavior);
                if (leaveBehavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO) PlaybackBackgroundService.requestNotifications(this, notifications);
                autoPipEnabled = leaveBehavior == ExoPlayerHolder.LEAVE_AUTO_PIP;
                backgroundPlaybackEnabled = leaveBehavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO;
                updateLivePipParams();
                refreshLeave.run();
            });
            leaveViews.add(tv);
            leaveTrack.addView(tv, new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f));
        }
        refreshLeave.run();
        body.addView(leaveTrack, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 44)));

        // 3. External Player Row (R4-01: derive URL from current channel selection; disable if unavailable!)
        Models.LiveChannelItem extPreviewCh = currentChannel();
        final String extPreviewUrl = (hasStartedPlayback && !activeStreamUrl.isEmpty())
                ? activeStreamUrl
                : ((extPreviewCh != null && !extPreviewCh.urls.isEmpty())
                ? extPreviewCh.urls.get(Math.max(0, Math.min(activeLineIdx, extPreviewCh.urls.size() - 1)))
                : "");
        Button extBtn = Theme.makeChipButton(this, "外部播放器打开当前频道 (MX / VLC / Kodi)", false);
        extBtn.setEnabled(!extPreviewUrl.isEmpty());
        extBtn.setAlpha(extPreviewUrl.isEmpty() ? 0.45f : 1f);
        extBtn.setOnClickListener(v -> {
            Models.LiveChannelItem ch = currentChannel();
            String targetUrl = (hasStartedPlayback && !activeStreamUrl.isEmpty())
                    ? activeStreamUrl
                    : ((ch != null && !ch.urls.isEmpty())
                    ? ch.urls.get(Math.max(0, Math.min(activeLineIdx, ch.urls.size() - 1)))
                    : "");
            if (targetUrl.isEmpty()) return;
            dismissSideSheet(false);
            ExoPlayerHolder.openExternalPlayer(this, targetUrl, ch != null ? ch.name : "直播");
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
                final String targetRepoUrl = repo.lives.get(i).url;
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
                    // H16 + R4-01: Resolve selected repository source by exact URL identity against
                    // the coherent loader snapshot (never via racy numeric offset math!).
                    final long reqSeq = allocateLiveSourceLoadIntent();
                    loadLiveSourcesByUrlWithSeq(targetRepoUrl, idx, reqSeq);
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
        CoreBridge.loadCustomLiveSourceAsync(src -> {
            if (!isFinishing() && !isDestroyed() && src != null) {
                nameEt.setText(src.name);
                urlEt.setText(src.url);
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
            // R4-01: Capture the exact displayed custom catalog generation at clear intent so a
            // previously retained custom stream A is ALWAYS retired when clearing (even after an
            // earlier failed save C diverged stored vs displayed URL), while preserving newer B!
            final long clearTargetCatalogGen = (newUrl.isEmpty() && displayedSourceIsCustom)
                    ? displayedCatalogGen
                    : -1L;
            dismissSideSheet(true);
            // H16 + R4-01 + R8-02: Allocate intent token immediately, mark catalog loading active
            // while saving, and commit unified CustomLiveSource record in ONE FIFO transaction!
            final long reqSeq = allocateLiveSourceLoadIntent();
            catalogLoading = true;
            syncLoadingSpinnerVisibility();
            CoreBridge.saveCustomLiveSourceAsync(newName, newUrl, (ok, env, err) -> {
                if (!isLiveInstanceUsable()) return;
                if (!ok) {
                    if (reqSeq == liveLoadSeq) {
                        catalogLoading = false;
                        syncLoadingSpinnerVisibility();
                        Toast.makeText(LiveActivity.this,
                                "保存自定义直播源失败：" + (err != null ? err : "写入异常"),
                                Toast.LENGTH_SHORT).show();
                        // R8-02: If saving failed after cancelling an uncompleted initial fetch,
                        // recover by reloading the last committed source instead of stranding empty!
                        if (groups.isEmpty()) {
                            loadLiveSourcesWithSeq(0, reqSeq);
                        }
                    }
                    return;
                }
                if (newUrl.isEmpty()
                        && Models.LiveCatalogPayload.shouldRetireDisplayedCatalogOnCustomClear(
                                displayedSourceIsCustom, displayedCatalogGen, clearTargetCatalogGen)) {
                    // R4-01: Retire that exact displayed custom generation independently of whether
                    // a superseding repo selection B incremented `liveLoadSeq` while saving!
                    clearRetiredLivePlaybackAndCatalog();
                }
                if (reqSeq != liveLoadSeq) return;
                loadLiveSourcesWithSeq(0, reqSeq);
            });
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

    private void releasePlayer(boolean stopBackgroundService) {
        if (stopBackgroundService) {
            endBackgroundAudio();
            focus.abandon();
        }
        handler.removeCallbacks(showLiveSpinnerTask);
        livePrepared = false;
        playerBuffering = false;
        syncLoadingSpinnerVisibility();
        if (playerView != null) {
            playerView.setPlayer(null);
        }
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
        if (becomingNoisyRegistered) {
            try {
                unregisterReceiver(becomingNoisyReceiver);
            } catch (Throwable ignored) {
            }
            becomingNoisyRegistered = false;
        }
        focus.abandon();
        liveActivityActive.set(false);
        ACTIVE_LIVE_INSTANCE.compareAndSet(this, null);
        liveLoadSeq++;
        if (activeLiveLoadCancel != null) {
            activeLiveLoadCancel.cancel();
            activeLiveLoadCancel = null;
        }
        if (pipReceiverRegistered) {
            try {
                unregisterReceiver(livePipReceiver);
            } catch (Throwable ignored) {
            }
            pipReceiverRegistered = false;
        }
        handler.removeCallbacksAndMessages(null);
        releasePlayer(true);
        clearPipWindow();
        super.onDestroy();
    }
}
