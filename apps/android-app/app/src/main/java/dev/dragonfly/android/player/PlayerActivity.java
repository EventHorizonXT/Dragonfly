package dev.dragonfly.android.player;

import android.animation.ValueAnimator;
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
import android.database.Cursor;
import android.graphics.Color;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;
import android.media.AudioManager;
import android.media.MediaPlayer;
import dev.dragonfly.android.player.PlaybackUiPolicy.SystemState;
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
import android.util.Log;
import android.util.Rational;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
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
import androidx.lifecycle.Lifecycle;
import androidx.core.content.ContextCompat;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.Tracks;
import androidx.media3.common.VideoSize;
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
    public static final String EXTRA_PRE_DANMAKU = "extra_pre_danmaku";
    public static final String EXTRA_RETURN_TO_DETAIL = "extra_return_to_detail";

    private static final String ACTION_PIP_CONTROL = "dev.dragonfly.android.VOD_PIP_CONTROL";
    private static final String EXTRA_PIP_CMD = "cmd";
    private static final int PIP_CMD_TOGGLE = 1;
    private static final int PIP_CMD_PREV = 2;
    private static final int PIP_CMD_NEXT = 3;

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
    private long activeHistoryStream = -1;
    private int activeHistoryLineIdx = 0;
    private int activeHistoryEpIdx = 0;
    private long pendingResumeMs = 0L;
    private String currentResolvedUrl = "";
    private HashMap<String, String> currentHeaders = new HashMap<>();
    private boolean forceLocalProxy = false;
    private int playerEngine = ExoPlayerHolder.ENGINE_EXO;
    private int decoderMode = ExoPlayerHolder.DECODER_AUTO;
    private ExoPlayerHolder.SubtitleStyle subtitleStyle = new ExoPlayerHolder.SubtitleStyle();
    private long subtitleOffsetMs = 0L;
    private boolean autoPipEnabled = true;
    private boolean backgroundPlaybackEnabled = false;
    private int leaveBehavior = ExoPlayerHolder.LEAVE_AUTO_PIP;
    private long introSkipMs = 0L;
    private long outroSkipMs = 0L;
    private final PlaybackUiPolicy.EpisodeSkips skips = new PlaybackUiPolicy.EpisodeSkips();
    private final PlaybackUiPolicy.SeekBanner seekBanner = new PlaybackUiPolicy.SeekBanner();
    private Runnable pendingRetry;
    private static final String EXTRA_EXPAND_ACTIVE_PIP = "expand_active_pip";
    private static final String PRE_SITE = "pre_site", PRE_VOD = "pre_vod", PRE_LINE = "pre_line", PRE_EP = "pre_ep";

    public static void expandPip(Context ctx, Models.VodDetailItem item, long generation) {
        ctx.startActivity(new Intent(ctx, PlayerActivity.class).putExtra(EXTRA_EXPAND_ACTIVE_PIP, true)
                .putExtra(EXTRA_DETAIL, item).putExtra("pip_generation", generation));
    }

    private void publishPipWindow() {
        if (detail != null) ActivePlaybackSession.get().setPipActive(playerOwnerToken, true,
                detail.siteKey, detail.vodId, lineIndex, episodeIndex, playerEngine, false);
    }

    private void clearPipWindow() {
        ActivePlaybackSession.get().setPipActive(playerOwnerToken, false);
    }

    private boolean validPreview(Intent intent) {
        return PlaybackUiPolicy.sameTarget(detail.siteKey, detail.vodId, lineIndex, episodeIndex,
                intent.getStringExtra(PRE_SITE), intent.getStringExtra(PRE_VOD),
                intent.getIntExtra(PRE_LINE, -1), intent.getIntExtra(PRE_EP, -1));
    }

    private void cancelPlaybackWork() {
        ++playReqSeq;
        cancelActivePlayResolve();
        if (pendingRetry != null) handler.removeCallbacks(pendingRetry);
        pendingRetry = null;
    }

    private void stopFromBackgroundNotification() {
        returnToDetailAllowed = handedOffBackToDetail = false;
        cancelPlaybackWork();
        clearDanmaku(true);
        releasePlayer(true);
        clearPipWindow();
        finish();
    }

    private boolean reverseLandscape = false;
    private boolean wasInPipMode = false;
    private boolean pipTransitionRequested = false;
    private int videoWidth = 16;
    private int videoHeight = 9;
    private boolean pipReceiverRegistered = false;
    private final BroadcastReceiver pipActionReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (intent == null) return;
            boolean serviceAction = PlaybackBackgroundService.ACTION_CONTROL.equals(intent.getAction());
            if (!serviceAction && !ACTION_PIP_CONTROL.equals(intent.getAction())) return;
            if (serviceAction && intent.getBooleanExtra(PlaybackBackgroundService.EXTRA_IS_LIVE, false)) return;
            if (serviceAction && !PlaybackBackgroundService.accepts(intent, false)) return;
            if (serviceAction && intent.getIntExtra(PlaybackBackgroundService.EXTRA_COMMAND, 0)
                    == PlaybackBackgroundService.COMMAND_FAILED) {
                onServiceFailed();
                return;
            }
            int cmd = serviceAction
                    ? intent.getIntExtra(PlaybackBackgroundService.EXTRA_COMMAND, 0)
                    : intent.getIntExtra(EXTRA_PIP_CMD, 0);
            if (serviceAction) {
                if (cmd == PlaybackBackgroundService.COMMAND_TOGGLE) {
                    togglePlayPause();
                    updatePipParams();
                } else if (cmd == PlaybackBackgroundService.COMMAND_NEXT) {
                    stepEpisode(1);
                } else if (cmd == PlaybackBackgroundService.COMMAND_STOP) {
                    stopFromBackgroundNotification();
                }
            } else if (cmd == PIP_CMD_TOGGLE) {
                togglePlayPause();
                updatePipParams();
            } else if (cmd == PIP_CMD_PREV) {
                stepEpisode(-1);
            } else if (cmd == PIP_CMD_NEXT) {
                stepEpisode(1);
            }
        }
    };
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
    private SystemState systemState = SystemState.SYS_IDLE;
    private boolean startedCurrent, pendingForegroundHandoff;
    /** Media3 can transition an unrecoverable error to IDLE while retaining playWhenReady. */
    private boolean exoTerminalError = false;
    private boolean systemSurfaceReady = false;
    private long terminalPositionMs = 0L, terminalDurationMs = 0L;
    private int systemSelectedSubTrackIdx = -1;
    private TextView systemSubtitleView;
    private TextView externalSubtitleView;
    private DanmakuOverlayView danmakuView;
    private int activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_AUTO;
    private ExternalSubtitleEngine.CueTrack activeExternalSubTrack;
    private ExternalSubtitleEngine.CancelToken externalSubCancel;
    private long externalSubReqSeq = 0L;
    private String lastExternalSubText = "";
    private OnlineSubtitleSearcher.CancelToken activeOnlineSubSearch;
    private OnlineSubtitleSearcher.CancelToken activeOnlineSubResolve;
    private static final int ROTATION_UNKNOWN = -1;
    private long streamSessionSeq = 0L;
    private long onlineSubSearchSeq = 0L;
    private long subtitleSelectionSeq = 0L;
    private long pickerGeneration, pickerStream;

    private long beginSubtitleSelection() {
        ++subtitleSelectionSeq;
        if (activeOnlineSubResolve != null) activeOnlineSubResolve.cancel();
        activeOnlineSubResolve = null;
        return subtitleSelectionSeq;
    }

    private boolean currentTrack(long stream, Object bound, Object actual) {
        if (stream == streamSessionSeq && bound == actual) return true;
        Toast.makeText(this, "轨道已变化，请重新选择", Toast.LENGTH_SHORT).show();
        return false;
    }

    private Object mediaTrack(int group, int index) {
        if (player == null) return null;
        List<Tracks.Group> groups = player.getCurrentTracks().getGroups();
        if (group >= groups.size() || index >= groups.get(group).length) return null;
        return groups.get(group).getTrackFormat(index);
    }

    private String timedTextId(int index) {
        try {
            MediaPlayer.TrackInfo item = systemPlayer.getTrackInfo()[index];
            return item.getTrackType() + ":" + item.getLanguage();
        } catch (RuntimeException e) {
            return null;
        }
    }

    private FrameLayout onlineSubOverlayRef = null;
    private androidx.appcompat.app.AlertDialog activeOnlineSubDialog = null;
    private ArrayList<Models.DanmakuItem> currentDanmakuTracks = new ArrayList<>();
    private int activeDanmakuIdx = -1;
    private DanmakuEngine.CancelToken danmakuCancel;
    private long danmakuReqSeq = 0L;
    private int loadedDanmakuCount = 0;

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
    private Button lineBtn;
    private Button subtitleBtn;
    private Button danmakuBtn;
    private Button engineBtn;
    private Button speedBtn;
    private Button scaleBtn;
    private Button qualityBtn;
    private LinearLayout bottomBarRef;
    private ImageView sideLockBtn;
    private ImageView sidePipBtn;
    private ImageView unlockFloatingBtn;
    private final Runnable hideUnlockBtnTask = () -> {
        if (PlayerActivity.this.screenLocked && unlockFloatingBtn != null) {
            unlockFloatingBtn.animate().alpha(0f).setDuration(200)
                    .withEndAction(() -> {
                        if (PlayerActivity.this.screenLocked && unlockFloatingBtn != null) {
                            unlockFloatingBtn.setVisibility(View.GONE);
                        }
                    }).start();
        }
    };
    private LinearLayout actionRowRef;
    private boolean pausedByLifecycle = false;
    private boolean pendingBaseSpeedReapply;
    private boolean inForeground = false;

    private boolean canAutoStartPlayback() {
        boolean visible = inForeground || pendingForegroundHandoff || pipTransitionRequested
                || (Build.VERSION.SDK_INT >= 24 && isInPictureInPictureMode());
        return !isFinishing() && !PlaybackUiPolicy.exoBlocksOutput(player != null, exoTerminalError)
                && PlaybackUiPolicy.canStart(visible, backgroundAudioActive,
                userPaused, interruptedByAudio, true);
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
    private final PlaybackUiPolicy.TapSequence taps = new PlaybackUiPolicy.TapSequence();
    private long playReqSeq = 0L;
    private WebViewSniffer.CancelHandle activePlayCancel;
    private ArrayList<Models.QualityVariant> currentVariants = new ArrayList<>();
    private ArrayList<Models.SubtitleItem> currentSubtitles = new ArrayList<>();
    private final PlaybackUiPolicy.CenterBanner centerBanner = new PlaybackUiPolicy.CenterBanner();
    private final Runnable hideCenterBannerTask = this::hideCenterBannerAfterDelay;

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
    private boolean becomingNoisyRegistered;
    private boolean backgroundAudioActive, userPaused, interruptedByAudio, pausedByAudioFocus;
    private final androidx.activity.result.ActivityResultLauncher<String> notifications =
            registerForActivityResult(new androidx.activity.result.contract.ActivityResultContracts.RequestPermission(),
                    granted -> {
                        if (!granted) Toast.makeText(this, "可在系统设置开启通知以显示后台播放控制条", Toast.LENGTH_LONG).show();
                    });
    private final PlaybackFocus focus = new PlaybackFocus(new PlaybackFocus.Host() {
        @Override public void pauseForLoss() {
            if (!acceptsAudioInterruption()) return;
            pausedByAudioFocus = focus.waiting() && !userPaused;
            interruptedByAudio = true;
            pauseOutput();
        }
        @Override public void resumeAfterGain() {
            if (!acceptsAudioInterruption()) return;
            if (!pausedByAudioFocus || userPaused || isFinishing()) return;
            interruptedByAudio = pausedByAudioFocus = false;
            startOutput();
        }
        @Override public void duck(boolean enabled) {
            if (!acceptsAudioInterruption()) return;
            float volume = focus.effectiveVolume();
            if (player != null) player.setVolume(volume);
            if (systemPlayer != null && hasPreparedCurrent) systemPlayer.setVolume(volume, volume);
        }
    });

    private final BroadcastReceiver becomingNoisyReceiver = new BroadcastReceiver() {
        @Override
        public void onReceive(Context context, Intent intent) {
            if (acceptsAudioInterruption() && intent != null && AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                pausedByLifecycle = false;
                pauseForAudioInterruption();
                showCenterBanner("耳机已拔出，播放已暂停");
                hideCenterBannerDelayed();
            }
        }
    };

    private final Runnable hideOsdTask = () -> {
        if (activeModalOverlay == null) {
            setOsdVisible(false);
        }
    };
    private Runnable pendingSingleTapTask;

    private void cancelStageTaps() {
        taps.cancel();
        if (pendingSingleTapTask != null) handler.removeCallbacks(pendingSingleTapTask);
        pendingSingleTapTask = null;
    }

    private final Runnable hold2xTask = () -> {
        cancelStageTaps();
        if (gestureMode == 0 && isActivePlaying()) {
            gestureMode = 4;
            float holdSpeed = PlaybackUiPolicy.holdSpeed(currentSpeed);
            applyActiveSpeed(holdSpeed);
            showCenterBanner(String.format(Locale.US, "%.1fx 倍速播放中", holdSpeed));
        }
    };
    private final Runnable tickTask = new Runnable() {
        @Override
        public void run() {
            if (hasActivePlayer() && !systemState.terminal()) {
                long pos = getActivePositionMs();
                long dur = getActiveDurationMs();
                long tickStream = streamSessionSeq;
                applyIntroOutroSkip(pos, dur);
                if (tickStream != streamSessionSeq) return;
                renderExternalSubtitleAt(pos);
                if (danmakuView != null) {
                    danmakuView.syncMediaTime(pos, isActivePlaying(), currentSpeed);
                }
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
        launch(ctx, detail, lineIdx, epIdx, startPosMs, preUrl, preHeaders, preVariants, preSubtitles, null, returnToDetailAllowed);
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
            ArrayList<Models.DanmakuItem> preDanmaku,
            boolean returnToDetailAllowed) {
        Intent it = new Intent(ctx, PlayerActivity.class);
        it.putExtra(EXTRA_DETAIL, detail);
        it.putExtra(EXTRA_LINE_INDEX, lineIdx);
        it.putExtra(EXTRA_EPISODE_INDEX, epIdx);
        it.putExtra(EXTRA_START_POS, startPosMs);
        it.putExtra(EXTRA_RETURN_TO_DETAIL, returnToDetailAllowed);
        if (preUrl != null && detail != null) it.putExtra(EXTRA_PRE_URL, preUrl)
                .putExtra(PRE_SITE, detail.siteKey).putExtra(PRE_VOD, detail.vodId)
                .putExtra(PRE_LINE, lineIdx).putExtra(PRE_EP, epIdx);
        if (preHeaders != null) it.putExtra(EXTRA_PRE_HEADERS, preHeaders);
        if (preVariants != null && !preVariants.isEmpty()) it.putExtra(EXTRA_PRE_VARIANTS, preVariants);
        if (preSubtitles != null && !preSubtitles.isEmpty()) it.putExtra(EXTRA_PRE_SUBTITLES, preSubtitles);
        if (preDanmaku != null && !preDanmaku.isEmpty()) it.putExtra(EXTRA_PRE_DANMAKU, preDanmaku);
        ctx.startActivity(it);
    }

    @SuppressWarnings("unchecked")
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Theme.setupEdgeToEdge(this);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        // H11: Deterministic initial landscape side on phones so the first 180° flip ALWAYS turns to the opposite side.
        setRequestedOrientation(BuildConfig.IS_TV
                ? ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                : ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        reverseLandscape = false;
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
                // HIG-36: Single-layer predictable Back (QR -> Modal -> HUD -> Exit cleanly)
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
                finishWithOptionalHandoff();
            }
        });

        playerEngine = ExoPlayerHolder.loadPreferredEngine(this);
        decoderMode = ExoPlayerHolder.loadPreferredDecoder(this);
        subtitleStyle = ExoPlayerHolder.loadSubtitleStyle(this);
        autoPipEnabled = ExoPlayerHolder.loadAutoPipEnabled(this);
        backgroundPlaybackEnabled = ExoPlayerHolder.loadBackgroundPlaybackEnabled(this);
        leaveBehavior = ExoPlayerHolder.loadLeaveBehavior(this);

        if (Build.VERSION.SDK_INT >= 21) {
            if (!BuildConfig.IS_TV && Build.VERSION.SDK_INT >= 26) {
                ContextCompat.registerReceiver(this, pipActionReceiver, new IntentFilter(ACTION_PIP_CONTROL),
                        ContextCompat.RECEIVER_NOT_EXPORTED);
            }
            ContextCompat.registerReceiver(this, pipActionReceiver, PlaybackBackgroundService.controlFilter(),
                    ContextCompat.RECEIVER_NOT_EXPORTED);
            pipReceiverRegistered = true;
        }

        audioManager = (AudioManager) getSystemService(AUDIO_SERVICE);
        if (audioManager != null) {
            maxAudioVol = Math.max(1, audioManager.getStreamMaxVolume(AudioManager.STREAM_MUSIC));
            try {
                ContextCompat.registerReceiver(this, becomingNoisyReceiver,
                        new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                        ContextCompat.RECEIVER_NOT_EXPORTED);
                becomingNoisyRegistered = true;
            } catch (Throwable ignored) {
            }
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
        ArrayList<Models.DanmakuItem> preDanmaku =
                (ArrayList<Models.DanmakuItem>) getIntent().getSerializableExtra(EXTRA_PRE_DANMAKU);

        if (getIntent().getBooleanExtra(EXTRA_EXPAND_ACTIVE_PIP, false)) {
            finish();
            return;
        }
        if (detail == null || detail.playLines.isEmpty()) {
            Toast.makeText(this, "当前影片暂无可播放剧集", Toast.LENGTH_SHORT).show();
            finish();
            return;
        }
        if (lineIndex >= detail.playLines.size()) lineIndex = 0;
        if (episodeIndex >= detail.playLines.get(lineIndex).episodes.size()) episodeIndex = 0;
        resetEpisodeSkipState();
        if (!validPreview(getIntent())) {
            preUrl = null;
            preHeaders = null;
            preVariants = null;
            preSubtitles = null;
            preDanmaku = null;
        }
        if (preVariants != null) currentVariants = new ArrayList<>(preVariants);
        if (preSubtitles != null) currentSubtitles = new ArrayList<>(preSubtitles);
        if (preDanmaku != null) currentDanmakuTracks = new ArrayList<>(preDanmaku);

        buildUi();

        // Apple TV / Infuse-style 0ms seamless handoff: reuse the live ExoPlayer from DetailActivity!
        ActivePlaybackSession claimed = (playerEngine == ExoPlayerHolder.ENGINE_EXO)
                ? ActivePlaybackSession.get().claimForPlayer(
                        playerOwnerToken, playerDetachCallback,
                        detail.siteKey, detail.vodId, lineIndex, episodeIndex, decoderMode)
                : null;
        if (claimed != null && claimed.getPlayer() != null) {
            attachClaimedExoSession(claimed);
            ActivePlaybackSession.get().setBackgroundPlaybackAllowed(playerOwnerToken, backgroundAudioActive);
            return;
        }

        if (preUrl != null && !preUrl.trim().isEmpty()) {
            currentResolvedUrl = preUrl.trim();
            currentHeaders = PlaybackUiPolicy.copyHeaders(preHeaders);
            if (showAuthorizationIfNeeded(pendingResumeMs)) return;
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
        playerView = (PlayerView) getLayoutInflater().inflate(
                dev.dragonfly.android.R.layout.dragonfly_player_view, root, false);
        playerView.setUseController(false);
        playerView.setKeepScreenOn(true);
        // TextureView keeps the decoded frame attached while Android morphs the Activity
        // into/out of PiP. The old default SurfaceView could be detached during the resize,
        // leaving the system PiP container as a black rounded rectangle.
        playerView.setBackgroundColor(Color.TRANSPARENT);
        playerView.setKeepContentOnPlayerReset(true);
        playerView.setShutterBackgroundColor(Color.TRANSPARENT);
        ExoPlayerHolder.applySubtitleStyle(playerView.getSubtitleView(), subtitleStyle, BuildConfig.IS_TV);
        playerView.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or2, ob) -> {
            if (l != ol || t != ot || r != or2 || b != ob) {
                updatePipParams();
            }
        });
        root.addView(playerView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // 2. Android System MediaPlayer SurfaceView (shown when user picks "系统原生")
        systemSurfaceView = new SurfaceView(this);
        systemSurfaceView.setVisibility(View.GONE);
        systemSurfaceView.getHolder().addCallback(new SurfaceHolder.Callback() {
            @Override
            public void surfaceCreated(@NonNull SurfaceHolder holder) {
                systemSurfaceReady = true;
                if (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemPlayer != null) {
                    try {
                        // PiP and rotation may recreate the SurfaceView. Keep the MediaPlayer
                        // instance and only rebind its output surface to avoid a black reload.
                        systemPlayer.setDisplay(holder);
                        if (systemPlayer.isPlaying()) {
                            // Rebinding a recreated Surface must also discard any temporary
                            // long-press speed that was active before the interruption.
                            applyActiveSpeed(currentSpeed);
                            pendingBaseSpeedReapply = false;
                        }
                        updatePipParams();
                    } catch (IllegalStateException ignored) {
                    }
                }
            }

            @Override
            public void surfaceChanged(@NonNull SurfaceHolder holder, int format, int width, int height) {
            }

            @Override
            public void surfaceDestroyed(@NonNull SurfaceHolder holder) {
                systemSurfaceReady = false;
                if (systemPlayer != null) {
                    try {
                        systemPlayer.setDisplay(null);
                    } catch (Throwable ignored) {
                    }
                }
            }
        });
        root.addView(systemSurfaceView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER));

        // 2.5 Native 60fps Canvas Danmaku overlay (rendered below subtitles & OSD)
        danmakuView = new DanmakuOverlayView(this, BuildConfig.IS_TV);
        root.addView(danmakuView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Subtitle overlay for System MediaPlayer timed-text tracks
        systemSubtitleView = new TextView(this);
        systemSubtitleView.setGravity(Gravity.CENTER);
        systemSubtitleView.setPadding(Theme.dp(this, 14), Theme.dp(this, 6), Theme.dp(this, 14), Theme.dp(this, 6));
        systemSubtitleView.setVisibility(View.GONE);
        FrameLayout.LayoutParams sysSubLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        sysSubLp.bottomMargin = Theme.dp(this, subtitleStyle.bottomMarginDp(BuildConfig.IS_TV));
        sysSubLp.leftMargin = Theme.dp(this, 32);
        sysSubLp.rightMargin = Theme.dp(this, 32);
        root.addView(systemSubtitleView, sysSubLp);

        // Decoupled high-contrast overlay for external SRT / VTT / ASS subtitles (0ms instant switch!)
        externalSubtitleView = new TextView(this);
        externalSubtitleView.setGravity(Gravity.CENTER);
        externalSubtitleView.setPadding(Theme.dp(this, 14), Theme.dp(this, 6), Theme.dp(this, 14), Theme.dp(this, 6));
        externalSubtitleView.setVisibility(View.GONE);
        FrameLayout.LayoutParams extSubLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        extSubLp.bottomMargin = Theme.dp(this, subtitleStyle.bottomMarginDp(BuildConfig.IS_TV));
        extSubLp.leftMargin = Theme.dp(this, 32);
        extSubLp.rightMargin = Theme.dp(this, 32);
        root.addView(externalSubtitleView, extSubLp);
        applyAllSubtitleStyles();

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

        // Full OSD overlay container (holds Top/Bottom HUD + Left Lock & Right PiP side controls!)
        FrameLayout osdContainer = new FrameLayout(this);
        osdRoot = osdContainer;

        LinearLayout osd = new LinearLayout(this);
        osd.setOrientation(LinearLayout.VERTICAL);

        // Top Bar (Apple TV floating translucent pill, HIG-15 TV 5% overscan safe area)
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        Theme.applyTopInsetPadding(topBar,
                BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 18,
                BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 10,
                BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 18,
                8);

        LinearLayout leftPill = new LinearLayout(this);
        leftPill.setOrientation(LinearLayout.HORIZONTAL);
        leftPill.setGravity(Gravity.CENTER_VERTICAL);
        leftPill.setBackground(Theme.roundedRect(0x620C101A, 0x36FFFFFF, 0.75f, 22f, this));
        leftPill.setPadding(Theme.dp(this, 4), Theme.dp(this, 4), Theme.dp(this, 14), Theme.dp(this, 4));

        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, 0x22FFFFFF, "返回");
        if (BuildConfig.IS_TV) backBtn.setFocusable(false);
        backBtn.setOnClickListener(v -> finishWithOptionalHandoff());
        int backSizeDp = BuildConfig.IS_TV ? 42 : 48;
        leftPill.addView(backBtn, new LinearLayout.LayoutParams(Theme.dp(this, backSizeDp), Theme.dp(this, backSizeDp)));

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
            LinearLayout rightPill = new LinearLayout(this);
            rightPill.setOrientation(LinearLayout.HORIZONTAL);
            rightPill.setGravity(Gravity.CENTER_VERTICAL);
            rightPill.setBackground(Theme.roundedRect(0x700C101A, 0x36FFFFFF, 0.75f, 24f, this));
            rightPill.setPadding(Theme.dp(this, 2), Theme.dp(this, 2), Theme.dp(this, 2), Theme.dp(this, 2));
            ImageView flipBtn = Theme.makeIconButton(
                    this, Icons.Name.REFRESH, Theme.TEXT_PRIMARY, 0x00000000, "翻转横屏方向");
            flipBtn.setOnClickListener(v -> {
                // H11: Resolve both natural-portrait (90<->270) and natural-landscape (0<->180) axes,
                // request the opposite deterministic side, and confirm a 180-degree change from TWO real
                // display readings before announcing!
                final int prevRot = getCurrentDisplayRotation();
                boolean currentlyRev = (prevRot != ROTATION_UNKNOWN)
                        ? isReverseLandscapeRotation(prevRot)
                        : reverseLandscape;
                reverseLandscape = !currentlyRev;
                setRequestedOrientation(reverseLandscape
                        ? ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
                        : ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
                handler.postDelayed(() -> {
                    if (isFinishing() || isDestroyed()) return;
                    int newRot = getCurrentDisplayRotation();
                    if (prevRot != ROTATION_UNKNOWN
                            && newRot != ROTATION_UNKNOWN
                            && Math.abs(newRot - prevRot) == 2) {
                        reverseLandscape = isReverseLandscapeRotation(newRot);
                        Toast.makeText(PlayerActivity.this, "已翻转横屏方向", Toast.LENGTH_SHORT).show();
                    }
                }, 260L);
                scheduleHideOsd();
            });
            // M05: Minimum 48dp touch target for Android accessibility guidelines
            rightPill.addView(flipBtn, new LinearLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48)));
            topBar.addView(rightPill);
        }

        osd.addView(topBar, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        View midSpacer = new View(this);
        midSpacer.setClickable(false);
        osd.addView(midSpacer, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        // Bottom Floating Translucent Liquid Glass Capsule Dock
        FrameLayout bottomHost = new FrameLayout(this);
        Theme.applyBottomInsetPadding(bottomHost,
                BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 16,
                4,
                BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 16,
                BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 12,
                false);

        LinearLayout bottomBar = new LinearLayout(this);
        bottomBarRef = bottomBar;
        bottomBar.setOrientation(LinearLayout.VERTICAL);
        bottomBar.setBackground(Theme.roundedRect(0x740C101A, 0x38FFFFFF, 0.85f, 24f, this));
        bottomBar.setPadding(Theme.dp(this, 14), Theme.dp(this, 8), Theme.dp(this, 14), Theme.dp(this, 8));
        // HIG-41 & HIG-86: Recompute subtitle lift & danmaku bottom exclusion whenever bottom HUD lays out!
        bottomHost.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or2, ob) -> {
            if ((b - t) != (ob - ot)) {
                updateSubtitleAndDanmakuBounds();
            }
        });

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
        seekBar.setContentDescription("播放进度条");
        // HIG-80: Consistent second-based step instead of 2.5% of duration; intercept TV D-Pad Left/Right!
        seekBar.setKeyProgressIncrement(10);
        if (BuildConfig.IS_TV) {
            seekBar.setBackground(Theme.focusableCardBg(this, 0x00000000, false, 8f));
            seekBar.setPadding(Theme.dp(this, 8), Theme.dp(this, 6), Theme.dp(this, 8), Theme.dp(this, 6));
            seekBar.setOnKeyListener((v, keyCode, event) -> {
                if (event.getAction() == KeyEvent.ACTION_DOWN && hasActivePlayer()) {
                    if (keyCode == KeyEvent.KEYCODE_DPAD_LEFT) {
                        stepTvAccumulativeSeek(-15_000L);
                        scheduleHideOsd();
                        return true;
                    }
                    if (keyCode == KeyEvent.KEYCODE_DPAD_RIGHT) {
                        stepTvAccumulativeSeek(30_000L);
                        scheduleHideOsd();
                        return true;
                    }
                }
                return false;
            });
        }
        seekBar.setOnSeekBarChangeListener(new SeekBar.OnSeekBarChangeListener() {
            @Override
            public void onProgressChanged(SeekBar sb, int progress, boolean fromUser) {
                if (fromUser && restoreTerminalSeek()) return;
                if (fromUser && hasActivePlayer()) {
                    long dur = getActiveDurationMs();
                    if (dur > 0) {
                        long target = (dur * progress) / 1000L;
                        timePosView.setText(Models.formatDuration(target));
                        // HIG-80: Commit non-touch adjustments (both TV D-Pad & Mobile TalkBack/Accessibility!)
                        if (!userSeeking) {
                            tvSeekAccumTargetMs = target;
                            tvSeekPending = true;
                            showSeekBanner("跳转 · " + Models.formatDuration(target)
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
                if (restoreTerminalSeek()) return;
                userSeeking = true;
                handler.removeCallbacks(hideOsdTask);
            }

            @Override
            public void onStopTrackingTouch(SeekBar sb) {
                if (restoreTerminalSeek()) return;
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

        lineBtn = Theme.makeChipButton(this, "换线路", false);
        lineBtn.setVisibility(detail != null && detail.playLines.size() > 1 ? View.VISIBLE : View.GONE);
        lineBtn.setOnClickListener(v -> showLinePicker(lineBtn));
        addActionBtn(actions, lineBtn);

        subtitleBtn = Theme.makeChipButton(this, "字幕", false);
        subtitleBtn.setOnClickListener(v -> showSubtitlePicker(subtitleBtn));
        addActionBtn(actions, subtitleBtn);

        danmakuBtn = Theme.makeChipButton(this, "弹幕", false);
        danmakuBtn.setOnClickListener(v -> showDanmakuPanel(danmakuBtn));
        addActionBtn(actions, danmakuBtn);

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

        osdContainer.addView(osd, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Landscape Left/Right Side Controls (unified Lock/Unlock position on Left, PiP symmetric on Right, 48dp HIG-34!)
        if (!BuildConfig.IS_TV) {
            final int sideMarginBase = Theme.dp(this, 20);
            final int sideBtnSize = Theme.dp(this, 48);

            // LEFT vertical-center: Lock button (exact same position & size as Unlock button!)
            sideLockBtn = Theme.makeIconButton(this, Icons.Name.LOCK, Theme.TEXT_PRIMARY, 0x990C101A, "锁定屏幕");
            sideLockBtn.setOnClickListener(v -> setScreenLocked(true));
            FrameLayout.LayoutParams lockLp = new FrameLayout.LayoutParams(
                    sideBtnSize, sideBtnSize, Gravity.START | Gravity.CENTER_VERTICAL);
            lockLp.leftMargin = sideMarginBase;
            osdContainer.addView(sideLockBtn, lockLp);
            ViewCompat.setOnApplyWindowInsetsListener(sideLockBtn, (v, insets) -> {
                Insets cut = insets.getInsets(WindowInsetsCompat.Type.displayCutout() | WindowInsetsCompat.Type.systemBars());
                FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) v.getLayoutParams();
                if (lp != null && lp.leftMargin != sideMarginBase + cut.left) {
                    lp.leftMargin = sideMarginBase + cut.left;
                    v.setLayoutParams(lp);
                }
                return insets;
            });

            // RIGHT vertical-center: PiP button (symmetric with Left Lock button!)
            if (isPipSupported()) {
                sidePipBtn = Theme.makeIconButton(this, Icons.Name.PIP, Theme.TEXT_PRIMARY, 0x990C101A, "画中画");
                sidePipBtn.setOnClickListener(v -> enterPipNow());
                FrameLayout.LayoutParams pipLp = new FrameLayout.LayoutParams(
                        sideBtnSize, sideBtnSize, Gravity.END | Gravity.CENTER_VERTICAL);
                pipLp.rightMargin = sideMarginBase;
                osdContainer.addView(sidePipBtn, pipLp);
                ViewCompat.setOnApplyWindowInsetsListener(sidePipBtn, (v, insets) -> {
                    Insets cut = insets.getInsets(WindowInsetsCompat.Type.displayCutout() | WindowInsetsCompat.Type.systemBars());
                    FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) v.getLayoutParams();
                    if (lp != null && lp.rightMargin != sideMarginBase + cut.right) {
                        lp.rightMargin = sideMarginBase + cut.right;
                        v.setLayoutParams(lp);
                    }
                    return insets;
                });
            }
        }

        root.addView(osdContainer, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        if (!BuildConfig.IS_TV) {
            // LEFT vertical-center: Unlock button at the EXACT SAME coordinates as sideLockBtn!
            unlockFloatingBtn = Theme.makeIconButton(this, Icons.Name.UNLOCK, Theme.ACCENT_AMBER, 0xCC0D111A, "解锁屏幕");
            unlockFloatingBtn.setVisibility(View.GONE);
            unlockFloatingBtn.setOnClickListener(v -> setScreenLocked(false));
            FrameLayout.LayoutParams uLp = new FrameLayout.LayoutParams(Theme.dp(this, 48), Theme.dp(this, 48), Gravity.START | Gravity.CENTER_VERTICAL);
            final int baseLeft = Theme.dp(this, 20);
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
        updateDanmakuBtnVisual();
        if (BuildConfig.IS_TV && playPauseBtn != null) {
            playPauseBtn.requestFocus();
        }
        scheduleHideOsd();
        updatePipParams();
    }

    @SuppressWarnings("unchecked")
    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (intent == null) return;
        Models.VodDetailItem nextDetail =
                (Models.VodDetailItem) intent.getSerializableExtra(EXTRA_DETAIL);
        if (nextDetail == null || nextDetail.playLines.isEmpty()) return;
        if (!pipTransitionRequested && !(Build.VERSION.SDK_INT >= 24 && isInPictureInPictureMode())) {
            clearPipWindow();
            wasInPipMode = false;
        }
        if (intent.getBooleanExtra(EXTRA_EXPAND_ACTIVE_PIP, false)) {
            if (detail != null && TextUtils.equals(detail.siteKey, nextDetail.siteKey)
                    && TextUtils.equals(detail.vodId, nextDetail.vodId)) {
                returnToDetailAllowed = true;
                updateEpisodeControlVisibility();
            }
            return;
        }
        int nextLine = Math.max(0, intent.getIntExtra(EXTRA_LINE_INDEX, 0));
        int nextEpisode = Math.max(0, intent.getIntExtra(EXTRA_EPISODE_INDEX, 0));
        if (nextLine >= nextDetail.playLines.size()) nextLine = 0;
        if (nextEpisode >= nextDetail.playLines.get(nextLine).episodes.size()) nextEpisode = 0;
        boolean same = detail != null
                && TextUtils.equals(detail.siteKey, nextDetail.siteKey)
                && TextUtils.equals(detail.vodId, nextDetail.vodId)
                && lineIndex == nextLine
                && episodeIndex == nextEpisode;
        setIntent(intent);
        if (same) {
            returnToDetailAllowed = intent.getBooleanExtra(EXTRA_RETURN_TO_DETAIL, returnToDetailAllowed);
            pipTransitionRequested = false;
            boolean stillInPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
            if (!stillInPip) {
                wasInPipMode = false;
                ActivePlaybackSession.get().setPipActive(playerOwnerToken, false);
                setOsdVisible(true);
            }
            if (pausedByLifecycle && hasActivePlayer()) startOutput();
            updateEpisodeControlVisibility();
            updateSubtitleBtnVisual();
            updateDanmakuBtnVisual();
            return;
        }

        // singleTask prevents duplicate fullscreen/PiP Activities. A new launch replaces the
        // current stream through the same state machine instead of leaving two surfaces alive.
        cancelPlaybackWork();
        releasePlayer(false);
        resetPerStreamFallbackFlags();
        userPaused = pausedByLifecycle = false;
        detail = nextDetail;
        lineIndex = nextLine;
        episodeIndex = nextEpisode;
        resetEpisodeSkipState();
        pendingResumeMs = Math.max(0L, intent.getLongExtra(EXTRA_START_POS, 0L));
        returnToDetailAllowed = intent.getBooleanExtra(EXTRA_RETURN_TO_DETAIL, false);
        currentResolvedUrl = "";
        currentHeaders = new HashMap<>();
        currentVariants = new ArrayList<>();
        currentSubtitles = new ArrayList<>();
        currentDanmakuTracks = new ArrayList<>();
        activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_AUTO;
        userDisabledSubtitles = false;
        activeDanmakuIdx = -1;
        subtitleOffsetMs = 0L;
        String preUrl = intent.getStringExtra(EXTRA_PRE_URL);
        HashMap<String, String> preHeaders =
                (HashMap<String, String>) intent.getSerializableExtra(EXTRA_PRE_HEADERS);
        ArrayList<Models.QualityVariant> preVariants =
                (ArrayList<Models.QualityVariant>) intent.getSerializableExtra(EXTRA_PRE_VARIANTS);
        ArrayList<Models.SubtitleItem> preSubs =
                (ArrayList<Models.SubtitleItem>) intent.getSerializableExtra(EXTRA_PRE_SUBTITLES);
        ArrayList<Models.DanmakuItem> preDm =
                (ArrayList<Models.DanmakuItem>) intent.getSerializableExtra(EXTRA_PRE_DANMAKU);
        if (preVariants != null) currentVariants = new ArrayList<>(preVariants);
        if (!validPreview(intent)) {
            preUrl = null;
            preHeaders = null;
            preVariants = null;
            preSubs = null;
            preDm = null;
            currentVariants.clear();
        }
        if (preSubs != null) currentSubtitles = new ArrayList<>(preSubs);
        if (preDm != null) currentDanmakuTracks = new ArrayList<>(preDm);
        if (titleView != null) titleView.setText(detail.title);
        if (subtitleView != null) subtitleView.setText(currentEpisodeLabel());
        updateEpisodeControlVisibility();
        updateSubtitleBtnVisual();
        updateDanmakuBtnVisual();
        ActivePlaybackSession claimed = playerEngine == ExoPlayerHolder.ENGINE_EXO
                ? ActivePlaybackSession.get().claimForPlayer(
                playerOwnerToken, playerDetachCallback, detail.siteKey, detail.vodId,
                lineIndex, episodeIndex, decoderMode) : null;
        if (claimed != null && claimed.getPlayer() != null) {
            attachClaimedExoSession(claimed);
            ActivePlaybackSession.get().setBackgroundPlaybackAllowed(playerOwnerToken, backgroundAudioActive);
            return;
        }
        if (preUrl != null && !preUrl.trim().isEmpty()) {
            currentResolvedUrl = preUrl.trim();
            currentHeaders = PlaybackUiPolicy.copyHeaders(preHeaders);
            if (showAuthorizationIfNeeded(pendingResumeMs)) return;
            startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, pendingResumeMs);
        } else {
            resolveAndPlayCurrent(pendingResumeMs);
        }
    }

    private void updateEpisodeControlVisibility() {
        if (detail == null || detail.playLines.isEmpty() || lineIndex >= detail.playLines.size()) return;
        Models.PlayLine line = detail.playLines.get(lineIndex);
        boolean multiEp = line.episodes.size() > 1;
        if (prevEpBtn != null) prevEpBtn.setVisibility(BuildConfig.IS_TV && multiEp ? View.VISIBLE : View.GONE);
        if (nextEpBtn != null) nextEpBtn.setVisibility(multiEp ? View.VISIBLE : View.GONE);
        if (epPickerBtn != null) epPickerBtn.setVisibility(multiEp ? View.VISIBLE : View.GONE);
        if (lineBtn != null) lineBtn.setVisibility(detail.playLines.size() > 1 ? View.VISIBLE : View.GONE);
        if (qualityBtn != null) {
            qualityBtn.setVisibility(currentVariants.size() > 1 ? View.VISIBLE : View.GONE);
            if (!currentVariants.isEmpty()) qualityBtn.setText(currentVariants.get(0).label);
        }
        updateActionRowFocusChain();
        updatePipParams();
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

    private void applyAllSubtitleStyles() {
        ExoPlayerHolder.applySubtitleStyle(playerView != null ? playerView.getSubtitleView() : null, subtitleStyle, BuildConfig.IS_TV);
        ExoPlayerHolder.applyExternalSubtitleStyle(systemSubtitleView, subtitleStyle, BuildConfig.IS_TV);
        ExoPlayerHolder.applyExternalSubtitleStyle(externalSubtitleView, subtitleStyle, BuildConfig.IS_TV);
        updateSubtitleAndDanmakuBounds();
    }

    /**
     * HIG-41 & HIG-86: Measures the actual rendered bottom HUD height and lifts embedded & external
     * subtitles plus the danmaku bottom exclusion zone dynamically when OSD is visible, restoring cleanly on hide.
     */
    private void updateSubtitleAndDanmakuBounds() {
        int baseBottomPx = Theme.dp(this, subtitleStyle.bottomMarginDp(BuildConfig.IS_TV));
        int hudLiftPx = 0;
        if (osdVisible && bottomBarRef != null) {
            View parent = (View) bottomBarRef.getParent();
            int dockHeight = parent != null && parent.getHeight() > 0 ? parent.getHeight() : bottomBarRef.getHeight();
            if (dockHeight <= 0) {
                dockHeight = Theme.dp(this, BuildConfig.IS_TV ? 132 : 116);
            }
            hudLiftPx = dockHeight + Theme.dp(this, 10);
        }
        int effectiveBottomPx = Math.max(baseBottomPx, hudLiftPx);

        if (externalSubtitleView != null && externalSubtitleView.getLayoutParams() instanceof FrameLayout.LayoutParams) {
            FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) externalSubtitleView.getLayoutParams();
            if (lp.bottomMargin != effectiveBottomPx) {
                lp.bottomMargin = effectiveBottomPx;
                externalSubtitleView.setLayoutParams(lp);
            }
        }
        if (systemSubtitleView != null && systemSubtitleView.getLayoutParams() instanceof FrameLayout.LayoutParams) {
            FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) systemSubtitleView.getLayoutParams();
            if (lp.bottomMargin != effectiveBottomPx) {
                lp.bottomMargin = effectiveBottomPx;
                systemSubtitleView.setLayoutParams(lp);
            }
        }
        if (playerView != null && playerView.getSubtitleView() != null) {
            View subView = playerView.getSubtitleView();
            if (subView.getPaddingBottom() != effectiveBottomPx) {
                subView.setPadding(subView.getPaddingLeft(), subView.getPaddingTop(),
                        subView.getPaddingRight(), effectiveBottomPx);
            }
        }
        if (danmakuView != null) {
            // Reserve space for both HUD and rendered subtitles so bottom danmaku never collides!
            int subReserve = effectiveBottomPx + Theme.dp(this, BuildConfig.IS_TV ? 48 : 38);
            danmakuView.setBottomExclusionPx(subReserve);
        }
    }

    private void applySystemSubtitleSize() {
        applyAllSubtitleStyles();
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

    /** H12: Cancels all pending online subtitle searches/resolutions, bumps stream generation,
     * and dismisses any stale online subtitle search pane so auto-advance never leaves old hits clickable! */
    private void invalidateOnlineSubtitleWork() {
        streamSessionSeq++;
        onlineSubSearchSeq++;
        subtitleSelectionSeq++;
        if (activeOnlineSubSearch != null) {
            activeOnlineSubSearch.cancel();
            activeOnlineSubSearch = null;
        }
        if (activeOnlineSubResolve != null) {
            activeOnlineSubResolve.cancel();
            activeOnlineSubResolve = null;
        }
        if (activeOnlineSubDialog != null) {
            try {
                if (activeOnlineSubDialog.isShowing()) {
                    activeOnlineSubDialog.dismiss();
                }
            } catch (Throwable ignored) {
            }
            activeOnlineSubDialog = null;
        }
        if (activeModalOverlay != null && activeModalOverlay == onlineSubOverlayRef) {
            dismissTvModalPanel(false);
        }
        onlineSubOverlayRef = null;
    }

    private boolean isNaturalLandscapeDevice(int rotation) {
        int w = getResources().getDisplayMetrics().widthPixels;
        int h = getResources().getDisplayMetrics().heightPixels;
        boolean upright = (rotation == Surface.ROTATION_0 || rotation == Surface.ROTATION_180);
        return upright ? (w > h) : (h > w);
    }

    private boolean isReverseLandscapeRotation(int rotation) {
        if (rotation == ROTATION_UNKNOWN) return reverseLandscape;
        if (isNaturalLandscapeDevice(rotation)) {
            return rotation == Surface.ROTATION_180;
        }
        return rotation == Surface.ROTATION_270;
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
        // H11: Represent unavailable display readings explicitly — never synthesize angles from state!
        return ROTATION_UNKNOWN;
    }

    private void resolveAndPlayCurrent(long resumePosMs) {
        cancelPlaybackWork();
        updateEpisodeControlVisibility();
        updateBackgroundNotification();
        invalidateOnlineSubtitleWork();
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
                currentHeaders = PlaybackUiPolicy.copyHeaders(data.headers);
                currentVariants = data.variants != null ? new ArrayList<>(data.variants) : new ArrayList<>();
                currentSubtitles = data.subtitles != null ? new ArrayList<>(data.subtitles) : new ArrayList<>();
                currentDanmakuTracks = data.danmakuTracks != null ? new ArrayList<>(data.danmakuTracks) : new ArrayList<>();
                clearExternalSubtitle(true);
                clearDanmaku(true);
                if (showAuthorizationIfNeeded(resumePosMs)) return;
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
                finishOutput();
                showCenterBanner("解析失败：" + message);
                Toast.makeText(PlayerActivity.this, "解析失败，可点击「换线路」尝试其他源", Toast.LENGTH_LONG).show();
                setOsdVisible(true);
            }
        });
    }

    private boolean showAuthorizationIfNeeded(long resumeMs) {
        if (!ImageHelper.looksLikeQrImageUrl(currentResolvedUrl)) return false;
        finishOutput();
        hideLoadingSpinnerNow();
        hideCenterBanner();
        showCenteredQrOverlay(currentResolvedUrl, currentHeaders, "网盘扫码授权",
                "请使用对应网盘 App 扫描二维码，授权完成后点击下方按钮重新加载", resumeMs);
        return true;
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
        bindHistoryToCurrentStream();
        currentResolvedUrl = claimed.getResolvedUrl();
        currentHeaders = claimed.getHeadersCopy();
        forceLocalProxy = claimed.isForceLocalProxy();
        decoderMode = claimed.getDecoderMode();
        currentVariants = claimed.getVariantsCopy();
        currentSubtitles = claimed.getSubtitlesCopy();
        currentDanmakuTracks = claimed.getDanmakuTracksCopy();
        // M07: Preserve selected danmaku track identity across handoff (do not blindly reset to index 0)
        int restoredDmIdx = claimed.getActiveDanmakuIdx();
        String restoredDmUrl = claimed.getActiveDanmakuUrl();
        if (restoredDmUrl != null && !restoredDmUrl.isEmpty()) {
            for (int i = 0; i < currentDanmakuTracks.size(); i++) {
                Models.DanmakuItem d = currentDanmakuTracks.get(i);
                if (d != null && restoredDmUrl.equals(d.url)) {
                    restoredDmIdx = i;
                    break;
                }
            }
        }
        activeDanmakuIdx = (restoredDmIdx >= 0 && restoredDmIdx < currentDanmakuTracks.size())
                ? restoredDmIdx
                : -1;
        activeExternalSubIdx = claimed.getActiveExternalSubIdx();
        userDisabledSubtitles = claimed.isUserDisabledSubtitles();
        // M08: Restore external subtitle timing offset across handoff
        subtitleOffsetMs = claimed.getSubtitleOffsetMs();

        if (qualityBtn != null && currentVariants.size() > 1) {
            qualityBtn.setVisibility(View.VISIBLE);
            qualityBtn.setText(currentVariants.get(0).label);
            updateActionRowFocusChain();
        }
        updateEngineBtnVisual();

        player = claimed.getPlayer();
        exoTerminalError = false;
        int curState = player.getPlaybackState();
        boolean alreadyReady = claimed.isPrepared() || curState == Player.STATE_READY;
        hasPreparedCurrent = alreadyReady;
        startedCurrent = alreadyReady && player.isPlaying();
        pendingForegroundHandoff = !inForeground && player.getPlayWhenReady()
                && (curState == Player.STATE_READY || curState == Player.STATE_BUFFERING);
        systemSurfaceView.setVisibility(View.GONE);
        systemSubtitleView.setVisibility(View.GONE);
        playerView.setVisibility(View.VISIBLE);

        // startOutput restores the effective volume only after obtaining audio focus.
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
        if (curState == Player.STATE_ENDED) player.seekTo(0L);
        startOutput();
        syncPlayPauseLabel();

        applyInitialExternalSubtitleIfNeeded();
        loadInitialDanmakuIfNeeded();
        updateSubtitleBtnVisual();
        updateDanmakuBtnVisual();
        updatePipParams();
        if (alreadyReady) {
            prefetchNextEpisodeIfAvailable();
        }
        handler.removeCallbacks(tickTask);
        handler.post(tickTask);
        scheduleHideOsd();
        updatePipParams();
    }

    private void detachForcedFromSession() {
        cancelPlaybackWork();
        finishOutput();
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
            exoTerminalError = false;
        }
        pendingForegroundHandoff = hasPreparedCurrent = startedCurrent = false;
    }

    private void scheduleRetry(ExoPlayer bound, String url, HashMap<String, String> headers, long position) {
        final long seq = playReqSeq;
        if (pendingRetry != null) handler.removeCallbacks(pendingRetry);
        pendingRetry = () -> {
            if (!isFinishing() && PlaybackUiPolicy.currentRequest(seq, playReqSeq, bound, player)) {
                startExoPlayback(url, headers, position);
            }
        };
        handler.post(pendingRetry);
    }

    private void startExoPlayback(String url, HashMap<String, String> headers, long resumeMs) {
        exoTerminalError = false;
        terminalPositionMs = terminalDurationMs = 0L;
        releasePlayer(false);
        bindHistoryToCurrentStream();
        hasPreparedCurrent = false;
        systemSurfaceView.setVisibility(View.GONE);
        systemSubtitleView.setVisibility(View.GONE);
        playerView.setVisibility(View.VISIBLE);
        showLoadingSpinnerImmediate();

        player = ExoPlayerHolder.create(this, headers, decoderMode);
        player.setVolume(focus.effectiveVolume());
        String playFlag = (detail != null && lineIndex >= 0 && lineIndex < detail.playLines.size())
                ? detail.playLines.get(lineIndex).flag : "";
        if (!ActivePlaybackSession.get().register(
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
                userDisabledSubtitles)) {
            player.release();
            player = null;
            exoTerminalError = false;
            finishOutput();
            return;
        }
        ActivePlaybackSession.get().setBackgroundPlaybackAllowed(playerOwnerToken, backgroundAudioActive);

        ActivePlaybackSession.get().syncDanmakuTracks(playerOwnerToken, currentDanmakuTracks);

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
        startOutput();

        applyInitialExternalSubtitleIfNeeded();
        loadInitialDanmakuIfNeeded();
        updateDanmakuBtnVisual();
        updatePipParams();
        handler.removeCallbacks(tickTask);
        handler.post(tickTask);
        scheduleHideOsd();
        updatePipParams();
    }

    private void bindExoPlayerViewAndListener(
            ExoPlayer targetPlayer,
            String url,
            HashMap<String, String> headers,
            long fallbackRetryPosMs) {
        playerView.setPlayer(targetPlayer);
        playerView.setResizeMode(ExoPlayerHolder.videoScalingToResizeMode(scalingModeIdx));
        applyAllSubtitleStyles();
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
                if (player != targetPlayer) return;
                if (playbackState == Player.STATE_READY) {
                    hasPreparedCurrent = true;
                    ActivePlaybackSession.get().markPrepared(playerOwnerToken, true);
                    hideLoadingSpinnerNow();
                    hideCenterBanner();
                    syncPlayPauseLabel();
                    updateSubtitleBtnVisual();
                    updatePipParams();
                    prefetchNextEpisodeIfAvailable();
                } else if (playbackState == Player.STATE_BUFFERING) {
                    if (hasPreparedCurrent) {
                        scheduleLoadingSpinnerDebounced();
                    } else {
                        showLoadingSpinnerImmediate();
                    }
                } else if (playbackState == Player.STATE_IDLE) {
                    hideLoadingSpinnerNow();
                } else if (playbackState == Player.STATE_ENDED) {
                    // Exo retains playWhenReady across EOF. Disarm it before abandoning focus.
                    targetPlayer.setPlayWhenReady(false);
                    flushOrCancelTvSeek(false);
                    syncPlayPauseLabel();
                    hideLoadingSpinnerNow();
                    if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                        stepEpisode(1);
                    } else finishOutput();
                }
            }

            @Override
            public void onTracksChanged(@NonNull Tracks tracks) {
                updateSubtitleBtnVisual();
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                if (player != targetPlayer) return;
                if (isPlaying) startedCurrent = true;
                syncPlayPauseLabel();
                if (danmakuView != null) {
                    danmakuView.setPlaybackState(isPlaying, currentSpeed);
                }
                updatePipParams();
            }

            @Override
            public void onVideoSizeChanged(@NonNull VideoSize videoSize) {
                if (videoSize.width > 0 && videoSize.height > 0) {
                    videoWidth = videoSize.width;
                    videoHeight = videoSize.height;
                    updatePipParams();
                }
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                if (player != targetPlayer) return;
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
                    scheduleRetry(targetPlayer, url, headers, retryPos);
                    return;
                }
                // Tier 2: Direct network/CDN issue -> automatic local media proxy retry!
                if (!forceLocalProxy && !WebViewSniffer.isLocalProxyUrl(url)) {
                    forceLocalProxy = true;
                    updateEngineBtnVisual();
                    showCenterBanner("直连异常，自动切换本地代理重试...");
                    scheduleRetry(targetPlayer, url, headers, retryPos);
                    return;
                }
                // Media3 may report the terminal failure as STATE_IDLE while preserving
                // playWhenReady. Lock the output before lifecycle callbacks can interpret it
                // as a background playback request.
                exoTerminalError = true;
                syncPlayPauseLabel();
                try { targetPlayer.setPlayWhenReady(false); } catch (Throwable ignored) {}
                try { targetPlayer.pause(); } catch (Throwable ignored) {}
                finishOutput();
                // HIG-40: User-friendly playback failure copy (no raw error codes or proxy jargon)
                showCenterBanner("视频加载或解码受阻，请点击「播放器·解码」切换线路、软解或外部播放器");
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
        String line = activeExternalSubTrack.activeTextAt(posMs, subtitleOffsetMs);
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
        if (PlaybackUiPolicy.exoBlocksOutput(player != null, exoTerminalError)) {
            updateBackgroundNotification();
            syncPlayPauseLabel();
            return;
        }
        if (player != null && !exoReadyForOutput()) return;
        if (player == null && !systemState.canStart()) {
            updateBackgroundNotification();
            return;
        }
        if (!canAutoStartPlayback() || !requestAudioFocusForPlayback()) {
            pausedByLifecycle = !userPaused && !interruptedByAudio;
            pauseOutput();
            return;
        }
        pausedByLifecycle = false;
        if (player != null) {
            player.setVolume(focus.effectiveVolume());
            if (!player.getPlayWhenReady()) player.play();
            if (player.isPlaying()) startedCurrent = true;
        } else if (systemPlayer != null && hasPreparedCurrent && systemState.canStart()) {
            systemPlayer.setVolume(focus.effectiveVolume(), focus.effectiveVolume());
            systemPlayer.start();
            startedCurrent = true;
            pendingBaseSpeedReapply = false;
            applyActiveSpeed(currentSpeed);
        }
        syncPlayPauseLabel();
        updatePipParams();
        updateBackgroundNotification();
    }

    private void syncPlayPauseLabel() {
        if (playPauseBtn == null) return;
        boolean exoEnded = canReplayExo();
        playPauseBtn.setText(PlaybackUiPolicy.playbackActionLabel(
                systemState, exoTerminalError, exoEnded, isActivePlaying()));
    }

    private void pauseOutput() {
        handler.removeCallbacks(hold2xTask);
        boolean boosted = gestureMode == 4;
        if (boosted) {
            gestureMode = 0;
            hideCenterBannerDelayed();
        }
        pendingBaseSpeedReapply = systemPlayer != null;
        if (player != null) player.pause();
        else if (systemPlayer != null && hasPreparedCurrent && systemPlayer.isPlaying()) systemPlayer.pause();
        if (boosted && player != null) applyActiveSpeed(currentSpeed);
        if (danmakuView != null) danmakuView.setPlaybackState(false, currentSpeed);
        syncPlayPauseLabel();
        updatePipParams();
        updateBackgroundNotification();
    }

    private boolean acceptsAudioInterruption() {
        return PlaybackUiPolicy.acceptsAudioInterruption(systemState, exoTerminalError, hasActivePlayer());
    }

    private void pauseForAudioInterruption() {
        interruptedByAudio = true;
        pausedByAudioFocus = pausedByLifecycle = false;
        focus.abandon();
        pauseOutput();
    }

    private void endBackgroundAudio() {
        backgroundAudioActive = false;
        PlaybackBackgroundService.stop(this, false);
        ActivePlaybackSession.get().setBackgroundPlaybackAllowed(playerOwnerToken, false);
    }

    private void updateBackgroundNotification() {
        if (!backgroundAudioActive || isFinishing()) return;
        boolean paused = userPaused || interruptedByAudio;
        String title = detail == null ? "点播" : detail.title;
        String label = detail == null ? "" : currentEpisodeLabel();
        if (!PlaybackBackgroundService.start(this, title,
                label + (paused ? " · 已暂停 · 点击继续" : " · 后台播放中"), false, paused)) {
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
        updatePipParams();
    }

    private boolean canReplayExo() {
        return playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null
                && PlaybackUiPolicy.canReplayExo(player.getPlaybackState(), exoTerminalError,
                player.getPlayerError() == null);
    }

    private void toggleOutput() {
        if (canReplayExo()) {
            if (focus.waiting()) focus.abandon();
            if (!requestAudioFocusForPlayback()) return;
            userPaused = interruptedByAudio = pausedByLifecycle = false;
            pausedByAudioFocus = false;
            resetEpisodeSkipMarkersForReplay();
            player.setVolume(focus.effectiveVolume());
            player.seekTo(0L);
            player.play();
            startedCurrent = true;
            syncPlayPauseLabel();
            updatePipParams();
            return;
        }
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

    private void startSystemMediaPlayer(String url, HashMap<String, String> headers, long resumeMs) {
        exoTerminalError = false;
        terminalPositionMs = terminalDurationMs = 0L;
        releasePlayer(false);
        bindHistoryToCurrentStream();
        hasPreparedCurrent = false;
        systemSelectedSubTrackIdx = -1;
        playerView.setVisibility(View.GONE);
        systemSurfaceView.setVisibility(View.VISIBLE);
        systemSubtitleView.setVisibility(View.GONE);
        showLoadingSpinnerImmediate();

        if (ActivePlaybackSession.get().isOwnedByActivePip(playerOwnerToken)) publishPipWindow();
        try {
            String playUrl = (!WebViewSniffer.isLocalProxyUrl(url) && (forceLocalProxy || (headers != null && !headers.isEmpty())))
                    ? LocalProxyServer.registerMedia(url, headers)
                    : LocalProxyServer.normalizeProxyScheme(url);

            MediaPlayer mp = new MediaPlayer();
            systemPlayer = mp;
            systemState = SystemState.SYS_PREPARING;
            if (systemSurfaceReady && systemSurfaceView.getHolder().getSurface().isValid()) {
                mp.setDisplay(systemSurfaceView.getHolder());
            }
            mp.setAudioStreamType(AudioManager.STREAM_MUSIC);
            mp.setDataSource(this, Uri.parse(playUrl));
            mp.setOnTimedTextListener((p, text) -> handler.post(() -> {
                if (systemPlayer != p || systemSubtitleView == null) return;
                String s = (text != null && text.getText() != null) ? text.getText().trim() : "";
                if (s.isEmpty()) {
                    systemSubtitleView.setVisibility(View.GONE);
                } else {
                    systemSubtitleView.setText(s);
                    systemSubtitleView.setVisibility(View.VISIBLE);
                }
            }));
            mp.setOnVideoSizeChangedListener((p, w, h) -> {
                if (p != systemPlayer) return;
                if (w > 0 && h > 0) {
                    videoWidth = w;
                    videoHeight = h;
                    fitSystemVideoScaling(w, h);
                    updatePipParams();
                }
            });
            mp.setOnPreparedListener(p -> {
                if (p != systemPlayer || isFinishing() || systemState != SystemState.SYS_PREPARING) return;
                systemState = SystemState.SYS_READY;
                p.setVolume(focus.effectiveVolume(), focus.effectiveVolume());
                hasPreparedCurrent = true;
                hideLoadingSpinnerNow();
                hideCenterBanner();
                if (p.getVideoWidth() > 0 && p.getVideoHeight() > 0) {
                    videoWidth = p.getVideoWidth();
                    videoHeight = p.getVideoHeight();
                }
                fitSystemVideoScaling(p.getVideoWidth(), p.getVideoHeight());
                prefetchNextEpisodeIfAvailable();
                if (resumeMs > 2000L && p.getDuration() > 0 && resumeMs < p.getDuration() - 3000L) {
                    p.seekTo((int) resumeMs);
                }
                startOutput();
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
                // M07: Initialize danmaku on System MediaPlayer too (matching ExoPlayer lifecycle)
                loadInitialDanmakuIfNeeded();
                updateSubtitleBtnVisual();
                updateDanmakuBtnVisual();
            });
            mp.setOnCompletionListener(p -> {
                if (p != systemPlayer) return;
                updatePipParams();
                if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                    stepEpisode(1);
                } else {
                    terminalPositionMs = PlaybackUiPolicy.terminalPosition(
                            SystemState.SYS_COMPLETED, p.getCurrentPosition(), p.getDuration());
                    if (seekBar != null) seekBar.setProgress(seekBar.getMax());
                    terminalDurationMs = Math.max(terminalPositionMs, p.getDuration());
                    handler.removeCallbacks(tickTask);
                    if (timePosView != null) timePosView.setText(Models.formatDuration(terminalPositionMs));
                    if (timeDurView != null) timeDurView.setText(Models.formatDuration(terminalDurationMs));
                    saveCurrentProgress();
                    systemState = SystemState.SYS_COMPLETED;
                    restoreTerminalSeek();
                    hasPreparedCurrent = false;
                    finishOutput();
                    syncPlayPauseLabel();
                }
            });
            mp.setOnErrorListener((p, what, extra) -> {
                if (p != systemPlayer) return true;
                failSystemPlayer();
                hideLoadingSpinnerNow();
                showPersistentErrorBanner("系统播放器无法解码此片源，建议切回推荐内核或使用外部播放器");
                setOsdVisible(true);
                return true;
            });
            mp.prepareAsync();
            handler.removeCallbacks(tickTask);
            handler.post(tickTask);
            scheduleHideOsd();
        } catch (Throwable t) {
            hideLoadingSpinnerNow();
            failSystemPlayer();
            showPersistentErrorBanner("起播失败：" + Theme.humanizeError(t.getMessage(), "请切换线路或播放器内核重试"));
            setOsdVisible(true);
        }
    }

    private void failSystemPlayer() {
        if (systemPlayer != null && hasPreparedCurrent) {
            try {
                terminalPositionMs = PlaybackUiPolicy.terminalPosition(
                        SystemState.SYS_ERROR, systemPlayer.getCurrentPosition(), systemPlayer.getDuration());
                terminalDurationMs = Math.max(terminalPositionMs, systemPlayer.getDuration());
            } catch (Throwable ignored) {}
        }
        handler.removeCallbacks(tickTask);
        systemState = SystemState.SYS_ERROR;
        restoreTerminalSeek();
        hasPreparedCurrent = startedCurrent = false;
        MediaPlayer failed = systemPlayer;
        systemPlayer = null;
        if (failed != null) failed.release();
        finishOutput();
        syncPlayPauseLabel();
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
            if (systemState.terminal()) return terminalPositionMs;
        } catch (Throwable ignored) {
        }
        return systemState.terminal() ? terminalPositionMs : 0L;
    }

    private long getActiveDurationMs() {
        try {
            if (player != null) return ExoPlayerHolder.safeDuration(player);
            if (systemPlayer != null && hasPreparedCurrent) return Math.max(0L, systemPlayer.getDuration());
            if (systemState.terminal()) return terminalDurationMs;
        } catch (Throwable ignored) {
        }
        return systemState.terminal() ? terminalDurationMs : 0L;
    }

    private boolean restoreTerminalSeek() {
        if (!systemState.terminal()) return false;
        userSeeking = false;
        flushOrCancelTvSeek(false);
        if (seekBar != null) seekBar.setProgress(PlaybackUiPolicy.terminalSeekProgress(
                systemState, terminalPositionMs, terminalDurationMs, seekBar.getMax()));
        return true;
    }

    private boolean seekActiveTo(long targetMs) {
        if (restoreTerminalSeek()) return false;
        long safe = Math.max(0L, targetMs);
        try {
            if (player != null) {
                if (PlaybackUiPolicy.seekAction(systemState, canReplayExo())
                        == PlaybackUiPolicy.SeekAction.PAUSE_AT_TARGET) {
                    userPaused = true;
                    pausedByLifecycle = interruptedByAudio = pausedByAudioFocus = false;
                    player.setPlayWhenReady(false);
                }
                player.seekTo(safe);
                syncPlayPauseLabel();
                updatePipParams();
            } else if (systemPlayer != null && hasPreparedCurrent) {
                systemPlayer.seekTo((int) safe);
            } else return false;
        } catch (RuntimeException ignored) {
            return false;
        }
        renderExternalSubtitleAt(safe);
        if (danmakuView != null) {
            danmakuView.syncMediaTime(safe, isActivePlaying(), currentSpeed);
        }
        return true;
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
                pendingBaseSpeedReapply = false;
            }
        } catch (Throwable ignored) {
        }
        if (danmakuView != null) {
            danmakuView.setPlaybackState(isActivePlaying(), speed);
        }
    }

    private void resetEpisodeSkipMarkersForReplay() {
        skips.reset();
    }

    private void resumeOrReplayOutput() {
        handleTransportKey(true);
    }

    private void togglePlayPause() {
        handleTransportKey(false);
    }

    private void handleTransportKey(boolean playOnly) {
        PlaybackUiPolicy.TransportAction action = PlaybackUiPolicy.transportAction(playOnly,
                systemState, exoTerminalError, canReplayExo(),
                userPaused || interruptedByAudio || pausedByLifecycle);
        if (action == PlaybackUiPolicy.TransportAction.KEEP) return;
        flushOrCancelTvSeek(true);
        if (exoTerminalError && !currentResolvedUrl.isEmpty()) {
            exoTerminalError = false;
            userPaused = interruptedByAudio = pausedByAudioFocus = false;
            startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, getActivePositionMs());
            return;
        }
        if (systemState.terminal() && !currentResolvedUrl.isEmpty()) {
            if (action == PlaybackUiPolicy.TransportAction.REPLAY) resetEpisodeSkipMarkersForReplay();
            userPaused = interruptedByAudio = pausedByAudioFocus = false;
            startPlaybackWithCurrentEngine(currentResolvedUrl, currentHeaders, 0L);
            return;
        }
        if (!hasActivePlayer() && !backgroundAudioActive) return;
        toggleOutput();
        if (userPaused) {
            showCenterBanner("已暂停");
            saveCurrentProgress();
        } else hideCenterBanner();
        scheduleHideOsd();
        updatePipParams();
    }

    private void openExternalCurrent() {
        String target = currentResolvedUrl;
        if (!target.isEmpty() && !WebViewSniffer.isLocalProxyUrl(target) && !currentHeaders.isEmpty()) {
            target = LocalProxyServer.registerMedia(target, currentHeaders);
        }
        ExoPlayerHolder.openExternalPlayer(this, target, detail.title);
    }

    private void resetPerStreamFallbackFlags() {
        resetEpisodeSkipState();
        currentResolvedUrl = "";
        currentHeaders = new HashMap<>();
        currentSubtitles.clear();
        currentVariants.clear();
        currentDanmakuTracks.clear();
        forceLocalProxy = false;
        autoSwitchedFfmpeg = false;
        subtitleOffsetMs = 0L;
        decoderMode = ExoPlayerHolder.loadPreferredDecoder(this);
        invalidateOnlineSubtitleWork();
        clearExternalSubtitle(true);
        clearDanmaku(true);
        updateEngineBtnVisual();
        updateSubtitleBtnVisual();
        updateDanmakuBtnVisual();
    }

    private void prefetchNextEpisodeIfAvailable() {
        if (detail == null || lineIndex < 0 || lineIndex >= detail.playLines.size()) return;
        Models.PlayLine line = detail.playLines.get(lineIndex);
        int nextIdx = episodeIndex + 1;
        if (nextIdx < 0 || nextIdx >= line.episodes.size()) return;
        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        Models.SiteItem site = repo != null ? repo.findSite(detail.siteKey) : null;
        if (site == null) return;
        Models.EpisodeItem nextEp = line.episodes.get(nextIdx);
        if (nextEp != null && nextEp.url != null && !nextEp.url.isEmpty()) {
            HybridSpiderService.get().prefetchPlay(this, site, line.flag, nextEp.url);
        }
    }

    // ==================== DANMAKU LIFECYCLE & PANEL ====================

    private void loadInitialDanmakuIfNeeded() {
        if (currentDanmakuTracks.isEmpty() || danmakuView == null) {
            updateDanmakuBtnVisual();
            return;
        }
        if (!danmakuView.getConfig().enabled) {
            updateDanmakuBtnVisual();
            return;
        }
        int idx = (activeDanmakuIdx >= 0 && activeDanmakuIdx < currentDanmakuTracks.size()) ? activeDanmakuIdx : 0;
        activateDanmakuTrack(idx, false);
    }

    private void activateDanmakuTrack(int idx, boolean showBanner) {
        if (idx < 0 || idx >= currentDanmakuTracks.size() || danmakuView == null) return;
        Models.DanmakuItem item = currentDanmakuTracks.get(idx);
        if (item == null || item.url == null || item.url.trim().isEmpty()) return;

        cancelDanmakuLoad();
        final long mySeq = ++danmakuReqSeq;
        activeDanmakuIdx = idx;
        loadedDanmakuCount = 0;
        ActivePlaybackSession.get().syncDanmakuTracks(
                playerOwnerToken, currentDanmakuTracks, activeDanmakuIdx, item.url);

        DanmakuOverlayView.Config cfg = danmakuView.getConfig();
        if (!cfg.enabled) {
            cfg.enabled = true;
            cfg.save(this);
            danmakuView.applyConfig(cfg);
        }
        updateDanmakuBtnVisual();

        DanmakuEngine.DanmakuTrack cached = DanmakuEngine.getCached(item.url);
        if (cached != null) {
            loadedDanmakuCount = cached.size();
            danmakuView.setTrack(cached, getActivePositionMs());
            danmakuView.setPlaybackState(isActivePlaying(), currentSpeed);
            updateDanmakuBtnVisual();
            if (showBanner) {
                showCenterBanner("弹幕已开启（" + cached.size() + " 条）");
                hideCenterBannerDelayed();
            }
            return;
        }

        if (showBanner) {
            showCenterBanner("正在加载弹幕...");
            hideCenterBannerDelayed();
        }
        danmakuCancel = DanmakuEngine.loadAsync(item.url, currentResolvedUrl, currentHeaders, new DanmakuEngine.Callback() {
            @Override
            public void onLoaded(DanmakuEngine.DanmakuTrack track) {
                if (isFinishing() || mySeq != danmakuReqSeq) return;
                danmakuCancel = null;
                loadedDanmakuCount = track.size();
                if (danmakuView != null) {
                    danmakuView.setTrack(track, getActivePositionMs());
                    danmakuView.setPlaybackState(isActivePlaying(), currentSpeed);
                }
                updateDanmakuBtnVisual();
                if (showBanner) {
                    showCenterBanner("弹幕已加载（" + track.size() + " 条）");
                    hideCenterBannerDelayed();
                }
            }

            @Override
            public void onError(String message) {
                if (isFinishing() || mySeq != danmakuReqSeq) return;
                danmakuCancel = null;
                loadedDanmakuCount = 0;
                updateDanmakuBtnVisual();
                if (showBanner) {
                    showCenterBanner("弹幕加载失败：" + message);
                    hideCenterBannerDelayed();
                }
            }
        });
    }

    private void cancelDanmakuLoad() {
        if (danmakuCancel != null) {
            danmakuCancel.cancel();
            danmakuCancel = null;
        }
    }

    private void clearDanmaku(boolean resetIndex) {
        cancelDanmakuLoad();
        danmakuReqSeq++;
        loadedDanmakuCount = 0;
        if (resetIndex) activeDanmakuIdx = -1;
        if (danmakuView != null) danmakuView.clearTrack();
    }

    private void updateDanmakuBtnVisual() {
        if (danmakuBtn == null) return;
        boolean enabled = danmakuView != null && danmakuView.getConfig().enabled;
        boolean hasTracks = !currentDanmakuTracks.isEmpty();
        if (enabled && loadedDanmakuCount > 0) {
            danmakuBtn.setText("弹幕 · 开");
            Theme.styleChip(this, danmakuBtn, true);
        } else if (enabled && hasTracks) {
            danmakuBtn.setText("弹幕(" + currentDanmakuTracks.size() + ")");
            Theme.styleChip(this, danmakuBtn, true);
        } else if (!enabled && hasTracks) {
            danmakuBtn.setText("弹幕 · 关");
            Theme.styleChip(this, danmakuBtn, false);
        } else {
            danmakuBtn.setText("弹幕");
            Theme.styleChip(this, danmakuBtn, false);
        }
    }

    private void showDanmakuPanel(View returnFocus) {
        if (BuildConfig.IS_TV) {
            showTvDanmakuModal(returnFocus);
        } else {
            showMobileDanmakuSideSheet();
        }
    }

    private void showMobileDanmakuSideSheet() {
        if (danmakuView == null) return;
        DanmakuOverlayView.Config cfg = danmakuView.getConfig();
        ScrollView sv = new ScrollView(this);
        sv.setVerticalScrollBarEnabled(true);
        LinearLayout content = new LinearLayout(this);
        content.setOrientation(LinearLayout.VERTICAL);

        content.addView(makeSideSectionLabel("弹幕显示", false));
        SegmentedRow enableSeg = buildSegmentedRow(
                new String[]{"开启", "关闭"},
                () -> cfg.enabled ? 0 : 1,
                idx -> {
                    cfg.enabled = (idx == 0);
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                    if (cfg.enabled && loadedDanmakuCount == 0 && !currentDanmakuTracks.isEmpty()) {
                        activateDanmakuTrack(Math.max(0, activeDanmakuIdx), true);
                    }
                    updateDanmakuBtnVisual();
                    showCenterBanner(cfg.enabled ? "已开启弹幕" : "已关闭弹幕");
                    hideCenterBannerDelayed();
                });
        content.addView(enableSeg.view);

        content.addView(makeSideSectionLabel("不透明度", true));
        content.addView(buildSegmentedRow(
                new String[]{"50%", "75%", "90%", "100%"},
                () -> cfg.opacityPreset,
                idx -> {
                    cfg.opacityPreset = idx;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                }).view);

        content.addView(makeSideSectionLabel("弹幕字号", true));
        content.addView(buildSegmentedRow(
                new String[]{"小", "标准", "大"},
                () -> cfg.fontPreset,
                idx -> {
                    cfg.fontPreset = idx;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                }).view);

        content.addView(makeSideSectionLabel("显示区域", true));
        content.addView(buildSegmentedRow(
                new String[]{"顶部 1/4", "半屏", "3/4 屏"},
                () -> cfg.areaPreset,
                idx -> {
                    cfg.areaPreset = idx;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                }).view);

        content.addView(makeSideSectionLabel("滚动速度", true));
        content.addView(buildSegmentedRow(
                new String[]{"慢速", "标准", "快速"},
                () -> cfg.speedPreset,
                idx -> {
                    cfg.speedPreset = idx;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                }).view);

        if (!currentDanmakuTracks.isEmpty()) {
            content.addView(makeSideSectionLabel("兼容源弹幕轨 · " + currentDanmakuTracks.size(), true));
            List<View> rows = new ArrayList<>();
            final List<TrackRowBinding> dmBindings = new ArrayList<>();
            Runnable refreshDm = () -> {
                for (int i = 0; i < dmBindings.size(); i++) {
                    TrackRowBinding b = dmBindings.get(i);
                    boolean sel = (i == activeDanmakuIdx && cfg.enabled);
                    b.row.setBackgroundColor(sel ? 0x1A4A9EFF : 0x00000000);
                    b.titleTv.setTextColor(sel ? Theme.ACCENT_AMBER_SOFT : Theme.TEXT_PRIMARY);
                    b.titleTv.setTypeface(sel ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
                    b.checkIv.setVisibility(sel ? View.VISIBLE : View.INVISIBLE);
                }
            };
            for (int i = 0; i < currentDanmakuTracks.size(); i++) {
                final int trackIdx = i;
                Models.DanmakuItem dm = currentDanmakuTracks.get(i);
                String meta = (trackIdx == activeDanmakuIdx && loadedDanmakuCount > 0)
                        ? (loadedDanmakuCount + " 条") : "点击加载";
                TrackRowBinding b = buildCompactTrackRow("dm:" + i, dm.name, meta, () -> {
                    activateDanmakuTrack(trackIdx, true);
                    refreshDm.run();
                });
                dmBindings.add(b);
                rows.add(b.row);
            }
            refreshDm.run();
            content.addView(buildInsetGroup(rows));
        } else {
            TextView note = Theme.makeMuted(this, "当前片源未附带弹幕接口，兼容源（如 B 站 / 弹幕源）会自动加载，也可手动导入 XML/JSON 弹幕链接。", 11.5f);
            LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            nlp.topMargin = Theme.dp(this, 10);
            content.addView(note, nlp);
        }

        content.addView(makeSideSectionLabel("手动导入弹幕 URL（XML / JSON）", true));
        EditText dmUrlEt = Theme.makeInput(this, "粘贴 B 站 XML / 弹弹play / DPlayer 弹幕链接");
        content.addView(dmUrlEt);
        Button loadDmBtn = Theme.makePrimaryButton(this, "加载并启用弹幕");
        loadDmBtn.setOnClickListener(v -> {
            String url = dmUrlEt.getText().toString().trim();
            if (url.isEmpty()) return;
            Models.DanmakuItem item = new Models.DanmakuItem();
            item.name = "自定义弹幕";
            item.url = url;
            currentDanmakuTracks.add(item);
            dismissTvModalPanel(false);
            activateDanmakuTrack(currentDanmakuTracks.size() - 1, true);
        });
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        blp.topMargin = Theme.dp(this, 8);
        content.addView(loadDmBtn, blp);

        sv.addView(content);
        String badge = loadedDanmakuCount > 0 ? (loadedDanmakuCount + " 条") : (currentDanmakuTracks.isEmpty() ? "未附带" : "就绪");
        showMobileSideSheet("弹幕", badge, null, sv);
    }

    private void showTvDanmakuModal(View returnFocus) {
        if (danmakuView == null) return;
        DanmakuOverlayView.Config cfg = danmakuView.getConfig();
        List<ModalChoice> items = new ArrayList<>();
        items.add(ModalChoice.header("弹幕控制"));
        items.add(new ModalChoice(
                cfg.enabled ? "关闭弹幕" : "开启弹幕",
                loadedDanmakuCount > 0 ? ("当前已加载 " + loadedDanmakuCount + " 条") : "兼容源自动加载",
                cfg.enabled,
                () -> {
                    cfg.enabled = !cfg.enabled;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                    if (cfg.enabled && loadedDanmakuCount == 0 && !currentDanmakuTracks.isEmpty()) {
                        activateDanmakuTrack(Math.max(0, activeDanmakuIdx), true);
                    }
                    updateDanmakuBtnVisual();
                    showCenterBanner(cfg.enabled ? "已开启弹幕" : "已关闭弹幕");
                    hideCenterBannerDelayed();
                }));
        String[] areaNames = new String[]{"顶部 1/4", "半屏", "3/4 屏"};
        items.add(new ModalChoice(
                "显示区域 · " + areaNames[cfg.areaPreset],
                "切换弹幕占用画面高度",
                false,
                () -> {
                    cfg.areaPreset = (cfg.areaPreset + 1) % 3;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                    showCenterBanner("弹幕区域：" + areaNames[cfg.areaPreset]);
                    hideCenterBannerDelayed();
                }));
        String[] fontNames = new String[]{"小", "标准", "大"};
        items.add(new ModalChoice(
                "弹幕字号 · " + fontNames[cfg.fontPreset],
                "切换弹幕字体大小",
                false,
                () -> {
                    cfg.fontPreset = (cfg.fontPreset + 1) % 3;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                    showCenterBanner("弹幕字号：" + fontNames[cfg.fontPreset]);
                    hideCenterBannerDelayed();
                }));
        String[] opacNames = new String[]{"50%", "75%", "90%", "100%"};
        items.add(new ModalChoice(
                "不透明度 · " + opacNames[cfg.opacityPreset],
                "切换弹幕透明度",
                false,
                () -> {
                    cfg.opacityPreset = (cfg.opacityPreset + 1) % 4;
                    cfg.save(this);
                    danmakuView.applyConfig(cfg);
                    showCenterBanner("弹幕不透明度：" + opacNames[cfg.opacityPreset]);
                    hideCenterBannerDelayed();
                }));
        if (!currentDanmakuTracks.isEmpty()) {
            items.add(ModalChoice.header("兼容源弹幕轨"));
            for (int i = 0; i < currentDanmakuTracks.size(); i++) {
                final int idx = i;
                Models.DanmakuItem dm = currentDanmakuTracks.get(i);
                items.add(new ModalChoice(dm.name, dm.url, idx == activeDanmakuIdx && cfg.enabled,
                        () -> activateDanmakuTrack(idx, true)));
            }
        }
        showChoicePanel("弹幕设置", loadedDanmakuCount > 0 ? (loadedDanmakuCount + " 条") : "", items, returnFocus);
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

        // 4. Unified leave behavior. Manual PiP button remains available independently.
        content.addView(makeSideSectionLabel("离开页面行为", true));
        final String[] leaveLabels = isPipSupported()
                ? new String[]{"自动画中画", "后台听剧", "暂停"}
                : new String[]{"后台听剧", "暂停"};
        SegmentedRow leaveSeg = buildSegmentedRow(
                leaveLabels,
                () -> {
                    if (isPipSupported()) return leaveBehavior;
                    return leaveBehavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO ? 0 : 1;
                },
                idx -> {
                    leaveBehavior = isPipSupported()
                            ? idx
                            : (idx == 0 ? ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO : ExoPlayerHolder.LEAVE_PAUSE);
                    ExoPlayerHolder.saveLeaveBehavior(this, leaveBehavior);
                if (leaveBehavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO) PlaybackBackgroundService.requestNotifications(this, notifications);
                    autoPipEnabled = leaveBehavior == ExoPlayerHolder.LEAVE_AUTO_PIP;
                    backgroundPlaybackEnabled = leaveBehavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO;
                    ActivePlaybackSession.get().setBackgroundPlaybackAllowed(
                            playerOwnerToken, backgroundAudioActive);
                    updatePipParams();
                    showCenterBanner("离开页面：" + leaveLabels[idx]);
                    hideCenterBannerDelayed();
                });
        content.addView(leaveSeg.view);

        // Intro/outro markers are persisted for the whole siteKey::vodId series and
        // intentionally remain available on mobile as well as in the TV quick menu.
        content.addView(makeSideSectionLabel("跳过片头片尾", true));
        TextView markerSummary = Theme.makeMuted(this,
                "片头 " + Models.formatDuration(introSkipMs)
                        + " · 片尾 " + Models.formatDuration(outroSkipMs), 11.5f);
        content.addView(markerSummary);
        LinearLayout markerRow = new LinearLayout(this);
        markerRow.setOrientation(LinearLayout.HORIZONTAL);
        Button setIntro = Theme.makeChipButton(this, "设为片头", false);
        Button setOutro = Theme.makeChipButton(this, "设为片尾", false);
        Button clearMarkers = Theme.makeChipButton(this, "清除", false);
        Runnable refreshMarkers = () -> markerSummary.setText(
                "片头 " + Models.formatDuration(introSkipMs)
                        + " · 片尾 " + Models.formatDuration(outroSkipMs));
        setIntro.setOnClickListener(v -> {
            if (!markBoundary(true)) return;
            refreshMarkers.run();
            showCenterBanner("片头已设为 " + Models.formatDuration(introSkipMs));
            hideCenterBannerDelayed();
        });
        setOutro.setOnClickListener(v -> {
            if (!markBoundary(false)) return;
            refreshMarkers.run();
            showCenterBanner("片尾已设为 " + Models.formatDuration(outroSkipMs));
            hideCenterBannerDelayed();
        });
        clearMarkers.setOnClickListener(v -> {
            introSkipMs = 0L;
            outroSkipMs = 0L;
            saveIntroOutroMarkers();
            refreshMarkers.run();
            showCenterBanner("已清除片头片尾标记");
            hideCenterBannerDelayed();
        });
        markerRow.addView(setIntro, new LinearLayout.LayoutParams(0, Theme.dp(this, 44), 1f));
        LinearLayout.LayoutParams outroLp = new LinearLayout.LayoutParams(0, Theme.dp(this, 44), 1f);
        outroLp.leftMargin = Theme.dp(this, 6);
        markerRow.addView(setOutro, outroLp);
        LinearLayout.LayoutParams clearLp = new LinearLayout.LayoutParams(0, Theme.dp(this, 44), 0.72f);
        clearLp.leftMargin = Theme.dp(this, 6);
        markerRow.addView(clearMarkers, clearLp);
        LinearLayout.LayoutParams markerRowLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        markerRowLp.topMargin = Theme.dp(this, 6);
        content.addView(markerRow, markerRowLp);

        if (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null
                && ExoPlayerHolder.extractAudioTracks(player).size() > 1) {
            content.addView(makeSideSectionLabel("音轨", true));
            Button audioBtn = Theme.makeChipButton(this, "切换国语 / 粤语 / 英语音轨", false);
            audioBtn.setOnClickListener(v -> {
                dismissTvModalPanel(false);
                showAudioTrackPanel(audioBtn);
            });
            content.addView(audioBtn, new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        }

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
        if (!PlaybackUiPolicy.canOpenSubtitlePanel(rootContainer != null, isFinishing())) return;
        try {
            if (BuildConfig.IS_TV) {
                showTvSubtitleModal(returnFocus);
            } else {
                showMobileSubtitleSideSheet();
            }
        } catch (Throwable t) {
            // Subtitle controls must remain reachable even when an optional provider or a
            // malformed track crashes while building the rich inspector.
            Log.e("PlayerActivity", "Failed to open subtitle picker", t);
            showSubtitleFallbackSheet(returnFocus);
        }
    }

    private void showSubtitleFallbackSheet(View returnFocus) {
        if (BuildConfig.IS_TV) {
            List<ModalChoice> choices = new ArrayList<>();
            choices.add(new ModalChoice("本地字幕导入", "选择 .srt / .ass / .vtt 文件", false, () -> {
                try {
                    launchLocalSubtitle();
                } catch (Throwable t) {
                    Log.e("PlayerActivity", "Failed to launch subtitle file picker", t);
                }
            }));
            choices.add(new ModalChoice("字幕链接导入", "加载远程字幕 URL", false,
                    () -> showExternalSubtitleUrlDialog(returnFocus)));
            showChoicePanel("字幕", "可用", choices, returnFocus);
            return;
        }
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        TextView message = Theme.makeMuted(this,
                "字幕面板加载受限，仍可导入本地文件或字幕链接。", 12.5f);
        body.addView(message, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        LinearLayout actions = new LinearLayout(this);
        actions.setOrientation(LinearLayout.HORIZONTAL);
        Button local = Theme.makeChipButton(this, "本地字幕", true);
        local.setOnClickListener(v -> {
            dismissTvModalPanel(false);
            try {
                launchLocalSubtitle();
            } catch (Throwable ignored) {
            }
        });
        Button url = Theme.makeChipButton(this, "字幕链接", false);
        url.setOnClickListener(v -> {
            dismissTvModalPanel(false);
            showExternalSubtitleUrlDialog(returnFocus);
        });
        actions.addView(local, new LinearLayout.LayoutParams(0, Theme.dp(this, 48), 1f));
        LinearLayout.LayoutParams urlLp = new LinearLayout.LayoutParams(0, Theme.dp(this, 48), 1f);
        urlLp.leftMargin = Theme.dp(this, 8);
        actions.addView(url, urlLp);
        LinearLayout.LayoutParams actionLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        actionLp.topMargin = Theme.dp(this, 10);
        body.addView(actions, actionLp);
        showMobileSideSheet("字幕", "可用", null, body);
    }

    /**
     * Apple HIG Landscape Subtitle Side Inspector Sheet (3-Tab: 轨道 | 样式 | 在线搜):
     * - Leaves >55% live video visible on the left for instant subtitle & style preview
     * - Full typography controls: Size, Font Family, Bold, Color Swatches, Edge, Background, Position, Offset
     * - Built-in Online Subtitle Search (OpenSubtitles + SubtitleCat) with 1-tap 0ms load!
     */
    private void showMobileSubtitleSideSheet() {
        final long renderedStream = streamSessionSeq;
        if (currentSubtitles == null) currentSubtitles = new ArrayList<>();
        if (subtitleStyle == null) subtitleStyle = ExoPlayerHolder.loadSubtitleStyle(this);
        subtitleStyle.sizePreset = Math.max(ExoPlayerHolder.SUB_SIZE_SMALL, Math.min(
                ExoPlayerHolder.SUB_SIZE_XL, subtitleStyle.sizePreset));
        subtitleStyle.fontFamily = Math.max(0, Math.min(
                ExoPlayerHolder.SubtitleStyle.FONT_LABELS.length - 1, subtitleStyle.fontFamily));
        subtitleStyle.colorPreset = Math.max(0, Math.min(
                ExoPlayerHolder.SubtitleStyle.COLOR_PALETTE.length - 1, subtitleStyle.colorPreset));
        subtitleStyle.edgeStyle = Math.max(0, Math.min(
                ExoPlayerHolder.SubtitleStyle.EDGE_LABELS.length - 1, subtitleStyle.edgeStyle));
        subtitleStyle.bgStyle = Math.max(0, Math.min(
                ExoPlayerHolder.SubtitleStyle.BG_LABELS.length - 1, subtitleStyle.bgStyle));
        subtitleStyle.positionPreset = Math.max(0, Math.min(
                ExoPlayerHolder.SubtitleStyle.POS_LABELS.length - 1, subtitleStyle.positionPreset));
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

        final int[] activeTab = new int[]{0}; // 0=轨道, 1=样式, 2=在线搜
        FrameLayout tabContainer = new FrameLayout(this);

        // ---- Tab 0: Tracks List + Local / URL Import ----
        ScrollView tracksScroll = new ScrollView(this);
        tracksScroll.setVerticalScrollBarEnabled(true);
        LinearLayout listHost = new LinearLayout(this);
        listHost.setOrientation(LinearLayout.VERTICAL);

        LinearLayout importRow = new LinearLayout(this);
        importRow.setOrientation(LinearLayout.HORIZONTAL);
        LinearLayout.LayoutParams irLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        irLp.bottomMargin = Theme.dp(this, 8);

        LinearLayout localBtn = makeCompactSideActionPill(Icons.Name.PLUS, "本地字幕", () -> {
            dismissTvModalPanel(false);
            try {
                launchLocalSubtitle();
            } catch (Throwable t) {
                Toast.makeText(this, "无法打开文件选择器：" + t.getMessage(), Toast.LENGTH_SHORT).show();
            }
        });
        LinearLayout urlBtn = makeCompactSideActionPill(Icons.Name.PLUS, "字幕链接", () -> {
            dismissTvModalPanel(false);
            showExternalSubtitleUrlDialog(subtitleBtn);
        });
        LinearLayout.LayoutParams lbLp = new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 1f);
        lbLp.rightMargin = Theme.dp(this, 6);
        importRow.addView(localBtn, lbLp);
        importRow.addView(urlBtn, new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 1f));
        listHost.addView(importRow, irLp);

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

        List<View> offGroup = new ArrayList<>();
        TrackRowBinding offBinding = buildCompactTrackRow("off", "关闭字幕", "", () -> {
            if (renderedStream != streamSessionSeq) return;
            beginSubtitleSelection();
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
                    if (sub == null || TextUtils.isEmpty(sub.url) || !currentTrack(renderedStream, sub,
                            extIdx < currentSubtitles.size() ? currentSubtitles.get(extIdx) : null)) return;
                    beginSubtitleSelection();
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

        if (isExo && !embeddedTracks.isEmpty()) {
            listHost.addView(makeSideSectionLabel("内嵌字幕 · " + embeddedTracks.size(), true));
            List<View> embViews = new ArrayList<>();
            for (ExoPlayerHolder.SubtitleTrackOption t : embeddedTracks) {
                String key = "exo:" + t.groupIndex + ":" + t.trackIndex;
                final Object renderedFormat = mediaTrack(t.groupIndex, t.trackIndex);
                TrackRowBinding b = buildCompactTrackRow(key, t.label, t.detail, () -> {
                    if (renderedFormat == null || !currentTrack(renderedStream, renderedFormat,
                            mediaTrack(t.groupIndex, t.trackIndex))) return;
                    beginSubtitleSelection();
                    if (!ExoPlayerHolder.selectSubtitleTrack(player, t.groupIndex, t.trackIndex)) return;
                    userDisabledSubtitles = false;
                    clearExternalSubtitle(false);
                    activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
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
        } else if (isSys && !sysTrackIndices.isEmpty()) {
            listHost.addView(makeSideSectionLabel("内嵌字幕 · " + sysTrackIndices.size(), true));
            List<View> sysViews = new ArrayList<>();
            for (int i = 0; i < sysTrackIndices.size(); i++) {
                final int trackIdx = sysTrackIndices.get(i)[0];
                final String label = sysTrackLabels.get(i);
                String key = "sys:" + trackIdx;
                final String renderedId = timedTextId(trackIdx);
                TrackRowBinding b = buildCompactTrackRow(key, label, "系统原生", () -> {
                    if (renderedStream != streamSessionSeq || renderedId == null || !renderedId.equals(timedTextId(trackIdx))) return;
                    beginSubtitleSelection();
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
            TextView emptyTv = Theme.makeMuted(this, "未检测到内嵌字幕，可点上方「在线搜」直接搜索字幕或导入本地字幕。", 12f);
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            elp.topMargin = Theme.dp(this, 10);
            listHost.addView(emptyTv, elp);
        }
        refreshChecks.run();
        tracksScroll.addView(listHost);

        // ---- Tab 1: Full Subtitle Style & Format Inspector (live preview on video!) ----
        ScrollView styleScroll = new ScrollView(this);
        styleScroll.setVerticalScrollBarEnabled(true);
        LinearLayout styleHost = new LinearLayout(this);
        styleHost.setOrientation(LinearLayout.VERTICAL);

        Runnable commitStyle = () -> {
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
        };

        styleHost.addView(makeSideSectionLabel("字号", false));
        styleHost.addView(buildSegmentedRow(
                new String[]{"小", "标准", "大", "超大"},
                () -> subtitleStyle.sizePreset,
                idx -> {
                    subtitleStyle.sizePreset = idx;
                    commitStyle.run();
                }).view);

        styleHost.addView(makeSideSectionLabel("字体", true));
        styleHost.addView(buildSegmentedRow(
                ExoPlayerHolder.SubtitleStyle.FONT_LABELS,
                () -> subtitleStyle.fontFamily,
                idx -> {
                    subtitleStyle.fontFamily = idx;
                    commitStyle.run();
                }).view);

        styleHost.addView(makeSideSectionLabel("字重", true));
        styleHost.addView(buildSegmentedRow(
                new String[]{"常规", "加粗"},
                () -> subtitleStyle.bold ? 1 : 0,
                idx -> {
                    subtitleStyle.bold = (idx == 1);
                    commitStyle.run();
                }).view);

        styleHost.addView(makeSideSectionLabel("文字颜色", true));
        LinearLayout colorRow = new LinearLayout(this);
        colorRow.setOrientation(LinearLayout.HORIZONTAL);
        colorRow.setGravity(Gravity.CENTER_VERTICAL);
        final List<LinearLayout> colorPills = new ArrayList<>();
        Runnable refreshColors = () -> {
            for (int i = 0; i < colorPills.size(); i++) {
                boolean sel = (i == subtitleStyle.colorPreset);
                colorPills.get(i).setBackground(Theme.roundedRect(
                        sel ? 0x2E4A9EFF : 0x14FFFFFF,
                        sel ? 0x994A9EFF : 0x1AFFFFFF,
                        sel ? 1.2f : 0.6f, 10f, this));
            }
        };
        for (int i = 0; i < ExoPlayerHolder.SubtitleStyle.COLOR_PALETTE.length; i++) {
            final int cIdx = i;
            int col = ExoPlayerHolder.SubtitleStyle.COLOR_PALETTE[i];
            LinearLayout pill = new LinearLayout(this);
            pill.setOrientation(LinearLayout.VERTICAL);
            pill.setGravity(Gravity.CENTER);
            pill.setPadding(Theme.dp(this, 4), Theme.dp(this, 6), Theme.dp(this, 4), Theme.dp(this, 6));
            View dot = new View(this);
            dot.setBackground(Theme.roundedRect(col, 0x55000000, 1f, 8f, this));
            pill.addView(dot, new LinearLayout.LayoutParams(Theme.dp(this, 16), Theme.dp(this, 16)));
            TextView lbl = new TextView(this);
            lbl.setText(ExoPlayerHolder.SubtitleStyle.COLOR_LABELS[i]);
            lbl.setTextSize(10.5f);
            lbl.setTextColor(Theme.TEXT_PRIMARY);
            lbl.setGravity(Gravity.CENTER);
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.topMargin = Theme.dp(this, 3);
            pill.addView(lbl, tlp);
            Theme.attachPressFeedback(pill, 0.94f);
            pill.setOnClickListener(v -> {
                subtitleStyle.colorPreset = cIdx;
                commitStyle.run();
                refreshColors.run();
            });
            colorPills.add(pill);
            LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (i < ExoPlayerHolder.SubtitleStyle.COLOR_PALETTE.length - 1) plp.rightMargin = Theme.dp(this, 5);
            colorRow.addView(pill, plp);
        }
        refreshColors.run();
        styleHost.addView(colorRow, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        styleHost.addView(makeSideSectionLabel("描边 / 阴影", true));
        styleHost.addView(buildSegmentedRow(
                ExoPlayerHolder.SubtitleStyle.EDGE_LABELS,
                () -> subtitleStyle.edgeStyle,
                idx -> {
                    subtitleStyle.edgeStyle = idx;
                    commitStyle.run();
                }).view);

        styleHost.addView(makeSideSectionLabel("背景底框", true));
        styleHost.addView(buildSegmentedRow(
                ExoPlayerHolder.SubtitleStyle.BG_LABELS,
                () -> subtitleStyle.bgStyle,
                idx -> {
                    subtitleStyle.bgStyle = idx;
                    commitStyle.run();
                }).view);

        styleHost.addView(makeSideSectionLabel("垂直位置", true));
        styleHost.addView(buildSegmentedRow(
                ExoPlayerHolder.SubtitleStyle.POS_LABELS,
                () -> subtitleStyle.positionPreset,
                idx -> {
                    subtitleStyle.positionPreset = idx;
                    commitStyle.run();
                }).view);

        styleHost.addView(makeSideSectionLabel("外挂字幕时间同步微调", true));
        LinearLayout offsetRow = new LinearLayout(this);
        offsetRow.setOrientation(LinearLayout.HORIZONTAL);
        offsetRow.setGravity(Gravity.CENTER_VERTICAL);
        final TextView offsetValTv = Theme.makeTitle(this, formatOffsetSec(subtitleOffsetMs), 12.5f);
        offsetValTv.setGravity(Gravity.CENTER);
        Theme.applyTabularNums(offsetValTv);

        Runnable applyOffsetDelta = () -> {
            offsetValTv.setText(formatOffsetSec(subtitleOffsetMs));
            ActivePlaybackSession.get().syncSubtitleOffset(playerOwnerToken, subtitleOffsetMs);
            lastExternalSubText = "";
            renderExternalSubtitleAt(getActivePositionMs());
        };
        Button minusBtn = Theme.makeChipButton(this, "-0.5s", false);
        minusBtn.setOnClickListener(v -> {
            subtitleOffsetMs = Math.max(-15_000L, subtitleOffsetMs - 500L);
            applyOffsetDelta.run();
        });
        Button resetOffBtn = Theme.makeChipButton(this, "重置", false);
        resetOffBtn.setOnClickListener(v -> {
            subtitleOffsetMs = 0L;
            applyOffsetDelta.run();
        });
        Button plusBtn = Theme.makeChipButton(this, "+0.5s", false);
        plusBtn.setOnClickListener(v -> {
            subtitleOffsetMs = Math.min(15_000L, subtitleOffsetMs + 500L);
            applyOffsetDelta.run();
        });
        offsetRow.addView(minusBtn, new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 1f));
        offsetRow.addView(offsetValTv, new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 1f));
        offsetRow.addView(plusBtn, new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 1f));
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(0, Theme.dp(this, 36), 0.9f);
        rlp.leftMargin = Theme.dp(this, 5);
        offsetRow.addView(resetOffBtn, rlp);
        styleHost.addView(offsetRow, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        styleScroll.addView(styleHost);

        // ---- Tab 2: In-App Online Subtitle Search (OpenSubtitles + SubtitleCat) ----
        LinearLayout onlineBox = new LinearLayout(this);
        onlineBox.setOrientation(LinearLayout.VERTICAL);

        String epName = (detail != null && lineIndex < detail.playLines.size()
                && episodeIndex < detail.playLines.get(lineIndex).episodes.size())
                ? detail.playLines.get(lineIndex).episodes.get(episodeIndex).name : "";
        String defaultQuery = OnlineSubtitleSearcher.cleanQuery(detail != null ? detail.title : "", epName);

        LinearLayout searchBar = new LinearLayout(this);
        searchBar.setOrientation(LinearLayout.HORIZONTAL);
        searchBar.setGravity(Gravity.CENTER_VERTICAL);
        EditText queryEt = Theme.makeInput(this, "输入片名/集数搜索在线字幕");
        queryEt.setText(defaultQuery);
        queryEt.setSingleLine(true);
        Button doSearchBtn = Theme.makePrimaryButton(this, "搜索");
        doSearchBtn.setMinHeight(Theme.dp(this, 40));
        doSearchBtn.setMinimumHeight(Theme.dp(this, 40));
        LinearLayout.LayoutParams qLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        qLp.rightMargin = Theme.dp(this, 6);
        searchBar.addView(queryEt, qLp);
        searchBar.addView(doSearchBtn, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        onlineBox.addView(searchBar);

        TextView searchStatusTv = Theme.makeMuted(this, "支持 OpenSubtitles & SubtitleCat，点击结果立即加载（0ms 不中断播放）", 11.5f);
        LinearLayout.LayoutParams ssLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ssLp.topMargin = Theme.dp(this, 6);
        ssLp.bottomMargin = Theme.dp(this, 6);
        onlineBox.addView(searchStatusTv, ssLp);

        ScrollView onlineScroll = new ScrollView(this);
        onlineScroll.setVerticalScrollBarEnabled(true);
        LinearLayout onlineList = new LinearLayout(this);
        onlineList.setOrientation(LinearLayout.VERTICAL);
        onlineScroll.addView(onlineList);
        onlineBox.addView(onlineScroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        final boolean[] onlineAutoSearched = new boolean[]{false};
        final Runnable[] runOnlineSearchRef = new Runnable[1];
        Runnable runOnlineSearch = () -> {
            String q = queryEt.getText().toString().trim();
            if (q.isEmpty()) {
                searchStatusTv.setText("请输入片名或关键词");
                return;
            }
            if (activeOnlineSubSearch != null) activeOnlineSubSearch.cancel();
            final long reqStreamSeq = streamSessionSeq;
            beginSubtitleSelection();
            final long reqSearchSeq = ++onlineSubSearchSeq;
            onlineList.removeAllViews();
            searchStatusTv.setText("正在搜索「" + q + "」的在线字幕...");
            activeOnlineSubSearch = OnlineSubtitleSearcher.searchAsync(q, new OnlineSubtitleSearcher.SearchCallback() {
                @Override
                public void onResults(List<OnlineSubtitleSearcher.OnlineSubItem> results) {
                    if (isFinishing() || reqStreamSeq != streamSessionSeq || reqSearchSeq != onlineSubSearchSeq) {
                        return;
                    }
                    activeOnlineSubSearch = null;
                    onlineList.removeAllViews();
                    if (results == null || results.isEmpty()) {
                        searchStatusTv.setText("未找到匹配字幕，可尝试缩短片名或改用英文名搜索");
                        return;
                    }
                    searchStatusTv.setText("找到 " + results.size() + " 条在线字幕（中文优先），点击立即应用：");
                    List<View> rows = new ArrayList<>();
                    final long capturedStreamSeq = reqStreamSeq;
                    final long capturedSearchSeq = reqSearchSeq;
                    for (OnlineSubtitleSearcher.OnlineSubItem item : results) {
                        TrackRowBinding b = buildCompactTrackRow(item.id, item.title, item.badgeText(), () -> {
                            // H12: Reject clicks on hits rendered for a previous episode/search!
                            if (capturedStreamSeq != streamSessionSeq || capturedSearchSeq != onlineSubSearchSeq) {
                                Toast.makeText(PlayerActivity.this, "剧集已切换，请重新搜索字幕", Toast.LENGTH_SHORT).show();
                                return;
                            }
                            searchStatusTv.setText("正在获取并应用：" + item.title + "...");
                            final FrameLayout sourcePanel = activeModalOverlay;
                            final long reqResolveSeq = beginSubtitleSelection();
                            activeOnlineSubResolve = OnlineSubtitleSearcher.resolveDownloadUrlAsync(
                                    item, new OnlineSubtitleSearcher.ResolveCallback() {
                                        @Override
                                        public void onResolved(String directUrl) {
                                            if (isFinishing()
                                                    || sourcePanel != activeModalOverlay
                                                    || !PlaybackUiPolicy.acceptsSelection(capturedStreamSeq, streamSessionSeq,
                                                            reqResolveSeq, subtitleSelectionSeq, capturedSearchSeq, onlineSubSearchSeq)) {
                                                return;
                                            }
                                            activeOnlineSubResolve = null;
                                            dismissTvModalPanel(false);
                                            attachAndActivateExternalSubtitle(directUrl, item.title, item.format);
                                        }

                                        @Override
                                        public void onError(String message) {
                                            if (isFinishing()
                                                    || sourcePanel != activeModalOverlay
                                                    || !PlaybackUiPolicy.acceptsSelection(capturedStreamSeq, streamSessionSeq,
                                                            reqResolveSeq, subtitleSelectionSeq, capturedSearchSeq, onlineSubSearchSeq)) {
                                                return;
                                            }
                                            activeOnlineSubResolve = null;
                                            searchStatusTv.setText("字幕获取失败：" + message);
                                        }
                                    });
                        });
                        rows.add(b.row);
                    }
                    onlineList.addView(buildInsetGroup(rows));
                }

                @Override
                public void onError(String message) {
                    if (isFinishing() || reqStreamSeq != streamSessionSeq || reqSearchSeq != onlineSubSearchSeq) {
                        return;
                    }
                    activeOnlineSubSearch = null;
                    onlineList.removeAllViews();
                    // M11: Distinct provider failure state with explicit Retry action (never collapse to "no matches")
                    searchStatusTv.setText("在线字幕服务暂不可用：" + message);
                    Button retryBtn = Theme.makeChipButton(PlayerActivity.this, "重试在线搜索", true);
                    retryBtn.setOnClickListener(v -> {
                        if (runOnlineSearchRef[0] != null) runOnlineSearchRef[0].run();
                    });
                    LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                    rlp.topMargin = Theme.dp(PlayerActivity.this, 8);
                    onlineList.addView(retryBtn, rlp);
                }
            });
        };
        runOnlineSearchRef[0] = runOnlineSearch;
        doSearchBtn.setOnClickListener(v -> runOnlineSearch.run());

        tabContainer.addView(tracksScroll, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        tabContainer.addView(styleScroll, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        tabContainer.addView(onlineBox, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        Runnable syncTabs = () -> {
            tracksScroll.setVisibility(activeTab[0] == 0 ? View.VISIBLE : View.GONE);
            styleScroll.setVisibility(activeTab[0] == 1 ? View.VISIBLE : View.GONE);
            onlineBox.setVisibility(activeTab[0] == 2 ? View.VISIBLE : View.GONE);
            if (activeTab[0] == 2 && !onlineAutoSearched[0] && !defaultQuery.isEmpty()) {
                onlineAutoSearched[0] = true;
                runOnlineSearch.run();
            }
        };

        SegmentedRow topTabSeg = buildSegmentedRow(
                new String[]{"轨道", "样式", "在线搜"},
                () -> activeTab[0],
                idx -> {
                    activeTab[0] = idx;
                    syncTabs.run();
                });
        syncTabs.run();

        showMobileSideSheet("字幕", badge, topTabSeg.view, tabContainer);
        // H12: Bind overlay identity AFTER showMobileSideSheet finishes dismissing any prior panel!
        onlineSubOverlayRef = activeModalOverlay;

        if (scrollTarget[0] != null) {
            tracksScroll.post(() -> {
                int y = 0;
                View v = scrollTarget[0];
                while (v != null && v != listHost) {
                    y += v.getTop();
                    v = (v.getParent() instanceof View) ? (View) v.getParent() : null;
                }
                tracksScroll.scrollTo(0, Math.max(0, y - Theme.dp(this, 44)));
            });
        }
    }

    private static String formatOffsetSec(long offsetMs) {
        if (offsetMs == 0L) return "0.0s";
        return String.format(Locale.US, "%+.1fs", offsetMs / 1000.0);
    }

    /**
     * 10-foot Android TV Subtitle Modal:
     * Pinned top horizontal quick bar ([关字幕] [字号: 标准] [+ 字幕链接]) + compact 44dp track list
     * with Chinese tracks prioritized at top and strict D-pad focus containment.
     */
    private void showTvSubtitleModal(View returnFocus) {
        final long renderedStream = streamSessionSeq;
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
        ViewCompat.setElevation(scrim, Theme.dp(this, 24));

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
            if (renderedStream != streamSessionSeq) return;
            beginSubtitleSelection();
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

        Button sizeBtn = Theme.makeChipButton(this, "字幕样式", false);
        sizeBtn.setId(View.generateViewId());
        sizeBtn.setOnClickListener(v -> {
            dismissTvModalPanel(false);
            showTvSubtitleStyleModal(returnFocus);
        });

        Button onlineBtn = Theme.makeChipButton(this, "在线搜字幕", false);
        onlineBtn.setId(View.generateViewId());
        onlineBtn.setOnClickListener(v -> {
            dismissTvModalPanel(false);
            showTvOnlineSubtitleSearchDialog(returnFocus);
        });

        Button urlBtn = Theme.makeChipButton(this, "+ 链接", false);
        urlBtn.setId(View.generateViewId());
        urlBtn.setOnClickListener(v -> {
            dismissTvModalPanel(false);
            showExternalSubtitleUrlDialog(returnFocus);
        });

        LinearLayout.LayoutParams qItemLp1 = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
        qItemLp1.rightMargin = Theme.dp(this, 6);
        LinearLayout.LayoutParams qItemLp2 = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1f);
        qItemLp2.rightMargin = Theme.dp(this, 6);
        LinearLayout.LayoutParams qItemLp3 = new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 1.15f);
        qItemLp3.rightMargin = Theme.dp(this, 6);
        quickBar.addView(offBtn, qItemLp1);
        quickBar.addView(sizeBtn, qItemLp2);
        quickBar.addView(onlineBtn, qItemLp3);
        quickBar.addView(urlBtn, new LinearLayout.LayoutParams(0, Theme.dp(this, 38), 0.9f));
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
                if (sub == null || TextUtils.isEmpty(sub.url) || !currentTrack(renderedStream, sub,
                        extIdx < currentSubtitles.size() ? currentSubtitles.get(extIdx) : null)) return;
                beginSubtitleSelection();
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
                final Object renderedFormat = mediaTrack(t.groupIndex, t.trackIndex);
                LinearLayout row = buildChoiceRow(new ModalChoice(t.label, tag, sel, null), () -> {
                    if (renderedFormat == null || !currentTrack(renderedStream, renderedFormat,
                            mediaTrack(t.groupIndex, t.trackIndex))) return;
                    beginSubtitleSelection();
                    if (!ExoPlayerHolder.selectSubtitleTrack(player, t.groupIndex, t.trackIndex)) return;
                    userDisabledSubtitles = false;
                    clearExternalSubtitle(false);
                    activeExternalSubIdx = ActivePlaybackSession.EXT_SUB_EMBEDDED;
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
                        final String renderedId = timedTextId(trackIdx);
                        LinearLayout row = buildChoiceRow(new ModalChoice(label, "系统原生", sel, null), () -> {
                            if (renderedStream != streamSessionSeq || renderedId == null || !renderedId.equals(timedTextId(trackIdx))) return;
                            beginSubtitleSelection();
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
        sizeBtn.setNextFocusRightId(onlineBtn.getId());
        sizeBtn.setNextFocusUpId(sizeBtn.getId());
        sizeBtn.setNextFocusDownId(trackViews.isEmpty() ? sizeBtn.getId() : firstTrackId);

        onlineBtn.setNextFocusLeftId(sizeBtn.getId());
        onlineBtn.setNextFocusRightId(urlBtn.getId());
        onlineBtn.setNextFocusUpId(onlineBtn.getId());
        onlineBtn.setNextFocusDownId(trackViews.isEmpty() ? onlineBtn.getId() : firstTrackId);

        urlBtn.setNextFocusLeftId(onlineBtn.getId());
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

        onlineSubOverlayRef = scrim;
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

    private void showTvSubtitleStyleModal(View returnFocus) {
        List<ModalChoice> items = new ArrayList<>();
        items.add(ModalChoice.header("字幕外观与格式（实时生效）"));
        items.add(new ModalChoice(
                "字号 · " + ExoPlayerHolder.subtitleSizeLabel(subtitleStyle.sizePreset),
                "循环 小 / 标准 / 大 / 超大",
                false, () -> {
            subtitleStyle.sizePreset = (subtitleStyle.sizePreset + 1) % 4;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showCenterBanner("字幕字号：" + ExoPlayerHolder.subtitleSizeLabel(subtitleStyle.sizePreset));
            hideCenterBannerDelayed();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "字体 · " + ExoPlayerHolder.SubtitleStyle.FONT_LABELS[subtitleStyle.fontFamily],
                "循环 无衬线 / 宋体 / 等宽",
                false, () -> {
            subtitleStyle.fontFamily = (subtitleStyle.fontFamily + 1) % 3;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showCenterBanner("字幕字体：" + ExoPlayerHolder.SubtitleStyle.FONT_LABELS[subtitleStyle.fontFamily]);
            hideCenterBannerDelayed();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "文字颜色 · " + ExoPlayerHolder.SubtitleStyle.COLOR_LABELS[subtitleStyle.colorPreset],
                "循环 象牙白 / 暖黄 / 天青 / 淡绿 / 浅粉",
                false, () -> {
            subtitleStyle.colorPreset = (subtitleStyle.colorPreset + 1) % ExoPlayerHolder.SubtitleStyle.COLOR_PALETTE.length;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showCenterBanner("字幕颜色：" + ExoPlayerHolder.SubtitleStyle.COLOR_LABELS[subtitleStyle.colorPreset]);
            hideCenterBannerDelayed();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "字重 · " + (subtitleStyle.bold ? "加粗" : "常规"),
                "切换粗体或常规字重",
                false, () -> {
            subtitleStyle.bold = !subtitleStyle.bold;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "描边/阴影 · " + ExoPlayerHolder.SubtitleStyle.EDGE_LABELS[subtitleStyle.edgeStyle],
                "循环 阴影 / 描边 / 无",
                false, () -> {
            subtitleStyle.edgeStyle = (subtitleStyle.edgeStyle + 1) % 3;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "背景底框 · " + ExoPlayerHolder.SubtitleStyle.BG_LABELS[subtitleStyle.bgStyle],
                "循环 透明 / 半透 / 深底",
                false, () -> {
            subtitleStyle.bgStyle = (subtitleStyle.bgStyle + 1) % 3;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "垂直位置 · " + ExoPlayerHolder.SubtitleStyle.POS_LABELS[subtitleStyle.positionPreset],
                "循环 偏低 / 标准 / 偏高",
                false, () -> {
            subtitleStyle.positionPreset = (subtitleStyle.positionPreset + 1) % 3;
            ExoPlayerHolder.saveSubtitleStyle(this, subtitleStyle);
            applyAllSubtitleStyles();
            showTvSubtitleStyleModal(returnFocus);
        }));
        items.add(new ModalChoice(
                "时间同步偏移 · " + formatOffsetSec(subtitleOffsetMs),
                "每次 +0.5s（超过 +5s 自动归零）",
                false, () -> {
            subtitleOffsetMs = (subtitleOffsetMs >= 5_000L) ? -2_000L : (subtitleOffsetMs + 500L);
            ActivePlaybackSession.get().syncSubtitleOffset(playerOwnerToken, subtitleOffsetMs);
            lastExternalSubText = "";
            renderExternalSubtitleAt(getActivePositionMs());
            showCenterBanner("字幕同步偏移：" + formatOffsetSec(subtitleOffsetMs));
            hideCenterBannerDelayed();
            showTvSubtitleStyleModal(returnFocus);
        }));
        showChoicePanel("字幕样式设置", "方向键选择 · 确认键实时切换", items, returnFocus);
    }

    private void showTvOnlineSubtitleSearchDialog(View returnFocus) {
        if (activeOnlineSubDialog != null) {
            try {
                activeOnlineSubDialog.dismiss();
            } catch (Throwable ignored) {
            }
            activeOnlineSubDialog = null;
        }
        // H12: Capture stream token when the query dialog opens so auto-advance before tapping
        // Search can never submit the previous episode's query under the new episode's token!
        final long openedStreamSeq = streamSessionSeq;
        String epName = (detail != null && lineIndex < detail.playLines.size()
                && episodeIndex < detail.playLines.get(lineIndex).episodes.size())
                ? detail.playLines.get(lineIndex).episodes.get(episodeIndex).name : "";
        String defaultQuery = OnlineSubtitleSearcher.cleanQuery(detail != null ? detail.title : "", epName);

        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(Theme.dp(this, 18), Theme.dp(this, 12), Theme.dp(this, 18), Theme.dp(this, 8));
        EditText queryEt = Theme.makeInput(this, "输入片名/集数搜索在线字幕");
        queryEt.setText(defaultQuery);
        box.addView(queryEt);

        androidx.appcompat.app.AlertDialog queryDialog = Theme.makeDarkAlert(this)
                .setTitle("在线搜索字幕")
                .setView(box)
                .setPositiveButton("搜索", (d, w) -> {
                    activeOnlineSubDialog = null;
                    String q = queryEt.getText().toString().trim();
                    hideSystemBars();
                    if (q.isEmpty()) return;
                    if (openedStreamSeq != streamSessionSeq) {
                        Toast.makeText(PlayerActivity.this, "剧集已切换，请重新搜索字幕", Toast.LENGTH_SHORT).show();
                        return;
                    }
                    showCenterBanner("正在搜索在线字幕：" + q);
                    if (activeOnlineSubSearch != null) activeOnlineSubSearch.cancel();
                    final long reqStreamSeq = openedStreamSeq;
                    beginSubtitleSelection();
                    final long reqSearchSeq = ++onlineSubSearchSeq;
                    activeOnlineSubSearch = OnlineSubtitleSearcher.searchAsync(q, new OnlineSubtitleSearcher.SearchCallback() {
                        @Override
                        public void onResults(List<OnlineSubtitleSearcher.OnlineSubItem> results) {
                            if (isFinishing()
                                    || reqStreamSeq != streamSessionSeq
                                    || reqSearchSeq != onlineSubSearchSeq) {
                                return;
                            }
                            activeOnlineSubSearch = null;
                            hideCenterBanner();
                            if (results == null || results.isEmpty()) {
                                Toast.makeText(PlayerActivity.this, "未找到匹配在线字幕，可调整关键词重试", Toast.LENGTH_SHORT).show();
                                return;
                            }
                            List<ModalChoice> choices = new ArrayList<>();
                            final long capturedStreamSeq = reqStreamSeq;
                            final long capturedSearchSeq = reqSearchSeq;
                            for (OnlineSubtitleSearcher.OnlineSubItem item : results) {
                                choices.add(new ModalChoice(item.title, item.badgeText(), false, () -> {
                                    // H12: Reject stale clicks rendered for a previous episode/search!
                                    if (capturedStreamSeq != streamSessionSeq || capturedSearchSeq != onlineSubSearchSeq) {
                                        Toast.makeText(PlayerActivity.this, "剧集已切换，请重新搜索字幕", Toast.LENGTH_SHORT).show();
                                        return;
                                    }
                                    showCenterBanner("正在下载字幕：" + item.title);
                                    final FrameLayout sourcePanel = activeModalOverlay;
                                    final long reqResolveSeq = beginSubtitleSelection();
                                    activeOnlineSubResolve = OnlineSubtitleSearcher.resolveDownloadUrlAsync(
                                            item, new OnlineSubtitleSearcher.ResolveCallback() {
                                                @Override
                                                public void onResolved(String directUrl) {
                                                    if (isFinishing()
                                                            || sourcePanel != activeModalOverlay
                                                            || !PlaybackUiPolicy.acceptsSelection(capturedStreamSeq, streamSessionSeq,
                                                                    reqResolveSeq, subtitleSelectionSeq, capturedSearchSeq, onlineSubSearchSeq)) {
                                                        return;
                                                    }
                                                    activeOnlineSubResolve = null;
                                                    attachAndActivateExternalSubtitle(directUrl, item.title, item.format);
                                                }

                                                @Override
                                                public void onError(String message) {
                                                    if (isFinishing()
                                                            || sourcePanel != activeModalOverlay
                                                            || !PlaybackUiPolicy.acceptsSelection(capturedStreamSeq, streamSessionSeq,
                                                                    reqResolveSeq, subtitleSelectionSeq, capturedSearchSeq, onlineSubSearchSeq)) {
                                                        return;
                                                    }
                                                    activeOnlineSubResolve = null;
                                                    showCenterBanner("字幕下载失败：" + message);
                                                    hideCenterBannerDelayed();
                                                }
                                            });
                                }));
                            }
                            showChoicePanel("在线字幕结果 · " + q, "共 " + results.size() + " 条（中文优先）", choices, returnFocus);
                            // H12: Bind overlay identity AFTER showChoicePanel mounts activeModalOverlay!
                            onlineSubOverlayRef = activeModalOverlay;
                        }

                        @Override
                        public void onError(String message) {
                            if (isFinishing()
                                    || reqStreamSeq != streamSessionSeq
                                    || reqSearchSeq != onlineSubSearchSeq) {
                                return;
                            }
                            activeOnlineSubSearch = null;
                            hideCenterBanner();
                            // M11 + H12: Show explicit provider failure + retry tracked by activeOnlineSubDialog!
                            androidx.appcompat.app.AlertDialog errDialog = Theme.makeDarkAlert(PlayerActivity.this)
                                    .setTitle("在线字幕搜索失败")
                                    .setMessage("字幕源暂不可用：" + message)
                                    .setPositiveButton("重试", (dlg, which) -> {
                                        activeOnlineSubDialog = null;
                                        if (reqStreamSeq == streamSessionSeq) {
                                            showTvOnlineSubtitleSearchDialog(returnFocus);
                                        }
                                    })
                                    .setNegativeButton("关闭", (dlg, which) -> {
                                        activeOnlineSubDialog = null;
                                        hideSystemBars();
                                    })
                                    .create();
                            errDialog.setOnDismissListener(dlg -> {
                                if (activeOnlineSubDialog == errDialog) activeOnlineSubDialog = null;
                            });
                            activeOnlineSubDialog = errDialog;
                            errDialog.show();
                        }
                    });
                })
                .setNegativeButton("取消", (d, w) -> {
                    activeOnlineSubDialog = null;
                    hideSystemBars();
                })
                .create();
        queryDialog.setOnDismissListener(dlg -> {
            if (activeOnlineSubDialog == queryDialog) activeOnlineSubDialog = null;
        });
        activeOnlineSubDialog = queryDialog;
        queryDialog.show();
    }

    private void launchLocalSubtitle() {
        pickerStream = streamSessionSeq;
        pickerGeneration = beginSubtitleSelection();
        subtitleFilePicker.launch(new String[]{"*/*"});
    }

    private void onLocalSubtitlePicked(Uri uri) {
        if (pickerGeneration != subtitleSelectionSeq || pickerStream != streamSessionSeq) return;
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
        final long renderedStream = streamSessionSeq;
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
                if (renderedStream != streamSessionSeq) return;                String url = urlEt.getText().toString().trim();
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
                    if (renderedStream != streamSessionSeq) return;                    String url = urlEt.getText().toString().trim();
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
        beginSubtitleSelection();
        Models.SubtitleItem item = new Models.SubtitleItem();
        item.url = url;
        item.name = name;
        item.format = format;
        currentSubtitles.add(item);
        int newIdx = currentSubtitles.size() - 1;
        // 0ms decoupled external subtitle activation — ZERO ExoPlayer reload or buffering!
        activateExternalSubtitleTrack(newIdx, true);
    }

    private void showAudioTrackPanel(View returnFocus) {
        final long renderedStream = streamSessionSeq;
        if (playerEngine != ExoPlayerHolder.ENGINE_EXO || player == null) return;
        List<ExoPlayerHolder.AudioTrackOption> tracks = ExoPlayerHolder.extractAudioTracks(player);
        if (tracks.size() <= 1) {
            Toast.makeText(this, "当前片源只有一条音轨", Toast.LENGTH_SHORT).show();
            return;
        }
        List<ModalChoice> items = new ArrayList<>();
        for (ExoPlayerHolder.AudioTrackOption track : tracks) {
            final Object renderedFormat = mediaTrack(track.groupIndex, track.trackIndex);
            items.add(new ModalChoice(track.label, track.detail, track.selected, () -> {
                if (renderedFormat == null || !currentTrack(renderedStream, renderedFormat,
                        mediaTrack(track.groupIndex, track.trackIndex))) return;
                if (ExoPlayerHolder.selectAudioTrack(player, track.groupIndex, track.trackIndex)) {
                    showCenterBanner("音轨：" + track.label);
                    hideCenterBannerDelayed();
                }
            }));
        }
        if (BuildConfig.IS_TV) {
            showTvModalPanel("音轨切换", "选择后不中断视频播放", items, returnFocus);
        } else {
            showMobileListSideSheet("音轨切换", tracks.size() + " 条", items);
        }
        onlineSubOverlayRef = activeModalOverlay;
    }

    // ==================== TV QUICK MENU (MENU KEY) ====================

    private void showTvQuickMenu() {
        List<ModalChoice> items = new ArrayList<>();
        items.add(ModalChoice.header("快捷播放操控"));
        items.add(new ModalChoice("字幕选择（内嵌 / 外挂 / 在线搜 / 样式）",
                subtitleBtn != null ? subtitleBtn.getText().toString() : "选择或搜索字幕",
                false, () -> showSubtitlePicker(subtitleBtn)));
        items.add(new ModalChoice("弹幕设置（开关 / 透明度 / 区域）",
                danmakuBtn != null ? danmakuBtn.getText().toString() : "弹幕设置",
                false, () -> showDanmakuPanel(danmakuBtn)));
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
        if (playerEngine == ExoPlayerHolder.ENGINE_EXO && player != null
                && ExoPlayerHolder.extractAudioTracks(player).size() > 1) {
            items.add(new ModalChoice("音轨切换", "国语 / 粤语 / 英语等多音轨",
                    false, () -> showAudioTrackPanel(playPauseBtn)));
        }
        items.add(new ModalChoice("切换倍速（当前 " + String.format(Locale.US, "%.2gx", currentSpeed) + "）",
                "循环 0.75x / 1.0x / 1.25x / 1.5x / 2.0x / 3.0x",
                false, this::cycleSpeed));
        items.add(new ModalChoice("画面比例（当前 " + ExoPlayerHolder.scalingLabel(scalingModeIdx) + "）",
                "循环 适应 / 铺满 / 裁剪",
                false, this::cycleScaling));
        items.add(new ModalChoice("设为片头（当前 " + Models.formatDuration(introSkipMs) + "）",
                "从当前位置自动跳过后续集片头", false, () -> {
                    if (!markBoundary(true)) return;
                    showCenterBanner("片头已设为 " + Models.formatDuration(introSkipMs));
                    hideCenterBannerDelayed();
                }));
        items.add(new ModalChoice("设为片尾（当前 " + Models.formatDuration(outroSkipMs) + "）",
                "到达片尾时提前切换下一集", false, () -> {
                    if (!markBoundary(false)) return;
                    showCenterBanner("片尾已设为 " + Models.formatDuration(outroSkipMs));
                    hideCenterBannerDelayed();
                }));
        items.add(new ModalChoice("清除片头片尾", "恢复完整播放", false, () -> {
            introSkipMs = 0L;
            outroSkipMs = 0L;
            saveIntroOutroMarkers();
            showCenterBanner("已清除片头片尾标记");
            hideCenterBannerDelayed();
        }));
        showChoicePanel("快捷菜单", "方向键上下选择 · 确认键执行 · 返回键关闭", items, playPauseBtn);
    }

    // ==================== EPISODE / LINE / QUALITY PICKERS ====================

    private void showEpisodePicker(View returnFocus) {
        showEpisodePickerForLine(lineIndex, returnFocus, false);
    }

    /** R2-HIG-04: Allows browsing a candidate line's episodes without releasing the current player until confirmed. */
    private void showEpisodePickerForLine(int targetLineIdx, View returnFocus, boolean isCandidateSwitch) {
        if (detail == null || targetLineIdx < 0 || targetLineIdx >= detail.playLines.size()) return;
        Models.PlayLine line = detail.playLines.get(targetLineIdx);
        if (BuildConfig.IS_TV) {
            showTvEpisodeGridModal(line, targetLineIdx, returnFocus, isCandidateSwitch);
        } else {
            showMobileEpisodeSideSheet(line, targetLineIdx, isCandidateSwitch);
        }
    }

    /** Mobile Landscape Episode Side Sheet: 20-ep range tabs + 3-column pill grid (HIG-34: 48dp touch targets). */
    private void showMobileEpisodeSideSheet(Models.PlayLine line, int targetLineIdx, boolean isCandidateSwitch) {
        int total = line.episodes.size();
        int pageSize = 20;
        int pageCount = Math.max(1, (total + pageSize - 1) / pageSize);
        int initialEpIdx = isCandidateSwitch ? 0 : episodeIndex;
        final int[] curPage = new int[]{Math.min(pageCount - 1, Math.max(0, initialEpIdx) / pageSize)};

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
                boolean active = (!isCandidateSwitch && targetLineIdx == lineIndex && i == episodeIndex);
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
                    releasePlayer(false);
                    lineIndex = targetLineIdx;
                    episodeIndex = idx;
                    pendingResumeMs = 0L;
                    resetPerStreamFallbackFlags();
                    resolveAndPlayCurrent(0L);
                });
                // HIG-34: 48dp minimum touch target height for mobile episode selection
                LinearLayout.LayoutParams plp = new LinearLayout.LayoutParams(0, Theme.dp(this, 48), 1f);
                if ((i - start) % cols != cols - 1) plp.rightMargin = gap;
                row.addView(pill, plp);
            }
            if (row != null) {
                int rem = (end - start) % cols;
                if (rem != 0) {
                    for (int k = rem; k < cols; k++) {
                        View sp = new View(this);
                        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, Theme.dp(this, 48), 1f);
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
    private void showTvEpisodeGridModal(Models.PlayLine line, int targetLineIdx, View returnFocus, boolean isCandidateSwitch) {
        flushOrCancelTvSeek(true);
        dismissTvModalPanel(false);
        modalReturnFocusView = returnFocus;
        if (osdRoot instanceof ViewGroup) {
            ((ViewGroup) osdRoot).setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }

        int total = line.episodes.size();
        int pageSize = 24;
        int pageCount = Math.max(1, (total + pageSize - 1) / pageSize);
        int initialEpIdx = isCandidateSwitch ? 0 : episodeIndex;
        final int[] curPage = new int[]{Math.min(pageCount - 1, Math.max(0, initialEpIdx) / pageSize)};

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
                boolean active = (!isCandidateSwitch && targetLineIdx == lineIndex && i == episodeIndex);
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
                    releasePlayer(false);
                    lineIndex = targetLineIdx;
                    episodeIndex = idx;
                    pendingResumeMs = 0L;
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

    /**
     * HIG-37: Matches the active episode on a target play line strictly:
     * 1) Unique exact normalized title match (duplicate identical titles return -1 -> manual pick).
     * 2) Unique exact (season, episode) match across the entire list BEFORE any unknown-season fallback.
     * 3) Unique unambiguous unknown-season match ONLY when no conflicting known season exists (including S01 vs S02!).
     * 4) Non-numeric distinct titles or unverified names NEVER fall back by raw index (return -1 -> manual pick from 00:00).
     */
    public static int findMatchingEpisodeIndex(Models.PlayLine targetLine, String currentEpName, int currentIdx) {
        if (targetLine == null || targetLine.episodes == null || targetLine.episodes.isEmpty()) {
            return -1;
        }
        String normCur = currentEpName != null ? currentEpName.trim().toLowerCase(Locale.ROOT) : "";
        if (normCur.isEmpty()) {
            return -1;
        }
        int exactTitleHit = -1;
        int exactTitleCount = 0;
        for (int i = 0; i < targetLine.episodes.size(); i++) {
            String n = targetLine.episodes.get(i).name;
            if (n != null && n.trim().toLowerCase(Locale.ROOT).equals(normCur)) {
                exactTitleHit = i;
                exactTitleCount++;
            }
        }
        if (exactTitleCount == 1) {
            return exactTitleHit;
        }
        if (exactTitleCount > 1) {
            // Ambiguous duplicate exact titles (different URLs) -> let user pick manually!
            return -1;
        }
        int[] curSE = extractSeasonAndEpisode(normCur);
        if (curSE[1] > 0) {
            int exactSeasonHit = -1;
            int exactSeasonCount = 0;
            int unknownSeasonHit = -1;
            int unknownSeasonCount = 0;
            // HIG-37: Collect ALL known seasons across the ENTIRE target line BEFORE filtering by
            // episode number so S01E02 against [S02E01, 第2集, S02E03] detects the Season 2 conflict!
            java.util.HashSet<Integer> allKnownSeasons = new java.util.HashSet<>();
            for (int i = 0; i < targetLine.episodes.size(); i++) {
                String n = targetLine.episodes.get(i).name;
                if (n == null) continue;
                int[] candSE = extractSeasonAndEpisode(n.trim().toLowerCase(Locale.ROOT));
                if (candSE[0] > 0) {
                    allKnownSeasons.add(candSE[0]);
                }
                if (candSE[1] != curSE[1]) continue;
                if (curSE[0] > 0) {
                    if (candSE[0] == curSE[0]) {
                        exactSeasonHit = i;
                        exactSeasonCount++;
                    } else if (candSE[0] < 0) {
                        unknownSeasonHit = i;
                        unknownSeasonCount++;
                    }
                } else {
                    if (candSE[0] > 0) {
                        exactSeasonHit = i;
                        exactSeasonCount++;
                    } else {
                        unknownSeasonHit = i;
                        unknownSeasonCount++;
                    }
                }
            }
            if (curSE[0] > 0) {
                if (exactSeasonCount == 1) {
                    return exactSeasonHit;
                }
                if (exactSeasonCount > 1) {
                    return -1;
                }
                // Reject unknown-season fallback whenever ANY conflicting known season exists in the line!
                boolean anyOtherSeason = false;
                for (Integer s : allKnownSeasons) {
                    if (s != curSE[0]) {
                        anyOtherSeason = true;
                        break;
                    }
                }
                if (!anyOtherSeason && unknownSeasonCount == 1) {
                    return unknownSeasonHit;
                }
                return -1;
            }
            // Current episode has unknown season
            if (allKnownSeasons.size() > 1) {
                return -1;
            }
            int totalHits = exactSeasonCount + unknownSeasonCount;
            if (totalHits == 1) {
                return exactSeasonCount == 1 ? exactSeasonHit : unknownSeasonHit;
            }
            return -1;
        }
        // Distinct non-numeric titles must NEVER inherit playback time by raw index.
        return -1;
    }

    /** Returns {season (-1 if unspecified), episode (-1 if unspecified)}. */
    private static int[] extractSeasonAndEpisode(String name) {
        if (name == null || name.isEmpty()) return new int[]{-1, -1};
        String cleaned = name.replaceAll("\\b(480|720|1080|2160)[pi]?\\b", "")
                .replaceAll("\\b[248]k\\b", "")
                .replaceAll("\\bh\\.?26[45]\\b", "");
        // Explicit S01E02 / S1E2 pattern first so season digits never get mistaken for episode number
        java.util.regex.Matcher se = java.util.regex.Pattern
                .compile("\\bs\\s*0*(\\d{1,2})\\s*[-_.]?\\s*e(?:p)?\\s*0*(\\d{1,4})\\b").matcher(cleaned);
        if (se.find()) {
            try {
                return new int[]{Integer.parseInt(se.group(1)), Integer.parseInt(se.group(2))};
            } catch (Throwable ignored) {
            }
        }
        int season = -1;
        java.util.regex.Matcher sm = java.util.regex.Pattern
                .compile("(?:第\\s*0*(\\d{1,2})\\s*季|\\bs\\s*0*(\\d{1,2})\\b)").matcher(cleaned);
        if (sm.find()) {
            String sg = sm.group(1) != null ? sm.group(1) : sm.group(2);
            try {
                season = Integer.parseInt(sg);
            } catch (Throwable ignored) {
            }
            cleaned = cleaned.substring(0, sm.start()) + " " + cleaned.substring(sm.end());
        }
        java.util.regex.Matcher em = java.util.regex.Pattern
                .compile("(?:第\\s*0*|e(?:p)?\\s*0*|\\b0*)(\\d{1,4})(?:\\s*[集话期]|\\b)").matcher(cleaned);
        if (em.find()) {
            try {
                return new int[]{season, Integer.parseInt(em.group(1))};
            } catch (Throwable ignored) {
            }
        }
        return new int[]{season, -1};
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
                        if (idx == lineIndex) return;
                        long curPos = getActivePositionMs();
                        String prevEpName = (detail != null && lineIndex < detail.playLines.size()
                                && episodeIndex < detail.playLines.get(lineIndex).episodes.size())
                                ? detail.playLines.get(lineIndex).episodes.get(episodeIndex).name
                                : "";
                        Models.PlayLine nextLine = detail.playLines.get(idx);
                        int matchedIdx = findMatchingEpisodeIndex(nextLine, prevEpName, episodeIndex);
                        if (matchedIdx >= 0) {
                            flushOrCancelTvSeek(false);
                            releasePlayer(false);
                            lineIndex = idx;
                            episodeIndex = matchedIdx;
                            resetPerStreamFallbackFlags();
                            resolveAndPlayCurrent(curPos);
                        } else {
                            // R2-HIG-04 + HIG-37: Keep current player & playback intact while offering candidate line's picker;
                            // canceling leaves original playback untouched!
                            Toast.makeText(this, "新线路未找到「" + prevEpName + "」，请选择剧集从头播放（取消则继续当前播放）", Toast.LENGTH_LONG).show();
                            setOsdVisible(true);
                            showEpisodePickerForLine(idx, epPickerBtn != null ? epPickerBtn : playPauseBtn, true);
                        }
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
        onlineSubOverlayRef = null;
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
        ViewCompat.setElevation(scrim, Theme.dp(this, 24));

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
            ViewGroup.LayoutParams oldLp = pinnedTop.getLayoutParams();
            int pinnedHeight = oldLp != null && oldLp.height > 0
                    ? oldLp.height : ViewGroup.LayoutParams.WRAP_CONTENT;
            LinearLayout.LayoutParams pLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, pinnedHeight);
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
        rootContainer.bringChildToFront(scrim);
        ViewCompat.requestApplyInsets(drawer);
        hideSystemBars();

        // Smooth Apple ease-out slide-in from trailing edge
        boolean animate = false;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            float scale = 1f;
            try {
                scale = Settings.Global.getFloat(getContentResolver(),
                        Settings.Global.ANIMATOR_DURATION_SCALE, 1f);
            } catch (Throwable ignored) {
            }
            animate = PlaybackUiPolicy.shouldAnimateSheet(
                    true, ValueAnimator.areAnimatorsEnabled(), scale);
        }
        if (animate) {
            scrim.setAlpha(0f);
            drawer.setTranslationX(drawerW);
            scrim.animate().alpha(1f).setDuration(180).setInterpolator(Theme.easeOut()).start();
            drawer.animate().translationX(0f).setDuration(220).setInterpolator(Theme.easeOut()).start();
        } else {
            scrim.setAlpha(1f);
            drawer.setTranslationX(0f);
        }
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
            seg.setMinHeight(Theme.dp(this, 32));
            seg.setPadding(Theme.dp(this, 4), Theme.dp(this, 6), Theme.dp(this, 4), Theme.dp(this, 6));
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
        handler.removeCallbacks(hideUnlockBtnTask);
        if (locked) {
            setOsdVisible(false);
            if (unlockFloatingBtn != null) {
                unlockFloatingBtn.animate().cancel();
                unlockFloatingBtn.setAlpha(1f);
                unlockFloatingBtn.setVisibility(View.VISIBLE);
                handler.postDelayed(hideUnlockBtnTask, 3000L);
            }
            showCenterBanner("屏幕已锁定（轻点左侧解锁）");
            hideCenterBannerDelayed();
        } else {
            if (unlockFloatingBtn != null) {
                unlockFloatingBtn.animate().cancel();
                unlockFloatingBtn.setVisibility(View.GONE);
            }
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
        releasePlayer(false);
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
        updatePipParams();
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
        updatePipParams();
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
        if (ev.getActionMasked() == MotionEvent.ACTION_CANCEL || activeModalOverlay != null || screenLocked) {
            cancelStageTaps();
            handler.removeCallbacks(hold2xTask);
        }
        if ((activeModalOverlay != null || screenLocked) && gestureMode != 0) {
            if (gestureMode == 4 && hasActivePlayer()) applyActiveSpeed(currentSpeed);
            gestureMode = 0;
            hideCenterBannerDelayed();
        }
        if (BuildConfig.IS_TV || activeModalOverlay != null) return false;
        if (screenLocked) {
            if (ev.getActionMasked() == MotionEvent.ACTION_UP && unlockFloatingBtn != null) {
                handler.removeCallbacks(hideUnlockBtnTask);
                unlockFloatingBtn.animate().cancel();
                unlockFloatingBtn.setAlpha(1f);
                unlockFloatingBtn.setVisibility(View.VISIBLE);
                handler.postDelayed(hideUnlockBtnTask, 3000L);
                showCenterBanner("屏幕已锁定");
                hideCenterBannerDelayed();
            }
            return true;
        }
        int w = Math.max(1, v.getWidth());
        int h = Math.max(1, v.getHeight());
        switch (ev.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                if (pendingSingleTapTask != null) handler.removeCallbacks(pendingSingleTapTask);
                taps.down(ev.getEventTime());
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
                    cancelStageTaps();
                    if (Math.abs(dx) >= Math.abs(dy)) {
                        if (PlaybackUiPolicy.seekAction(systemState, false) == PlaybackUiPolicy.SeekAction.BLOCK) {
                            gestureMode = -1;
                            return true;
                        }
                        gestureMode = 1;
                    } else if (touchStartX < w * 0.5f) {
                        gestureMode = 2;
                    } else {
                        gestureMode = 3;
                    }
                }
                if (gestureMode == 1 && !systemState.terminal() && hasActivePlayer()) {
                    long dur = getActiveDurationMs();
                    long deltaMs = (long) ((dx / w) * 120_000L);
                    gestureSeekTarget = Math.max(0L, dur > 0 ? Math.min(dur, gestureStartPos + deltaMs) : gestureStartPos + deltaMs);
                    showSeekBanner(Models.formatDuration(gestureSeekTarget) + " / " + Models.formatDuration(dur));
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
                if (gestureMode == 1 && !systemState.terminal() && hasActivePlayer()) {
                    seekActiveTo(gestureSeekTarget);
                } else if (gestureMode == 4 && hasActivePlayer()) {
                    applyActiveSpeed(currentSpeed);
                } else if (gestureMode == 0 && ev.getEventTime() - ev.getDownTime() <= PlaybackUiPolicy.TapSequence.WINDOW) {
                    if (taps.finishDouble(ev.getEventTime())) {
                        int action = PlaybackUiPolicy.doubleTapAction(ev.getX(), w);
                        if (action != 0 && (PlaybackUiPolicy.seekAction(systemState, false)
                                == PlaybackUiPolicy.SeekAction.BLOCK || !hasActivePlayer())) return true;
                        if (action < 0 && hasActivePlayer()) {
                            long target = Math.max(0L, getActivePositionMs() - 10_000L);
                            if (!seekActiveTo(target)) return true;
                            showCenterBanner("快退 10 秒 · " + Models.formatDuration(target));
                            hideCenterBannerDelayed();
                        } else if (action > 0 && hasActivePlayer()) {
                            long duration = getActiveDurationMs();
                            long target = getActivePositionMs() + 10_000L;
                            if (duration > 0L) target = Math.min(duration, target);
                            if (!seekActiveTo(target)) return true;
                            showCenterBanner("快进 10 秒 · " + Models.formatDuration(target));
                            hideCenterBannerDelayed();
                        } else {
                            togglePlayPause();
                        }
                    } else {
                        final long tapSeq = taps.sequence();
                        pendingSingleTapTask = () -> {
                            if (!taps.canFire(tapSeq)) return;
                            taps.cancel();
                            if (!screenLocked && activeModalOverlay == null) setOsdVisible(!osdVisible);
                        };
                        handler.postDelayed(pendingSingleTapTask, PlaybackUiPolicy.TapSequence.WINDOW);
                    }
                } else cancelStageTaps();
                if (gestureMode != 0) hideCenterBannerDelayed();
                gestureMode = 0;
                return true;

            case MotionEvent.ACTION_CANCEL:
                if (gestureMode == 4 && hasActivePlayer()) {
                    applyActiveSpeed(currentSpeed);
                }
                if (gestureMode != 0) hideCenterBannerDelayed();
                gestureMode = 0;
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
        if (keyCode == KeyEvent.KEYCODE_MEDIA_PLAY) {
            resumeOrReplayOutput();
            return true;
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
            // HIG-36: One layer per Back; exit cleanly when no overlay is open
            if (osdVisible) {
                setOsdVisible(false);
                return true;
            }
            finishWithOptionalHandoff();
            return true;
        }
        return super.onKeyDown(keyCode, event);
    }

    private void stepTvAccumulativeSeek(long deltaMs) {
        if (restoreTerminalSeek()) return;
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
        showSeekBanner(arrow + " · " + Models.formatDuration(target)
                + (dur > 0 ? (" / " + Models.formatDuration(dur)) : ""));
        handler.removeCallbacks(commitTvSeekTask);
        handler.postDelayed(commitTvSeekTask, 420L);
    }

    private void flushOrCancelTvSeek(boolean commit) {
        handler.removeCallbacks(commitTvSeekTask);
        if (!commit && seekBanner.cancel()) hideCenterBanner();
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
        updateSubtitleAndDanmakuBounds();
    }

    private void scheduleHideOsd() {
        handler.removeCallbacks(hideOsdTask);
        if (activeModalOverlay == null) {
            handler.postDelayed(hideOsdTask, BuildConfig.IS_TV ? 6000L : 5000L);
        }
    }

    private void showSeekBanner(String text) {
        showCenterBanner(text);
        seekBanner.show(true);
    }

    private void showCenterBanner(String text) {
        centerBanner.showTemporary(text);
        renderCenterBanner(text);
    }

    private void showPersistentErrorBanner(String text) {
        centerBanner.showError(text);
        renderCenterBanner(text);
    }

    private void renderCenterBanner(String text) {
        seekBanner.show(false);
        handler.removeCallbacks(hideCenterBannerTask);
        statusCenterView.setText(text);
        statusCenterView.setVisibility(View.VISIBLE);
    }

    private void hideCenterBanner() {
        seekBanner.show(false);
        handler.removeCallbacks(hideCenterBannerTask);
        statusCenterView.setVisibility(View.GONE);
    }

    private void hideCenterBannerDelayed() {
        handler.removeCallbacks(hideCenterBannerTask);
        handler.postDelayed(hideCenterBannerTask, PlaybackUiPolicy.CenterBanner.DELAY_MS);
    }

    private void hideCenterBannerAfterDelay() {
        seekBanner.show(false);
        String message = centerBanner.onTimeout(systemState);
        if (message != null) {
            renderCenterBanner(message);
        } else {
            statusCenterView.setVisibility(View.GONE);
        }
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
        pendingForegroundHandoff = false;
        pipTransitionRequested = false;
        endBackgroundAudio();
        autoPipEnabled = ExoPlayerHolder.loadAutoPipEnabled(this);
        backgroundPlaybackEnabled = ExoPlayerHolder.loadBackgroundPlaybackEnabled(this);
        leaveBehavior = ExoPlayerHolder.loadLeaveBehavior(this);
        boolean stillInPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode();
        if (!stillInPip) {
            wasInPipMode = false;
            ActivePlaybackSession.get().setPipActive(playerOwnerToken, false);
        }
        hideSystemBars();
        if (pausedByLifecycle && (exoReadyForOutput() || systemState.canStart())) startOutput();
        // onCreate/onPrepared can run before the first RESUMED callback.  Give a prepared
        // stream one consistent foreground opportunity to acquire focus and start, while
        // respecting explicit user pauses and audio interruptions.
        if (!stillInPip && !pausedByLifecycle && !userPaused && !interruptedByAudio
                && !isActivePlaying()
                && (exoReadyForOutput()
                || (systemPlayer != null && hasPreparedCurrent && systemState.canStart()))) {
            startOutput();
        }
        syncPlayPauseLabel();
        updatePipParams();
    }

    private boolean isPipSupported() {
        return !BuildConfig.IS_TV
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && getPackageManager().hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE);
    }

    private Rational computePipAspectRatio() {
        int w = videoWidth > 0 ? videoWidth : 16;
        int h = videoHeight > 0 ? videoHeight : 9;
        float ratio = ExoPlayerHolder.clampPipAspectRatio((float) w / (float) h);
        if (ratio <= ExoPlayerHolder.MIN_PIP_ASPECT_RATIO) return new Rational(100, 239);
        if (ratio >= ExoPlayerHolder.MAX_PIP_ASPECT_RATIO) return new Rational(239, 100);
        return new Rational(w, h);
    }

    private PictureInPictureParams buildPipParams() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return null;
        PictureInPictureParams.Builder b = new PictureInPictureParams.Builder()
                .setAspectRatio(computePipAspectRatio());

        List<RemoteAction> actions = new ArrayList<>();
        boolean playing = isActivePlaying();
        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT
                | (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M ? PendingIntent.FLAG_IMMUTABLE : 0);

        int epCount = (detail != null && lineIndex >= 0 && lineIndex < detail.playLines.size())
                ? detail.playLines.get(lineIndex).episodes.size() : 0;
        if (epCount > 1 && episodeIndex > 0) {
            Intent prevIt = new Intent(ACTION_PIP_CONTROL).setPackage(getPackageName())
                    .putExtra(EXTRA_PIP_CMD, PIP_CMD_PREV);
            actions.add(new RemoteAction(
                    Icon.createWithResource(this, android.R.drawable.ic_media_previous),
                    "上一集", "播放上一集",
                    PendingIntent.getBroadcast(this, 101, prevIt, piFlags)));
        }

        Intent toggleIt = new Intent(ACTION_PIP_CONTROL).setPackage(getPackageName())
                .putExtra(EXTRA_PIP_CMD, PIP_CMD_TOGGLE);
        actions.add(new RemoteAction(
                Icon.createWithResource(this, playing ? android.R.drawable.ic_media_pause : android.R.drawable.ic_media_play),
                playing ? "暂停" : "播放", playing ? "暂停播放" : "继续播放",
                PendingIntent.getBroadcast(this, 102, toggleIt, piFlags)));

        if (epCount > 1 && episodeIndex + 1 < epCount) {
            Intent nextIt = new Intent(ACTION_PIP_CONTROL).setPackage(getPackageName())
                    .putExtra(EXTRA_PIP_CMD, PIP_CMD_NEXT);
            actions.add(new RemoteAction(
                    Icon.createWithResource(this, android.R.drawable.ic_media_next),
                    "下一集", "播放下一集",
                    PendingIntent.getBroadcast(this, 103, nextIt, piFlags)));
        }
        b.setActions(actions);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            boolean canAuto = autoPipEnabled
                    && playing
                    && !isFinishing()
                    && !handedOffBackToDetail
                    && qrOverlayScrim == null;
            b.setAutoEnterEnabled(canAuto);
            b.setSeamlessResizeEnabled(true);
            View stage = (playerEngine == ExoPlayerHolder.ENGINE_SYSTEM && systemSurfaceView != null)
                    ? systemSurfaceView : playerView;
            if (stage != null && stage.getWidth() > 0 && stage.getHeight() > 0) {
                Rect rect = new Rect();
                stage.getGlobalVisibleRect(rect);
                if (!rect.isEmpty()) b.setSourceRectHint(rect);
            }
        }
        return b.build();
    }

    private void updatePipParams() {
        if (!isPipSupported() || isFinishing()) return;
        try {
            PictureInPictureParams params = buildPipParams();
            if (params != null) setPictureInPictureParams(params);
        } catch (Throwable ignored) {
        }
    }

    private void enterPipNow() {
        if (!isPipSupported()) return;
        try {
            hidePipOverlaysImmediately();
            PictureInPictureParams params = buildPipParams();
            if (params != null) {
                pipTransitionRequested = true;
                publishPipWindow();
                boolean entered = enterPictureInPictureMode(params);
                if (!entered) {
                    pipTransitionRequested = false;
                    ActivePlaybackSession.get().setPipActive(playerOwnerToken, false);
                    Toast.makeText(this, "画中画不可用，请在系统设置中开启画中画权限", Toast.LENGTH_SHORT).show();
                }
            }
        } catch (Throwable ignored) {
            pipTransitionRequested = false;
            ActivePlaybackSession.get().setPipActive(playerOwnerToken, false);
        }
    }

    /** Removes every app-owned overlay before the framework captures the PiP source rect. */
    private void hidePipOverlaysImmediately() {
        dismissTvModalPanel(false);
        handler.removeCallbacks(hideOsdTask);
        if (osdRoot != null) {
            osdRoot.animate().cancel();
            osdRoot.setAlpha(0f);
            osdRoot.setVisibility(View.GONE);
        }
        osdVisible = false;
        if (unlockFloatingBtn != null) {
            unlockFloatingBtn.animate().cancel();
            unlockFloatingBtn.setVisibility(View.GONE);
        }
        hideCenterBanner();
    }

    @Override
    protected void onUserLeaveHint() {
        super.onUserLeaveHint();
        // API 31+ uses native setAutoEnterEnabled(true) for smooth gesture transition;
        // API 26-30 falls back cleanly to onUserLeaveHint().
        if (!BuildConfig.IS_TV
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                && Build.VERSION.SDK_INT < Build.VERSION_CODES.S
                && autoPipEnabled
                && !handedOffBackToDetail
                && isActivePlaying()) {
            enterPipNow();
        }
    }

    @Override
    public void onPictureInPictureModeChanged(boolean isInPictureInPictureMode, Configuration newConfig) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig);
        pipTransitionRequested = false;
        if (danmakuView != null) {
            danmakuView.setSuppressedByPip(isInPictureInPictureMode);
        }
        if (isInPictureInPictureMode) {
            wasInPipMode = true;
            publishPipWindow();
            if (pausedByLifecycle && hasActivePlayer()) startOutput();
            hidePipOverlaysImmediately();
            handler.removeCallbacks(hideUnlockBtnTask);
            if (unlockFloatingBtn != null) unlockFloatingBtn.setVisibility(View.GONE);
            hideCenterBanner();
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
            applyAllSubtitleStyles();
            syncPlayPauseLabel();
            if (screenLocked && unlockFloatingBtn != null) {
                unlockFloatingBtn.setAlpha(1f);
                unlockFloatingBtn.setVisibility(View.VISIBLE);
                handler.postDelayed(hideUnlockBtnTask, 3000L);
            }
            updatePipParams();
        }
    }

    private String skipMarkerPrefsKey() {
        return "skip_markers_" + PlaybackUiPolicy.seriesMarkerKey(
                detail != null ? detail.siteKey : "", detail != null ? detail.vodId : "");
    }

    private void resetEpisodeSkipState() {
        skips.reset();
        if (ActivePlaybackSession.get().isOwnedByActivePip(playerOwnerToken)) publishPipWindow();
        if (detail == null) {
            introSkipMs = 0L;
            outroSkipMs = 0L;
            return;
        }
        android.content.SharedPreferences sp = getSharedPreferences("dragonfly_player_prefs", MODE_PRIVATE);
        String key = skipMarkerPrefsKey();
        String legacy = "skip_markers_" + (detail != null ? detail.siteKey : "") + "_"
                + (detail != null ? detail.vodId : "") + "_" + lineIndex + "_" + episodeIndex;
        introSkipMs = Math.max(0L, sp.contains(key + "_intro")
                ? sp.getLong(key + "_intro", 0L) : sp.getLong(legacy + "_intro", 0L));
        outroSkipMs = Math.max(0L, sp.contains(key + "_outro")
                ? sp.getLong(key + "_outro", 0L) : sp.getLong(legacy + "_outro", 0L));
    }

    private void saveIntroOutroMarkers() {
        getSharedPreferences("dragonfly_player_prefs", MODE_PRIVATE).edit()
                .putLong(skipMarkerPrefsKey() + "_intro", Math.max(0L, introSkipMs))
                .putLong(skipMarkerPrefsKey() + "_outro", Math.max(0L, outroSkipMs))
                .apply();
    }

    private boolean markBoundary(boolean intro) {
        long duration = getActiveDurationMs();
        long pos = getActivePositionMs();
        long nextIntro = intro ? pos : introSkipMs;
        long nextOutro = intro ? outroSkipMs : duration - pos;
        if (pos <= 0 || pos >= duration || !PlaybackUiPolicy.validMarkers(duration, nextIntro, nextOutro)) {
            Toast.makeText(this, "请在正片范围内设置，片头片尾不可重叠", Toast.LENGTH_SHORT).show();
            return false;
        }
        introSkipMs = nextIntro;
        outroSkipMs = nextOutro;
        if (intro) skips.introApplied = true;
        else skips.outroApplied = true;
        saveIntroOutroMarkers();
        return true;
    }

    private void applyIntroOutroSkip(long posMs, long durationMs) {
        if (!isActivePlaying() || PlaybackUiPolicy.skipBlocked(userSeeking, gestureMode, tvSeekPending)
                || !PlaybackUiPolicy.validMarkers(durationMs, introSkipMs, outroSkipMs)) return;
        if (skips.consumeIntro(posMs, introSkipMs) && seekActiveTo(introSkipMs)) {
            showCenterBanner("已跳过片头");
            hideCenterBannerDelayed();
            return;
        }
        if (!skips.outroApplied && PlaybackUiPolicy.shouldAdvanceAtOutro(posMs, durationMs, outroSkipMs)) {
            skips.outroApplied = true;
            if (episodeIndex + 1 < detail.playLines.get(lineIndex).episodes.size()) {
                showCenterBanner("已跳过片尾，播放下一集");
                stepEpisode(1);
            }
        }
    }

    private void bindHistoryToCurrentStream() {
        activeHistoryStream = streamSessionSeq;
        activeHistoryLineIdx = lineIndex;
        activeHistoryEpIdx = episodeIndex;
    }

    private boolean canSaveCurrentProgress() {
        boolean validPlayer = player != null
                ? player.getPlayerError() == null && player.getPlaybackState() != Player.STATE_IDLE
                : systemPlayer != null && systemState.canStart();
        return PlaybackUiPolicy.canSaveProgress(hasPreparedCurrent, startedCurrent,
                activeHistoryStream == streamSessionSeq && validPlayer,
                lineIndex, episodeIndex, activeHistoryLineIdx, activeHistoryEpIdx);
    }

    private void saveCurrentProgress() {
        if (canSaveCurrentProgress()) saveWatchHistory(getActivePositionMs(), getActiveDurationMs());
    }

    private void saveWatchHistory(long posMs, long durMs) {
        if (!canSaveCurrentProgress()) return;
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
            obj.put("intro_skip_ms", introSkipMs);
            obj.put("outro_skip_ms", outroSkipMs);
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
            if (canSaveCurrentProgress()) {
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
            ActivePlaybackSession.get().syncSubtitleOffset(playerOwnerToken, subtitleOffsetMs);
            String activeDmUrl = (activeDanmakuIdx >= 0 && activeDanmakuIdx < currentDanmakuTracks.size()
                    && currentDanmakuTracks.get(activeDanmakuIdx) != null)
                    ? currentDanmakuTracks.get(activeDanmakuIdx).url
                    : "";
            ActivePlaybackSession.get().syncDanmakuTracks(
                    playerOwnerToken, currentDanmakuTracks, activeDanmakuIdx, activeDmUrl);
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
                exoTerminalError = false;
                finish();
                return;
            }
        }
        finish();
    }

    private void releasePlayer(boolean stopBackgroundService) {
        ActivePlaybackSession session = ActivePlaybackSession.get();
        ActivePlaybackSession.PipClosedSnapshot closed = null;
        // Snapshot and persist the same sample before invalidating this stream's generation.
        if (detail != null && canSaveCurrentProgress()) {
            long pos = getActivePositionMs(), dur = getActiveDurationMs();
            saveWatchHistory(pos, dur);
            if (stopBackgroundService && session.isOwnedByActivePip(playerOwnerToken)) {
                closed = new ActivePlaybackSession.PipClosedSnapshot(session.getPipWindowGen(),
                        detail.siteKey, detail.vodId, detail.playLines.get(lineIndex).flag, lineIndex,
                        episodeIndex, pos, dur, false);
            }
        }
        if (stopBackgroundService) {
            endBackgroundAudio();
            focus.abandon();
        }
        handler.removeCallbacks(tickTask);
        handler.removeCallbacks(showLoadingSpinnerTask);
        flushOrCancelTvSeek(false);
        invalidateOnlineSubtitleWork();
        clearExternalSubtitle(false);
        if (pendingRetry != null) handler.removeCallbacks(pendingRetry);
        pendingRetry = null;
        handler.removeCallbacks(hold2xTask);
        gestureMode = 0;
        if (player != null) {
            try {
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
            exoTerminalError = false;
        } else if (!handedOffBackToDetail) {
            ActivePlaybackSession.get().releaseIfOwned(playerOwnerToken);
        }
        if (systemPlayer != null) {
            try {
                systemPlayer.release();
            } catch (Throwable ignored) {
            }
            systemPlayer = null;
        }
        centerBanner.clear();
        systemState = SystemState.SYS_IDLE;
        exoTerminalError = false;
        pendingForegroundHandoff = hasPreparedCurrent = startedCurrent = false;
        if (stopBackgroundService) session.clearPipActiveWithSnapshot(playerOwnerToken, closed);
    }

    @Override
    protected void onPause() {
        super.onPause();
        cancelStageTaps();
        pendingForegroundHandoff = false;
        inForeground = false;
        if (handedOffBackToDetail || ActivePlaybackSession.get().isHandingOffFrom(playerOwnerToken)) {
            return;
        }
        boolean inPip = pipTransitionRequested
                || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
        if (isFinishing() || inPip) return;
        boolean wantsPlayback = !PlaybackUiPolicy.exoBlocksOutput(player != null, exoTerminalError) && !userPaused && !interruptedByAudio
                && (activePlayCancel != null || pendingRetry != null
                || (exoReadyForOutput() && player.getPlayWhenReady())
                || (systemPlayer != null && systemState.canStart() && isActivePlaying())
                || (systemPlayer != null && systemState == SystemState.SYS_PREPARING));
        if (wantsPlayback && backgroundPlaybackEnabled) {
            backgroundAudioActive = true;
            ActivePlaybackSession.get().setBackgroundPlaybackAllowed(playerOwnerToken, true);
            updateBackgroundNotification();
        } else if (wantsPlayback) {
            pausedByLifecycle = true;
            pauseOutput();
            focus.abandon();
            saveCurrentProgress();
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        pendingForegroundHandoff = false;
        boolean inPip = pipTransitionRequested
                || (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode());
        if (PlaybackUiPolicy.shouldReleasePipAfterStop(wasInPipMode, inPip)
                && !handedOffBackToDetail) {
            // User dismissed the floating PiP window: pause, persist watch history, and finish cleanly
            wasInPipMode = false;
            releasePlayer(true);
            clearPipWindow();
            if (!isFinishing()) finish();
            return;
        }
        if (!inPip && !backgroundPlaybackEnabled && !handedOffBackToDetail) {
            ActivePlaybackSession.get().pauseIfStillOwnedOnStop(playerOwnerToken);
        }
    }

    @Override
    protected void onDestroy() {
        cancelStageTaps();
        if (becomingNoisyRegistered) {
            try {
                unregisterReceiver(becomingNoisyReceiver);
            } catch (Throwable ignored) {
            }
            becomingNoisyRegistered = false;
        }
        focus.abandon();
        if (pipReceiverRegistered) {
            try {
                unregisterReceiver(pipActionReceiver);
            } catch (Throwable ignored) {
            }
            pipReceiverRegistered = false;
        }
        if (activeOnlineSubSearch != null) {
            activeOnlineSubSearch.cancel();
            activeOnlineSubSearch = null;
        }
        if (activeOnlineSubResolve != null) {
            activeOnlineSubResolve.cancel();
            activeOnlineSubResolve = null;
        }
        cancelActivePlayResolve();
        cancelExternalSubtitleLoad();
        cancelDanmakuLoad();
        handler.removeCallbacksAndMessages(null);
        endBackgroundAudio();
        if (!handedOffBackToDetail) {
            releasePlayer(true);
        }
        ActivePlaybackSession.get().setPipActive(playerOwnerToken, false);
        super.onDestroy();
    }
}
