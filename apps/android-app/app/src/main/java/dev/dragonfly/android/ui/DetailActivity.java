package dev.dragonfly.android.ui;

import android.content.Context;
import android.content.Intent;
import android.content.pm.ActivityInfo;
import android.content.res.Configuration;
import android.graphics.Typeface;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.Button;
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
import androidx.core.view.ViewCompat;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.ui.PlayerView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;

import dev.dragonfly.android.BuildConfig;
import dev.dragonfly.android.core.CoreBridge;
import dev.dragonfly.android.core.HybridSpiderService;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.player.ActivePlaybackSession;
import dev.dragonfly.android.player.PlaybackUiPolicy.PreviewRequest;
import dev.dragonfly.android.player.ExoPlayerHolder;
import dev.dragonfly.android.player.ExternalSubtitleEngine;
import dev.dragonfly.android.player.PlayerActivity;

/**
 * Refined Cinema Detail Screen (OLED Mobile + 10-foot Android TV):
 * - Edge-to-Edge WindowInsets (zero status-bar or gesture-pill overlap)
 * - Full-bleed 16:9 Preview ExoPlayer Stage on Mobile (with poster backdrop, eased top/bottom scrims,
 *   floating translucent Back & Fullscreen vector pills) / Side-by-side Cinema Stage on TV
 * - Auto-retry via local media proxy on preview playback errors
 * - Automatic Cross-Site Source Matching ("全站换源") + Douban 1-click auto-switch to playable source
 * - Clean Editorial Metadata, Expandable Synopsis, Segmented Lines & 20-Ep Range Grid
 */
@OptIn(markerClass = UnstableApi.class)
public class DetailActivity extends AppCompatActivity {
    private static final String EXTRA_SITE_KEY = "site_key";
    private static final String EXTRA_VOD_ID = "vod_id";
    private static final String EXTRA_TITLE = "title";
    private static final String EXTRA_POSTER = "poster";
    private static final String EXTRA_PLAY_FLAG = "play_flag";
    private static final String EXTRA_EPISODE_INDEX = "episode_index";
    private static final String EXTRA_RESUME_MS = "resume_ms";
    private static final String STATE_LAUNCHED_FULLSCREEN = "state_launched_fullscreen";
    private static final String STATE_SITE_KEY = "state_site_key";
    private static final String STATE_VOD_ID = "state_vod_id";

    private String currentSiteKey = "";
    private String currentVodId = "";
    private String initialTitle = "";
    private String initialPoster = "";
    private String preferredPlayFlag = "";
    private int preferredEpIndex = -1;
    private long resumeMs = 0L;
    private boolean launchedFullscreen = false;
    private boolean launchingFullscreenGuard = false;
    private int doubanCandidateIndex = 0;

    private Models.VodDetailItem detail;
    private int selectedLineIdx = 0;
    private int selectedEpIdx = 0;
    private boolean reverseEpisodes = false;
    private boolean synopsisExpanded = false;
    private boolean isFavorited = false;
    private int rangeIdx = 0;
    private boolean autoSwitchedFromDouban = false;
    /** R3-HIG-04 + R4-HIG-02: Separate auto-takeover permission and in-flight candidate state from manual selection. */
    private boolean altAutoSearchActive = false;
    private boolean altAutoCandidateInFlight = false;
    private long altAutoCandidateReqSeq = 0L;
    private Button fullscreenBtnRef;
    private final List<Button> lineButtons = new ArrayList<>();

    private static final long PREVIEW_REBUFFER_SPINNER_DELAY_MS = 380L;
    private static final long PREVIEW_SUB_TICK_MS = 200L;

    private final String detailOwnerToken =
            "detail@" + System.identityHashCode(this) + ":" + System.nanoTime();
    private final Handler uiHandler = new Handler(Looper.getMainLooper());
    private Player.Listener previewPlayerListener;
    private boolean previewPrepared = false;
    private boolean previewUseProxy = false;
    private int previewDecoderMode = ExoPlayerHolder.DECODER_AUTO;
    private int previewActiveExtSubIdx = ActivePlaybackSession.EXT_SUB_AUTO;
    private boolean previewUserDisabledSub = false;
    private long previewSubtitleOffsetMs = 0L;
    private final ActivePlaybackSession.OwnerDetachCallback detailDetachCallback =
            this::detachForcedFromSession;
    private ExternalSubtitleEngine.CueTrack previewExternalSubTrack;
    private ExternalSubtitleEngine.CancelToken previewSubCancel;
    private long previewSubReqSeq = 0L;
    private String lastPreviewExtSubText = "";
    private TextView previewExternalSubtitleView;

    private ExoPlayer previewPlayer;
    private PlayerView previewView;
    private ImageView previewBackdrop;
    private FrameLayout activityRoot;
    private ViewGroup mainContentContainer;
    private FrameLayout previewFrameRef;
    private LinearLayout heroRowRef;
    private LinearLayout infoColRef;
    private LinearLayout topSafeOverlayRef;
    private LinearLayout wideNavRowRef;
    private View statusBarSpacerRef;
    private LinearLayout outerLayoutRef;
    private LinearLayout bodyLayoutRef;
    private ImageView previewMuteBtn;
    private ImageView previewPlayBtn;
    private TextView synopsisToggleView;
    private boolean previewMuted = false;
    private boolean pausedByLifecycle = false;
    private boolean inForeground = false;
    private boolean deferredByPip;
    private long pendingPipWindowGen;
    private long selectionVersion;
    private String previewBoundSiteKey, previewBoundVodId, previewBoundFlag;
    private int previewBoundLineIdx, previewBoundEpIdx;
    private long previewBoundReqSeq = -1;
    private final ActivePlaybackSession.PipStateListener pipListener = new ActivePlaybackSession.PipStateListener() {
        @Override public void onPipOpened(long generation, String site, String vod) {
            // Detail may be stopped the entire time the launched player is in PiP.
            if (launchedFullscreen && site.equals(currentSiteKey) && vod.equals(currentVodId)) {
                pendingPipWindowGen = generation;
            }
        }

        @Override public void onPipClosed(long generation, ActivePlaybackSession.PipClosedSnapshot snapshot) {
            uiHandler.post(() -> {
                ActivePlaybackSession session = ActivePlaybackSession.get();
                if (inForeground && deferredByPip && !isFinishing() && !launchingFullscreenGuard
                        && !session.isPipActive() && session.getPipWindowGen() == generation) {
                    resumeDeferredPreview();
                }
            });
        }
    };

    private void resumeDeferredPreview() {
        if (detail == null || detail.playLines.isEmpty() || !detail.siteKey.equals(currentSiteKey)
                || !detail.vodId.equals(currentVodId)) return;
        deferredByPip = launchedFullscreen = pausedByLifecycle = false;
        if (previewPlayBtn != null) previewPlayBtn.setVisibility(View.VISIBLE);
        if (previewMuteBtn != null) previewMuteBtn.setVisibility(View.VISIBLE);
        previewHint.setText("正在恢复预览…");
        ActivePlaybackSession.PipClosedSnapshot snapshot = ActivePlaybackSession.get()
                .consumeClosedSnapshot(detail.siteKey, detail.vodId, pendingPipWindowGen);
        pendingPipWindowGen = 0L;
        if (snapshot == null) {
            syncLatestHistoryAndResumePreview();
            return;
        }
        // The async SQLite write may not have run yet. Invalidate any older history callback.
        ++selectionVersion;
        if (snapshot.lineIndex >= 0 && snapshot.lineIndex < detail.playLines.size()) {
            selectedLineIdx = snapshot.lineIndex;
        }
        applyHistoryMatch(snapshot.playFlag, snapshot.episodeIndex, snapshot.positionMs);
        renderPlayLines();
        renderEpisodes();
        resolveAndStartPreview();
    }

    private void invalidatePreview() {
        ++playReqSeq;
        cancelActivePreviewResolve();
        cancelPreviewExternalSub();
        previewBoundReqSeq = -1;
        previewBoundSiteKey = previewBoundVodId = previewBoundFlag = null;
        previewResolvedUrl = "";
        previewHeaders = new HashMap<>();
        previewVariants = new ArrayList<>();
        previewSubtitles = new ArrayList<>();
        previewDanmaku = new ArrayList<>();
        previewUseProxy = false;
        previewActiveExtSubIdx = ActivePlaybackSession.EXT_SUB_AUTO;
        previewUserDisabledSub = false;
        previewSubtitleOffsetMs = 0L;
    }

    private void bindPreview(PreviewRequest request) {
        previewBoundReqSeq = request.request;
        previewBoundFlag = request.flag;
        previewBoundSiteKey = request.site;
        previewBoundVodId = request.vod;
        previewBoundLineIdx = request.line;
        previewBoundEpIdx = request.episode;
    }

    private boolean previewMatches() {
        return detail != null && previewBoundReqSeq == playReqSeq
                && selectedLineIdx >= 0 && selectedLineIdx < detail.playLines.size()
                && java.util.Objects.equals(previewBoundFlag, detail.playLines.get(selectedLineIdx).flag)
                && dev.dragonfly.android.player.PlaybackUiPolicy.sameTarget(
                detail.siteKey, detail.vodId, selectedLineIdx, selectedEpIdx,
                previewBoundSiteKey, previewBoundVodId, previewBoundLineIdx, previewBoundEpIdx);
    }

    private boolean detailLoadInFlight = false;
    private boolean isWideHeroLayout = false;
    private FrameLayout qrOverlayScrim;
    private View qrReturnFocusView;
    private String previewResolvedUrl = "";
    private HashMap<String, String> previewHeaders = new HashMap<>();
    private ArrayList<Models.QualityVariant> previewVariants = new ArrayList<>();
    private ArrayList<Models.SubtitleItem> previewSubtitles = new ArrayList<>();
    private ArrayList<Models.DanmakuItem> previewDanmaku = new ArrayList<>();
    private TextView previewHint;
    private ProgressBar previewLoading;
    private final Runnable showPreviewLoadingTask = () -> {
        if (!isFinishing() && this.previewLoading != null) {
            this.previewLoading.setVisibility(View.VISIBLE);
        }
    };
    private final Runnable previewSubTickTask = new Runnable() {
        @Override
        public void run() {
            if (previewPlayer != null && previewExternalSubTrack != null && !previewUserDisabledSub) {
                long pos = Math.max(0L, previewPlayer.getCurrentPosition());
                renderPreviewExternalSubtitleAt(pos);
                uiHandler.postDelayed(this, PREVIEW_SUB_TICK_MS);
            }
        }
    };
    private long playReqSeq = 0L;
    private long detailReqSeq = 0L;
    private long altSearchSeq = 0L;
    // R3-HIG-04: Independent same-film alt-source search session so loading candidate A never
    // drops subsequent candidate batches B/C for the same film!
    private long altSearchSessionSeq = 0L;
    private boolean altSearchInFlight = false;
    private String altSearchKeyword = "";
    private final java.util.Set<String> attemptedAutoCandidates = new java.util.HashSet<>();
    private WebViewSniffer.CancelHandle activePlayCancel;

    private TextView titleView;
    private TextView metaView;
    private TextView synopsisView;
    private LinearLayout favPill;
    private TextView favPillLabel;
    private LinearLayout reversePill;
    private TextView reversePillLabel;
    private LinearLayout altSourcesRow;
    private TextView altSourcesStatus;
    private LinearLayout linesRow;
    private LinearLayout rangesRow;
    private LinearLayout episodesGrid;

    private final List<Models.VodItem> altSources = new ArrayList<>();

    public static void launch(Context ctx, String siteKey, String vodId, String title, String poster, long resumeMs) {
        launch(ctx, siteKey, vodId, title, poster, "", -1, resumeMs);
    }

    public static void launch(Context ctx, String siteKey, String vodId, String title, String poster, String playFlag, int epIdx, long resumeMs) {
        Intent it = new Intent(ctx, DetailActivity.class);
        it.putExtra(EXTRA_SITE_KEY, siteKey);
        it.putExtra(EXTRA_VOD_ID, vodId);
        it.putExtra(EXTRA_TITLE, title);
        it.putExtra(EXTRA_POSTER, poster);
        it.putExtra(EXTRA_PLAY_FLAG, playFlag != null ? playFlag : "");
        it.putExtra(EXTRA_EPISODE_INDEX, epIdx);
        it.putExtra(EXTRA_RESUME_MS, resumeMs);
        ctx.startActivity(it);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Theme.setupEdgeToEdge(this);
        if (BuildConfig.IS_TV) {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE);
        }
        currentSiteKey = getIntent().getStringExtra(EXTRA_SITE_KEY);
        currentVodId = getIntent().getStringExtra(EXTRA_VOD_ID);
        initialTitle = getIntent().getStringExtra(EXTRA_TITLE);
        initialPoster = getIntent().getStringExtra(EXTRA_POSTER);
        preferredPlayFlag = getIntent().getStringExtra(EXTRA_PLAY_FLAG);
        preferredEpIndex = getIntent().getIntExtra(EXTRA_EPISODE_INDEX, -1);
        resumeMs = Math.max(0L, getIntent().getLongExtra(EXTRA_RESUME_MS, 0L));
        if (currentSiteKey == null) currentSiteKey = "";
        if (currentVodId == null) currentVodId = "";
        if (initialTitle == null) initialTitle = "影片详情";
        if (preferredPlayFlag == null) preferredPlayFlag = "";
        if (savedInstanceState != null) {
            pendingPipWindowGen = savedInstanceState.getLong("pipWindowGen", 0L);
            launchedFullscreen = savedInstanceState.getBoolean(STATE_LAUNCHED_FULLSCREEN, false);
            String savedSite = savedInstanceState.getString(STATE_SITE_KEY, "");
            String savedVod = savedInstanceState.getString(STATE_VOD_ID, "");
            if (!savedSite.isEmpty()) currentSiteKey = savedSite;
            if (!savedVod.isEmpty()) currentVodId = savedVod;
        }

        getOnBackPressedDispatcher().addCallback(this, new OnBackPressedCallback(true) {
            @Override
            public void handleOnBackPressed() {
                if (qrOverlayScrim != null) {
                    dismissCenteredQrOverlay();
                    return;
                }
                finish();
            }
        });

        buildUi();
        ActivePlaybackSession.get().addPipListener(pipListener);
        loadDetailFor(currentSiteKey, currentVodId);
    }

    @Override
    protected void onSaveInstanceState(@NonNull Bundle outState) {
        super.onSaveInstanceState(outState);
        outState.putLong("pipWindowGen", pendingPipWindowGen);
        outState.putBoolean(STATE_LAUNCHED_FULLSCREEN, launchedFullscreen);
        outState.putString(STATE_SITE_KEY, currentSiteKey);
        outState.putString(STATE_VOD_ID, currentVodId);
    }

    @Override
    protected void onResume() {
        super.onResume();
        inForeground = true;
        launchingFullscreenGuard = false;
        if (ActivePlaybackSession.shouldDeferDetailPreview(ActivePlaybackSession.get().isPipActive())) {
            showPipPlaybackPlaceholder();
            return;
        }
        String targetSite = detail != null ? detail.siteKey : currentSiteKey;
        String targetVod = detail != null ? detail.vodId : currentVodId;
        boolean hasPendingDetailHandoff = ActivePlaybackSession.get()
                .peekPendingDetailHandoffMatch(targetSite, targetVod);

        if (hasPendingDetailHandoff) {
            pendingPipWindowGen = 0L;
            deferredByPip = false;
            launchedFullscreen = false;
            pausedByLifecycle = false;
            // 0ms zero-reload reclaim of the live ExoPlayer returning from PlayerActivity
            // (works even if DetailActivity was recreated after low-memory background kill!).
            ActivePlaybackSession reclaimed = ActivePlaybackSession.get().claimForDetail(
                    detailOwnerToken, detailDetachCallback, targetSite, targetVod);
            if (reclaimed != null && reclaimed.getPlayer() != null) {
                reclaimPreviewFromSession(reclaimed);
                return;
            }
        }

        if (deferredByPip || launchedFullscreen) {
            // Home can hide Detail for the entire PiP window lifetime.
            deferredByPip = true;
            resumeDeferredPreview();
            return;
        }
        if (pausedByLifecycle) {
            pausedByLifecycle = false;
            if (previewPlayer != null) {
                previewPlayer.play();
                syncPreviewControlIcons();
                restartPreviewSubTickIfNeeded();
            } else if (!previewResolvedUrl.isEmpty() && !ImageHelper.looksLikeQrImageUrl(previewResolvedUrl)) {
                startPreviewExo(previewResolvedUrl, previewHeaders, previewUseProxy);
            }
        }
    }

    private void showPipPlaybackPlaceholder() {
        deferredByPip = true;
        ActivePlaybackSession pip = ActivePlaybackSession.get();
        pendingPipWindowGen = !pip.isLivePip() && pip.getPipSiteKey().equals(currentSiteKey)
                && pip.getPipVodId().equals(currentVodId) ? pip.getPipWindowGen() : 0L;
        invalidatePreview();
        releasePreviewPlayer();
        hidePreviewLoadingNow();
        if (previewPlayer != null && previewView != null) {
            previewView.setPlayer(null);
        }
        if (previewBackdrop != null) {
            previewBackdrop.setVisibility(View.VISIBLE);
            previewBackdrop.setAlpha(0.55f);
        }
        if (previewHint != null) {
            String targetSite = detail != null ? detail.siteKey : currentSiteKey;
            String targetVod = detail != null ? detail.vodId : currentVodId;
            boolean sameFilmInPip = ActivePlaybackSession.get().isPipActive()
                    && targetSite.equals(ActivePlaybackSession.get().getPipSiteKey())
                    && targetVod.equals(ActivePlaybackSession.get().getPipVodId());
            previewHint.setText(ActivePlaybackSession.get().isLivePip() ? "直播画中画播放中 · 点击播放本片" : sameFilmInPip
                    ? "画中画播放中 · 点击回到全屏"
                    : "画中画正在播放其他影片 · 点击播放本片");
            previewHint.setOnClickListener(v -> openFullscreenPlayer());
        }
        if (previewPlayBtn != null) previewPlayBtn.setVisibility(View.GONE);
        if (previewMuteBtn != null) previewMuteBtn.setVisibility(View.GONE);
    }

    private int computeRangeIndexForEpisode(int epIdx, int totalEpisodes) {
        if (totalEpisodes <= 0) return 0;
        int safeEp = Math.max(0, Math.min(epIdx, totalEpisodes - 1));
        int displayPos = reverseEpisodes ? (totalEpisodes - 1 - safeEp) : safeEp;
        return displayPos / 20;
    }

    private void reclaimPreviewFromSession(ActivePlaybackSession session) {
        invalidatePreview();
        if (detail != null && !detail.playLines.isEmpty()) {
            int nextLine = Math.max(0, Math.min(session.getLineIndex(), detail.playLines.size() - 1));
            selectedLineIdx = nextLine;
            Models.PlayLine line = detail.playLines.get(selectedLineIdx);
            if (!line.episodes.isEmpty()) {
                selectedEpIdx = Math.max(0, Math.min(session.getEpisodeIndex(), line.episodes.size() - 1));
                rangeIdx = computeRangeIndexForEpisode(selectedEpIdx, line.episodes.size());
            }
            renderPlayLines();
            renderEpisodes();
        }
        ++selectionVersion;
        bindPreview(new PreviewRequest(currentSiteKey, currentVodId, session.getLineIndex(),
                session.getEpisodeIndex(), session.getPlayFlag(), selectionVersion, playReqSeq));
        previewResolvedUrl = session.getResolvedUrl();
        previewHeaders = session.getHeadersCopy();
        previewVariants = session.getVariantsCopy();
        previewSubtitles = session.getSubtitlesCopy();
        previewDanmaku = session.getDanmakuTracksCopy();
        previewActiveExtSubIdx = session.getActiveExternalSubIdx();
        previewUserDisabledSub = session.isUserDisabledSubtitles();
        previewSubtitleOffsetMs = session.getSubtitleOffsetMs();
        previewUseProxy = session.isForceLocalProxy();
        previewDecoderMode = session.getDecoderMode();
        attachPreviewPlayer(session.getPlayer(), previewUseProxy, session.isPrepared());
    }

    private void syncLatestHistoryAndResumePreview() {
        final long target = ++playReqSeq;
        CoreBridge.listHistory(40, 0, (ok, env, err) -> {
            if (isFinishing() || detail == null || target != playReqSeq || launchedFullscreen) return;
            if (ok && env != null) {
                JSONArray arr = env.optJSONArray("data");
                if (arr != null) {
                    for (int i = 0; i < arr.length(); i++) {
                        JSONObject h = arr.optJSONObject(i);
                        if (h != null && detail.siteKey.equals(h.optString("site_key", ""))
                                && detail.vodId.equals(h.optString("vod_id", ""))) {
                            applyHistoryMatch(h.optString("play_flag", ""), h.optInt("episode_index", 0), h.optLong("position_ms", 0L));
                            break;
                        }
                    }
                }
            }
            renderPlayLines();
            renderEpisodes();
            resolveAndStartPreview();
        });
    }

    private boolean applyHistoryMatch(String flag, int epIdx, long posMs) {
        if (detail == null || detail.playLines.isEmpty()) return false;
        int oldLine = selectedLineIdx, oldEp = selectedEpIdx;
        long oldResume = resumeMs;
        if (flag != null && !flag.isEmpty()) {
            for (int i = 0; i < detail.playLines.size(); i++) {
                if (flag.equals(detail.playLines.get(i).flag)) {
                    selectedLineIdx = i;
                    break;
                }
            }
        }
        Models.PlayLine line = detail.playLines.get(selectedLineIdx);
        if (epIdx >= 0 && epIdx < line.episodes.size()) {
            selectedEpIdx = epIdx;
            rangeIdx = epIdx / 20;
        }
        resumeMs = Math.max(0L, posMs);
        if (oldLine == selectedLineIdx && oldEp == selectedEpIdx && oldResume == resumeMs) return false;
        ++selectionVersion;
        invalidatePreview();
        releasePreviewPlayer();
        return true;
    }

    private void buildUi() {
        activityRoot = new FrameLayout(this);
        activityRoot.setBackgroundColor(Theme.BG_CANVAS);

        ScrollView scroll = new ScrollView(this);
        scroll.setBackgroundColor(Theme.BG_CANVAS);

        LinearLayout outer = new LinearLayout(this);
        outer.setOrientation(LinearLayout.VERTICAL);

        // Preview Stage Builder
        FrameLayout previewFrame = new FrameLayout(this);
        previewFrameRef = previewFrame;
        previewFrame.setBackgroundColor(0xFF000000);
        previewFrame.setFocusable(true);
        previewFrame.setClickable(true);
        previewFrame.setOnClickListener(v -> openFullscreenPlayer());

        previewBackdrop = new ImageView(this);
        previewBackdrop.setScaleType(ImageView.ScaleType.CENTER_CROP);
        previewBackdrop.setAlpha(0.35f);
        ImageHelper.loadPoster(previewBackdrop, initialPoster, initialTitle);
        previewFrame.addView(previewBackdrop, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        previewView = (PlayerView) getLayoutInflater().inflate(
                dev.dragonfly.android.R.layout.dragonfly_player_view, previewFrame, false);
        previewView.setUseController(false);
        previewView.setBackgroundColor(android.graphics.Color.TRANSPARENT);
        previewView.setKeepContentOnPlayerReset(true);
        previewView.setShutterBackgroundColor(android.graphics.Color.TRANSPARENT);
        ExoPlayerHolder.applySubtitleStyle(
                previewView.getSubtitleView(),
                ExoPlayerHolder.loadSubtitleStyle(this),
                BuildConfig.IS_TV);
        previewFrame.addView(previewView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Eased top & bottom scrims over preview
        View topScrim = new View(this);
        topScrim.setBackground(Theme.easedScrimTop());
        previewFrame.addView(topScrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 68), Gravity.TOP));

        View botScrim = new View(this);
        botScrim.setBackground(Theme.easedScrimBottom());
        previewFrame.addView(botScrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, Theme.dp(this, 56), Gravity.BOTTOM));

        previewLoading = new ProgressBar(this);
        previewFrame.addView(previewLoading, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        // Decoupled external subtitle overlay inside preview stage (M08: shared style/edge/position)
        previewExternalSubtitleView = new TextView(this);
        previewExternalSubtitleView.setGravity(Gravity.CENTER);
        previewExternalSubtitleView.setPadding(Theme.dp(this, 10), Theme.dp(this, 4), Theme.dp(this, 10), Theme.dp(this, 4));
        previewExternalSubtitleView.setVisibility(View.GONE);
        FrameLayout.LayoutParams pSubLp = new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
        pSubLp.bottomMargin = Theme.dp(this, 46);
        pSubLp.leftMargin = Theme.dp(this, 14);
        pSubLp.rightMargin = Theme.dp(this, 14);
        previewFrame.addView(previewExternalSubtitleView, pSubLp);
        ExoPlayerHolder.applyExternalSubtitleStyle(
                previewExternalSubtitleView,
                ExoPlayerHolder.loadSubtitleStyle(this),
                BuildConfig.IS_TV,
                true);

        // Bottom overlay bar inside preview: status hint + inline Play/Pause + Mute + Fullscreen
        LinearLayout previewBotRow = new LinearLayout(this);
        previewBotRow.setOrientation(LinearLayout.HORIZONTAL);
        previewBotRow.setGravity(Gravity.CENTER_VERTICAL);
        previewBotRow.setPadding(Theme.dp(this, 12), Theme.dp(this, 6), Theme.dp(this, 10), Theme.dp(this, 8));

        previewHint = new TextView(this);
        previewHint.setText("正在加载片源...");
        previewHint.setTextColor(Theme.TEXT_PRIMARY);
        previewHint.setTextSize(12f);
        previewHint.setSingleLine(true);
        previewHint.setEllipsize(TextUtils.TruncateAt.END);
        previewBotRow.addView(previewHint, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));

        int iconBtnDp = BuildConfig.IS_TV ? 42 : 48;
        if (!BuildConfig.IS_TV) {
            previewPlayBtn = Theme.makeIconButton(this, Icons.Name.PAUSE, Theme.TEXT_PRIMARY, 0x80090C12, "暂停预览");
            previewPlayBtn.setOnClickListener(v -> {
                if (previewPlayer != null) {
                    if (previewPlayer.isPlaying()) {
                        previewPlayer.pause();
                    } else {
                        if (previewPlayer.getPlaybackState() == Player.STATE_ENDED) {
                            previewPlayer.seekTo(0L);
                        }
                        previewPlayer.play();
                    }
                    syncPreviewControlIcons();
                }
            });
            LinearLayout.LayoutParams ppLp = new LinearLayout.LayoutParams(Theme.dp(this, iconBtnDp), Theme.dp(this, iconBtnDp));
            ppLp.leftMargin = Theme.dp(this, 6);
            previewBotRow.addView(previewPlayBtn, ppLp);

            previewMuteBtn = Theme.makeIconButton(this, Icons.Name.VOLUME_ON, Theme.TEXT_PRIMARY, 0x80090C12, "静音");
            previewMuteBtn.setOnClickListener(v -> {
                previewMuted = !previewMuted;
                if (previewPlayer != null) {
                    previewPlayer.setVolume(previewMuted ? 0f : 1f);
                }
                syncPreviewControlIcons();
            });
            LinearLayout.LayoutParams pmLp = new LinearLayout.LayoutParams(Theme.dp(this, iconBtnDp), Theme.dp(this, iconBtnDp));
            pmLp.leftMargin = Theme.dp(this, 6);
            previewBotRow.addView(previewMuteBtn, pmLp);
        }

        ImageView expandBtn = Theme.makeIconButton(this, Icons.Name.FULLSCREEN, Theme.TEXT_PRIMARY, 0x80090C12, "全屏播放");
        if (BuildConfig.IS_TV) expandBtn.setFocusable(false);
        expandBtn.setOnClickListener(v -> openFullscreenPlayer());
        LinearLayout.LayoutParams exLp = new LinearLayout.LayoutParams(Theme.dp(this, iconBtnDp), Theme.dp(this, iconBtnDp));
        exLp.leftMargin = Theme.dp(this, 6);
        previewBotRow.addView(expandBtn, exLp);

        previewFrame.addView(previewBotRow, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

        // Top overlay back button inside preview (shown only in stacked mobile portrait mode)
        topSafeOverlayRef = new LinearLayout(this);
        topSafeOverlayRef.setOrientation(LinearLayout.HORIZONTAL);
        topSafeOverlayRef.setGravity(Gravity.CENTER_VERTICAL);
        topSafeOverlayRef.setPadding(Theme.dp(this, 12), Theme.dp(this, 10), Theme.dp(this, 12), Theme.dp(this, 8));
        ImageView backBtn = Theme.makeIconButton(this, Icons.Name.CHEVRON_LEFT, Theme.TEXT_PRIMARY, 0x99090C12, "返回");
        backBtn.setOnClickListener(v -> finish());
        topSafeOverlayRef.addView(backBtn, new LinearLayout.LayoutParams(Theme.dp(this, iconBtnDp), Theme.dp(this, iconBtnDp)));
        previewFrame.addView(topSafeOverlayRef, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP));

        // Wide TV/Tablet/Landscape nav row (toggled dynamically on rotation!)
        wideNavRowRef = new LinearLayout(this);
        wideNavRowRef.setOrientation(LinearLayout.HORIZONTAL);
        wideNavRowRef.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout backPill = Theme.makeIconPill(this, Icons.Name.CHEVRON_LEFT, "返回", null, false);
        backPill.setOnClickListener(v -> finish());
        wideNavRowRef.addView(backPill);
        TextView pageHdr = Theme.makeMuted(this,
                BuildConfig.IS_TV ? "影片详情 · 确认键全屏播放" : "影片详情 · 点击画面全屏播放", 13f);
        LinearLayout.LayoutParams phLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        phLp.leftMargin = Theme.dp(this, 14);
        wideNavRowRef.addView(pageHdr, phLp);

        outerLayoutRef = outer;
        outer.addView(wideNavRowRef);

        // Adaptive Hero Container (seamlessly flips HORIZONTAL <-> VERTICAL on rotation without recreating player!)
        heroRowRef = new LinearLayout(this);
        heroRowRef.addView(previewFrame);
        infoColRef = buildEditorialInfoColumn();
        heroRowRef.addView(infoColRef);
        outer.addView(heroRowRef, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        // Body Content Container
        LinearLayout body = new LinearLayout(this);
        body.setOrientation(LinearLayout.VERTICAL);
        bodyLayoutRef = body;
        outer.addView(body);

        // Cross-Site Source Switcher ("全站换源")
        altSourcesStatus = Theme.makeTitle(this, "全站换源", 14.5f);
        LinearLayout.LayoutParams asTitleLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        asTitleLp.topMargin = Theme.dp(this, 20);
        body.addView(altSourcesStatus, asTitleLp);

        HorizontalScrollView altScroll = new HorizontalScrollView(this);
        altScroll.setHorizontalScrollBarEnabled(false);
        altSourcesRow = new LinearLayout(this);
        altSourcesRow.setOrientation(LinearLayout.HORIZONTAL);
        altScroll.addView(altSourcesRow);
        LinearLayout.LayoutParams asLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        asLp.topMargin = Theme.dp(this, 8);
        body.addView(altScroll, asLp);

        // Play Lines section
        TextView linesTitle = Theme.makeTitle(this, "播放线路", 14.5f);
        LinearLayout.LayoutParams ltLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        ltLp.topMargin = Theme.dp(this, 18);
        body.addView(linesTitle, ltLp);

        HorizontalScrollView linesScroll = new HorizontalScrollView(this);
        linesScroll.setHorizontalScrollBarEnabled(false);
        linesRow = new LinearLayout(this);
        linesRow.setOrientation(LinearLayout.HORIZONTAL);
        linesScroll.addView(linesRow);
        LinearLayout.LayoutParams lrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lrLp.topMargin = Theme.dp(this, 8);
        body.addView(linesScroll, lrLp);

        // Episode Range Tabs (1-20, 21-40...)
        HorizontalScrollView rangeScroll = new HorizontalScrollView(this);
        rangeScroll.setHorizontalScrollBarEnabled(false);
        rangesRow = new LinearLayout(this);
        rangesRow.setOrientation(LinearLayout.HORIZONTAL);
        rangeScroll.addView(rangesRow);
        LinearLayout.LayoutParams rrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rrLp.topMargin = Theme.dp(this, 10);
        body.addView(rangeScroll, rrLp);

        // Episode Grid
        episodesGrid = new LinearLayout(this);
        episodesGrid.setOrientation(LinearLayout.VERTICAL);
        LinearLayout.LayoutParams egLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        egLp.topMargin = Theme.dp(this, 10);
        body.addView(episodesGrid, egLp);

        scroll.addView(outer);
        LinearLayout pinnedCol = new LinearLayout(this);
        pinnedCol.setOrientation(LinearLayout.VERTICAL);
        pinnedCol.setBackgroundColor(Theme.BG_CANVAS);

        statusBarSpacerRef = new View(this);
        statusBarSpacerRef.setBackgroundColor(0xFF000000);
        pinnedCol.addView(statusBarSpacerRef, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0));
        Theme.bindStatusBarSpacer(statusBarSpacerRef);

        pinnedCol.addView(scroll, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f));

        mainContentContainer = pinnedCol;
        activityRoot.addView(pinnedCol, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        applyResponsiveHeroLayout();
        setContentView(activityRoot);
        if (BuildConfig.IS_TV && fullscreenBtnRef != null) {
            fullscreenBtnRef.requestFocus();
        }
    }

    private void syncPreviewControlIcons() {
        // HIG-79: Expose dynamic next-action contentDescription & selected state for TalkBack
        if (previewPlayBtn != null && previewPlayer != null) {
            boolean playing = previewPlayer.isPlaying();
            previewPlayBtn.setImageDrawable(Icons.of(this, playing ? Icons.Name.PAUSE : Icons.Name.PLAY, 18f, Theme.TEXT_PRIMARY));
            previewPlayBtn.setContentDescription(playing ? "暂停预览" : "继续预览");
            previewPlayBtn.setSelected(playing);
        }
        if (previewMuteBtn != null) {
            previewMuteBtn.setImageDrawable(Icons.of(this, previewMuted ? Icons.Name.VOLUME_OFF : Icons.Name.VOLUME_ON, 18f,
                    previewMuted ? Theme.ACCENT_AMBER : Theme.TEXT_PRIMARY));
            previewMuteBtn.setContentDescription(previewMuted ? "取消静音" : "静音");
            previewMuteBtn.setSelected(previewMuted);
        }
    }

    private void applyResponsiveHeroLayout() {
        if (heroRowRef == null || previewFrameRef == null || infoColRef == null) return;
        int wDp = Theme.screenWidthDp(this);
        int hDp = Theme.screenHeightDp(this);
        boolean wide = BuildConfig.IS_TV || wDp >= 600;
        isWideHeroLayout = wide;

        int screenW = getResources().getDisplayMetrics().widthPixels;
        int screenH = getResources().getDisplayMetrics().heightPixels;

        if (wide) {
            if (statusBarSpacerRef != null) statusBarSpacerRef.setVisibility(View.GONE);
            if (wideNavRowRef != null) wideNavRowRef.setVisibility(View.VISIBLE);
            if (topSafeOverlayRef != null) topSafeOverlayRef.setVisibility(View.GONE);
            ViewCompat.setOnApplyWindowInsetsListener(bodyLayoutRef, null);
            bodyLayoutRef.setPadding(0, 0, 0, 0);
            Theme.applyAllInsetsPadding(outerLayoutRef,
                    BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 18,
                    BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 12,
                    BuildConfig.IS_TV ? Theme.tvSafeHDp(this) : 18,
                    BuildConfig.IS_TV ? Theme.tvSafeVDp(this) : 24);
            ViewCompat.requestApplyInsets(outerLayoutRef);

            heroRowRef.setOrientation(LinearLayout.HORIZONTAL);
            LinearLayout.LayoutParams hlp = (LinearLayout.LayoutParams) heroRowRef.getLayoutParams();
            if (hlp != null) {
                hlp.topMargin = Theme.dp(this, hDp < 460 ? 10 : 14);
                heroRowRef.setLayoutParams(hlp);
            }

            Theme.clipRounded(previewFrameRef, 14f);
            int stageW = BuildConfig.IS_TV
                    ? Theme.dp(this, 430)
                    : Math.max(Theme.dp(this, 240), Math.min(Theme.dp(this, 460), Math.round(screenW * 0.42f)));
            int stageH = Math.min(Math.round(stageW * 9f / 16f), Math.round(screenH * 0.62f));
            LinearLayout.LayoutParams pfLp = new LinearLayout.LayoutParams(stageW, stageH);
            pfLp.rightMargin = Theme.dp(this, 18);
            previewFrameRef.setLayoutParams(pfLp);

            LinearLayout.LayoutParams icLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            icLp.topMargin = 0;
            infoColRef.setPadding(0, 0, 0, 0);
            infoColRef.setLayoutParams(icLp);
        } else {
            if (statusBarSpacerRef != null) statusBarSpacerRef.setVisibility(View.VISIBLE);
            if (wideNavRowRef != null) wideNavRowRef.setVisibility(View.GONE);
            if (topSafeOverlayRef != null) topSafeOverlayRef.setVisibility(View.VISIBLE);
            ViewCompat.setOnApplyWindowInsetsListener(outerLayoutRef, null);
            outerLayoutRef.setPadding(0, 0, 0, 0);
            Theme.applyBottomInsetPadding(bodyLayoutRef, 14, 0, 14, 28, false);
            ViewCompat.requestApplyInsets(bodyLayoutRef);

            heroRowRef.setOrientation(LinearLayout.VERTICAL);
            LinearLayout.LayoutParams hlp = (LinearLayout.LayoutParams) heroRowRef.getLayoutParams();
            if (hlp != null) {
                hlp.topMargin = 0;
                heroRowRef.setLayoutParams(hlp);
            }

            previewFrameRef.setClipToOutline(false);
            int stageH = computeMobilePreviewHeightPx();
            LinearLayout.LayoutParams pfLp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, stageH);
            previewFrameRef.setLayoutParams(pfLp);

            LinearLayout.LayoutParams icLp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            infoColRef.setPadding(Theme.dp(this, 14), Theme.dp(this, 14), Theme.dp(this, 14), 0);
            infoColRef.setLayoutParams(icLp);
        }
    }

    private int computeMobilePreviewHeightPx() {
        int screenW = getResources().getDisplayMetrics().widthPixels;
        int screenH = getResources().getDisplayMetrics().heightPixels;
        int sixteenNine = Math.round(screenW * 9f / 16f);
        int maxH = Math.round(screenH * 0.40f);
        return Math.max(Theme.dp(this, 180), Math.min(sixteenNine, maxH));
    }

    @Override
    public void onConfigurationChanged(@NonNull Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        applyResponsiveHeroLayout();
        if (detail != null) {
            renderEpisodes();
        }
    }

    private LinearLayout buildEditorialInfoColumn() {
        LinearLayout infoCol = new LinearLayout(this);
        infoCol.setOrientation(LinearLayout.VERTICAL);

        titleView = Theme.makeTitle(this, initialTitle, BuildConfig.IS_TV ? 23f : 20f);
        infoCol.addView(titleView);

        metaView = Theme.makeMuted(this, "正在获取影片信息...", 12.5f);
        Theme.applyTabularNums(metaView);
        LinearLayout.LayoutParams mlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        mlp.topMargin = Theme.dp(this, 5);
        infoCol.addView(metaView, mlp);

        synopsisView = Theme.makeMuted(this, "", 13f);
        synopsisView.setTextColor(Theme.TEXT_SECONDARY);
        synopsisView.setMaxLines(3);
        synopsisView.setEllipsize(TextUtils.TruncateAt.END);
        synopsisView.setLineSpacing(Theme.dp(this, 3), 1f);
        synopsisView.setFocusable(BuildConfig.IS_TV);
        synopsisView.setClickable(true);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.topMargin = Theme.dp(this, 8);
        infoCol.addView(synopsisView, slp);

        synopsisToggleView = Theme.makeMuted(this, "展开简介 ▾", 12f);
        synopsisToggleView.setTextColor(Theme.ACCENT_AMBER_SOFT);
        synopsisToggleView.setPadding(0, Theme.dp(this, 4), Theme.dp(this, 12), Theme.dp(this, 4));
        Runnable toggleSyn = () -> {
            synopsisExpanded = !synopsisExpanded;
            synopsisView.setMaxLines(synopsisExpanded ? 24 : 3);
            synopsisToggleView.setText(synopsisExpanded ? "收起简介 ▴" : "展开简介 ▾");
        };
        synopsisView.setOnClickListener(v -> toggleSyn.run());
        synopsisToggleView.setOnClickListener(v -> toggleSyn.run());
        infoCol.addView(synopsisToggleView, new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));

        HorizontalScrollView actionScroll = new HorizontalScrollView(this);
        actionScroll.setHorizontalScrollBarEnabled(false);
        LinearLayout actionRow = new LinearLayout(this);
        actionRow.setOrientation(LinearLayout.HORIZONTAL);
        actionRow.setGravity(Gravity.CENTER_VERTICAL);
        LinearLayout.LayoutParams alp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        alp.topMargin = Theme.dp(this, 12);

        Button fullscreenBtn = Theme.makePrimaryButton(this, "全屏播放");
        fullscreenBtnRef = fullscreenBtn;
        fullscreenBtn.setCompoundDrawablesWithIntrinsicBounds(
                Icons.of(this, Icons.Name.PLAY, 16f, Theme.TEXT_ON_AMBER), null, null, null);
        fullscreenBtn.setCompoundDrawablePadding(Theme.dp(this, 6));
        fullscreenBtn.setOnClickListener(v -> openFullscreenPlayer());
        actionRow.addView(fullscreenBtn);

        favPill = Theme.makeIconPill(this, Icons.Name.STAR, "收藏", null, false);
        favPillLabel = favPill.findViewWithTag("pill_label");
        favPill.setOnClickListener(v -> toggleFavorite());
        LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        flp.leftMargin = Theme.dp(this, 10);
        actionRow.addView(favPill, flp);

        reversePill = Theme.makeIconPill(this, Icons.Name.SORT, "正序", null, false);
        reversePillLabel = reversePill.findViewWithTag("pill_label");
        reversePill.setOnClickListener(v -> {
            reverseEpisodes = !reverseEpisodes;
            if (reversePillLabel != null) reversePillLabel.setText(reverseEpisodes ? "倒序" : "正序");
            rangeIdx = 0;
            renderEpisodes();
        });
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        rlp.leftMargin = Theme.dp(this, 10);
        actionRow.addView(reversePill, rlp);

        actionScroll.addView(actionRow);
        infoCol.addView(actionScroll, alp);
        return infoCol;
    }

    private void loadDetailFor(String siteKey, String vodId) {
        loadDetailForInternal(siteKey, vodId, false);
    }

    private void loadDetailForInternal(String siteKey, String vodId, final boolean isAutoCandidate) {
        ++selectionVersion;
        invalidatePreview();
        if (!siteKey.equals(currentSiteKey) || !vodId.equals(currentVodId)) {
            pendingPipWindowGen = 0L;
            releasePreviewPlayer();
            resumeMs = 0;
        }
        // HIG-38: Monotonic generation token ensures stale responses from rapid source switches are discarded!
        final long mySeq = ++detailReqSeq;
        if (isAutoCandidate) {
            altAutoCandidateInFlight = true;
            altAutoCandidateReqSeq = mySeq;
        } else {
            // R4-HIG-02: Any manual selection immediately disables automatic takeover for this session!
            altAutoSearchActive = false;
            altAutoCandidateInFlight = false;
        }
        currentSiteKey = siteKey;
        currentVodId = vodId;
        refreshFavoriteState(siteKey, vodId);

        // Synthetic Douban / List card without a real spider vod_id -> jump straight into cross-site auto-match!
        if (vodId != null && vodId.startsWith("search:")) {
            String searchTitle = vodId.substring("search:".length()).trim();
            if (searchTitle.isEmpty()) searchTitle = initialTitle;
            titleView.setText(searchTitle);
            metaView.setText("豆瓣片单 · 自动匹配可播源");
            synopsisView.setText("正在全站聚合搜索「" + searchTitle + "」并自动接入首个可播放源...");
            previewLoading.setVisibility(View.VISIBLE);
            previewHint.setText("正在全站自动匹配可播放片源...");
            attemptedAutoCandidates.clear();
            autoSwitchedFromDouban = false;
            altAutoCandidateInFlight = false;
            startCrossSiteSearch(searchTitle, siteKey, true, ++altSearchSessionSeq);
            return;
        }

        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        Models.SiteItem site = repo != null ? repo.findSite(siteKey) : null;
        if (site == null) {
            detailLoadInFlight = false;
            if (isAutoCandidate && mySeq == altAutoCandidateReqSeq) {
                altAutoCandidateInFlight = false;
            }
            metaView.setText("未找到对应视频源，请返回首页切换其他站点");
            previewLoading.setVisibility(View.GONE);
            return;
        }
        detailLoadInFlight = true;
        previewLoading.setVisibility(View.VISIBLE);
        previewHint.setText("正在加载「" + Theme.cleanCompactSiteLabel(site.name) + "」...");
        previewHint.setOnClickListener(null);

        HybridSpiderService.get().loadDetail(this, site, vodId, new HybridSpiderService.ResultCallback<Models.VodDetailItem>() {
            @Override
            public void onSuccess(Models.VodDetailItem data) {
                if (isFinishing() || mySeq != detailReqSeq) return;
                detailLoadInFlight = false;
                if (isAutoCandidate && mySeq == altAutoCandidateReqSeq) {
                    altAutoCandidateInFlight = false;
                }
                detail = data;
                if (detail.title.isEmpty()) detail.title = initialTitle;
                if (detail.poster.isEmpty()) detail.poster = initialPoster;
                selectedLineIdx = 0;
                selectedEpIdx = 0;
                rangeIdx = 0;
                if (previewPlayer != null && ActivePlaybackSession.get().isOwnedBy(detailOwnerToken)) {
                    // A live handoff predates this detail response and takes priority over history.
                    ++selectionVersion;
                } else if (preferredEpIndex >= 0 || !preferredPlayFlag.isEmpty()) {
                    applyHistoryMatch(preferredPlayFlag, preferredEpIndex, resumeMs);
                    preferredPlayFlag = "";
                    preferredEpIndex = -1;
                } else {
                    final long historySelection = selectionVersion;
                    CoreBridge.listHistory(40, 0, (hOk, hEnv, hErr) -> {
                        if (!hOk || hEnv == null || isFinishing() || detail == null || mySeq != detailReqSeq) return;
                        if (historySelection != selectionVersion || launchedFullscreen || deferredByPip) return;
                        JSONArray arr = hEnv.optJSONArray("data");
                        if (arr == null) return;
                        for (int i = 0; i < arr.length(); i++) {
                            JSONObject h = arr.optJSONObject(i);
                            if (h != null && detail.siteKey.equals(h.optString("site_key", ""))
                                    && detail.vodId.equals(h.optString("vod_id", ""))) {
                                if (!applyHistoryMatch(h.optString("play_flag", ""), h.optInt("episode_index", 0),
                                        h.optLong("position_ms", 0L))) return;
                                resolveAndStartPreview();
                                updatePlayLineStylesInPlace();
                                renderEpisodes();
                                break;
                            }
                        }
                    });
                }

                if (!detail.poster.isEmpty() && previewBackdrop != null) {
                    ImageHelper.loadPoster(previewBackdrop, detail.poster, detail.title);
                }
                titleView.setText(detail.title);
                StringBuilder meta = new StringBuilder();
                meta.append(Theme.cleanCompactSiteLabel(site.name));
                if (!detail.year.isEmpty()) meta.append(" · ").append(detail.year);
                if (!detail.area.isEmpty()) meta.append(" · ").append(detail.area);
                if (!detail.remarks.isEmpty()) meta.append(" · ").append(detail.remarks);
                metaView.setText(meta.toString());
                synopsisView.setText(!detail.content.isEmpty() ? detail.content : "暂无剧情简介");

                renderPlayLines();
                renderEpisodes();

                boolean launchedAltSearch = false;
                if (altSources.isEmpty() && !altSearchInFlight) {
                    launchedAltSearch = true;
                    attemptedAutoCandidates.clear();
                    attemptedAutoCandidates.add(siteKey + "::" + vodId);
                    startCrossSiteSearch(detail.title, siteKey, detail.playLines.isEmpty(), ++altSearchSessionSeq);
                } else {
                    renderAltSources();
                }

                if (!detail.playLines.isEmpty()) {
                    // Found playable lines: stop automatic takeover so later batches only enrich chips!
                    altAutoSearchActive = false;
                    if (previewPlayer != null && ActivePlaybackSession.get().isOwnedBy(detailOwnerToken)) {
                        ++selectionVersion;
                        ActivePlaybackSession live = ActivePlaybackSession.get();
                        selectedLineIdx = Math.max(0, Math.min(live.getLineIndex(), detail.playLines.size() - 1));
                        Models.PlayLine curLine = detail.playLines.get(selectedLineIdx);
                        if (!curLine.episodes.isEmpty()) {
                            selectedEpIdx = Math.max(0, Math.min(live.getEpisodeIndex(), curLine.episodes.size() - 1));
                            rangeIdx = computeRangeIndexForEpisode(selectedEpIdx, curLine.episodes.size());
                        }
                        renderPlayLines();
                        renderEpisodes();
                    } else {
                        if (deferredByPip && !ActivePlaybackSession.get().isPipActive()) {
                            if (inForeground) resumeDeferredPreview();
                        } else {
                            resolveAndStartPreview();
                        }
                    }
                } else if (altAutoSearchActive && tryNextUnattemptedAutoCandidate("当前候选无播放线路")) {
                    // R3-HIG-04: Dequeue next queued candidate ONLY now that the prior candidate finished empty!
                } else if (altAutoSearchActive && (launchedAltSearch || altSearchInFlight)) {
                    showPreviewLoadingImmediate();
                    previewHint.setText("当前站点无直接线路，正在继续接收全站可播源...");
                } else {
                    // HIG-38: Do not claim an active search when reusing existing candidates!
                    previewLoading.setVisibility(View.GONE);
                    previewHint.setText("当前源暂无播放线路，请选择下方其他站点或点此重新全站搜源");
                    previewHint.setOnClickListener(v -> {
                        String kw = !detail.title.isEmpty() ? detail.title : initialTitle;
                        if (!kw.isEmpty()) {
                            attemptedAutoCandidates.clear();
                            autoSwitchedFromDouban = false;
                            startCrossSiteSearch(kw, siteKey, true, ++altSearchSessionSeq);
                        } else {
                            loadDetailFor(siteKey, vodId);
                        }
                    });
                }
            }

            @Override
            public void onError(String message) {
                if (isFinishing() || mySeq != detailReqSeq) return;
                detailLoadInFlight = false;
                if (isAutoCandidate && mySeq == altAutoCandidateReqSeq) {
                    altAutoCandidateInFlight = false;
                }
                previewLoading.setVisibility(View.GONE);
                if (altAutoSearchActive && tryNextUnattemptedAutoCandidate("当前候选加载失败")) {
                    return;
                }
                if (altAutoSearchActive && altSearchInFlight) {
                    showPreviewLoadingImmediate();
                    previewHint.setText("当前候选加载失败，正在等待其他站点返回可播源...");
                    return;
                }
                // HIG-38: Only claim auto-search when we actually launch one; otherwise offer Retry & manual source pick!
                if (altSources.isEmpty() && !altSearchInFlight && !initialTitle.isEmpty()) {
                    previewHint.setText("详情加载失败，正在自动搜索其他源...");
                    attemptedAutoCandidates.clear();
                    attemptedAutoCandidates.add(siteKey + "::" + vodId);
                    startCrossSiteSearch(initialTitle, siteKey, true, ++altSearchSessionSeq);
                } else {
                    String friendly = Theme.humanizeError(message, "详情加载失败");
                    previewHint.setText(friendly + "（点此重试或选择下方其他源）");
                    previewHint.setOnClickListener(v -> loadDetailFor(siteKey, vodId));
                }
            }
        });
    }

    /** R3-HIG-04: Dequeues the next unattempted candidate ONLY when no candidate is already in flight. */
    private boolean tryNextUnattemptedAutoCandidate(String reason) {
        if (!altAutoSearchActive || altAutoCandidateInFlight) {
            return false;
        }
        Models.VodItem best = null;
        int bestIdx = -1;
        String kw = altSearchKeyword != null ? altSearchKeyword.trim().toLowerCase() : "";
        for (int i = 0; i < altSources.size(); i++) {
            Models.VodItem cand = altSources.get(i);
            String key = cand.siteKey + "::" + cand.vodId;
            if (attemptedAutoCandidates.contains(key)) continue;
            if (best == null || (!kw.isEmpty() && cand.title.trim().toLowerCase().equals(kw)
                    && !best.title.trim().toLowerCase().equals(kw))) {
                best = cand;
                bestIdx = i;
            }
        }
        if (best != null) {
            attemptedAutoCandidates.add(best.siteKey + "::" + best.vodId);
            doubanCandidateIndex = bestIdx;
            if (!autoSwitchedFromDouban) {
                autoSwitchedFromDouban = true;
                Toast.makeText(DetailActivity.this, "已自动匹配：" + Theme.cleanCompactSiteLabel(best.siteName), Toast.LENGTH_SHORT).show();
            }
            previewHint.setText(reason + "，自动尝试：" + Theme.cleanCompactSiteLabel(best.siteName));
            loadDetailForInternal(best.siteKey, best.vodId, true);
            return true;
        }
        return false;
    }

    private void startCrossSiteSearch(String keyword, String excludeSite, boolean autoPickFirst, final long sessionSeq) {
        final long mySearchSeq = ++altSearchSeq;
        altSearchInFlight = true;
        altAutoSearchActive = autoPickFirst;
        altAutoCandidateInFlight = false;
        altSearchKeyword = keyword != null ? keyword : "";
        altSourcesStatus.setText("全站换源 · 检索中...");
        altSourcesStatus.setOnClickListener(null);
        altSources.clear();
        renderAltSources();

        HybridSpiderService.get().searchAllSites(this, keyword, excludeSite, false, new HybridSpiderService.SearchStreamCallback() {
            @Override
            public void onBatch(List<Models.VodItem> newItems, int doneSites, int totalSites) {
                // R3-HIG-04: Bind batches to the same-film search session so auto-loading candidate A
                // NEVER drops subsequent batches B/C for the same film!
                if (isFinishing() || mySearchSeq != altSearchSeq || sessionSeq != altSearchSessionSeq) return;
                List<Models.VodItem> added = new ArrayList<>();
                for (Models.VodItem item : newItems) {
                    boolean dup = false;
                    for (Models.VodItem ex : altSources) {
                        if (ex.siteKey.equals(item.siteKey) && ex.vodId.equals(item.vodId)) {
                            dup = true;
                            break;
                        }
                    }
                    if (!dup) {
                        altSources.add(item);
                        added.add(item);
                    }
                }
                altSourcesStatus.setText("全站换源 · 已匹配 " + altSources.size() + " 源");
                for (Models.VodItem item : added) {
                    appendAltSourceChip(item);
                }

                // R3-HIG-04 + R4-HIG-02: Only dequeue a new candidate if auto-takeover is still active
                // (not cancelled by manual pick) AND no earlier candidate detail is currently in flight!
                boolean needsPlayable = detail == null || detail.playLines.isEmpty();
                if (altAutoSearchActive && !altAutoCandidateInFlight && needsPlayable && !added.isEmpty()) {
                    tryNextUnattemptedAutoCandidate(autoSwitchedFromDouban ? "发现新可播候选" : "正在接入候选源");
                }
            }

            @Override
            public void onComplete(int totalItems, int doneSites, int totalSites) {
                if (isFinishing() || mySearchSeq != altSearchSeq || sessionSeq != altSearchSessionSeq) return;
                altSearchInFlight = false;
                if (altSources.isEmpty()) {
                    altSourcesStatus.setText("全站换源 · 暂无其他同名源（点此重搜）");
                    // R5-HIG-06: Never dismiss loading or declare failure while a manual or auto detail request is still in flight!
                    if (altAutoSearchActive && !detailLoadInFlight && !altAutoCandidateInFlight
                            && (detail == null || detail.playLines.isEmpty())) {
                        previewLoading.setVisibility(View.GONE);
                        previewHint.setText("暂未搜到可播源，请点击重试或切换首页源");
                        previewHint.setOnClickListener(v -> loadDetailFor(currentSiteKey, currentVodId));
                    }
                } else {
                    altSourcesStatus.setText("全站换源 · " + altSources.size() + " 个可播源（点此重搜）");
                    // R3-HIG-04 + R5-HIG-06: Only report auto-search exhaustion when auto mode is still
                    // active AND neither an auto candidate nor a manual detail load is in flight!
                    if (altAutoSearchActive
                            && !detailLoadInFlight
                            && !altAutoCandidateInFlight
                            && (detail == null || detail.playLines.isEmpty())
                            && !tryNextUnattemptedAutoCandidate("尝试剩余候选")) {
                        previewLoading.setVisibility(View.GONE);
                        previewHint.setText("自动尝试的候选均无播放线路，请手动点选下方站点或重搜");
                    }
                }
                altSourcesStatus.setOnClickListener(v -> {
                    String kw = !altSearchKeyword.isEmpty()
                            ? altSearchKeyword
                            : (detail != null && !detail.title.isEmpty() ? detail.title : initialTitle);
                    if (!kw.isEmpty()) {
                        attemptedAutoCandidates.clear();
                        autoSwitchedFromDouban = false;
                        startCrossSiteSearch(kw, currentSiteKey, detail == null || detail.playLines.isEmpty(), ++altSearchSessionSeq);
                    }
                });
            }
        });
    }

    private void appendAltSourceChip(Models.VodItem item) {
        boolean isCurrent = item.siteKey.equals(currentSiteKey) && item.vodId.equals(currentVodId);
        String siteShort = Theme.cleanCompactSiteLabel(item.siteName);
        String label = siteShort + (item.remarks.isEmpty() ? "" : " · " + item.remarks);
        Button btn = Theme.makeChipButton(this, label, isCurrent);
        btn.setMaxWidth(Theme.dp(this, 220));
        btn.setTag(item.siteKey + "::" + item.vodId);
        btn.setOnClickListener(v -> {
            // R4-HIG-02: Manual selection cancels auto-takeover for the rest of this search session
            // while letting remaining batches continue enriching selectable chips!
            altAutoSearchActive = false;
            altAutoCandidateInFlight = false;
            autoSwitchedFromDouban = false;
            attemptedAutoCandidates.add(item.siteKey + "::" + item.vodId);
            releasePreviewPlayer();
            loadDetailFor(item.siteKey, item.vodId);
        });
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.rightMargin = Theme.dp(this, 8);
        altSourcesRow.addView(btn, lp);
    }

    private void renderAltSources() {
        altSourcesRow.removeAllViews();
        for (Models.VodItem item : altSources) {
            appendAltSourceChip(item);
        }
    }

    private void updatePlayLineStylesInPlace() {
        for (int i = 0; i < lineButtons.size(); i++) {
            Theme.styleChip(this, lineButtons.get(i), i == selectedLineIdx);
        }
    }

    private void renderPlayLines() {
        linesRow.removeAllViews();
        lineButtons.clear();
        if (detail == null) return;
        for (int i = 0; i < detail.playLines.size(); i++) {
            final int idx = i;
            Models.PlayLine line = detail.playLines.get(i);
            Button btn = Theme.makeChipButton(this, line.flag + " (" + line.episodes.size() + ")", i == selectedLineIdx);
            Theme.applyTabularNums(btn);
            btn.setOnClickListener(v -> {
                ++selectionVersion;
                invalidatePreview();
                resumeMs = 0;
                selectedLineIdx = idx;
                if (selectedEpIdx >= line.episodes.size()) selectedEpIdx = 0;
                rangeIdx = 0;
                updatePlayLineStylesInPlace();
                renderEpisodes();
                releasePreviewPlayer();
                resolveAndStartPreview();
            });
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.rightMargin = Theme.dp(this, 8);
            linesRow.addView(btn, lp);
            lineButtons.add(btn);
        }
    }

    private void renderEpisodes() {
        rangesRow.removeAllViews();
        episodesGrid.removeAllViews();
        if (detail == null || detail.playLines.isEmpty()) return;
        Models.PlayLine line = detail.playLines.get(selectedLineIdx);
        int total = line.episodes.size();
        if (total == 0) return;

        int pageSize = 20;
        int rangeCount = (total + pageSize - 1) / pageSize;
        if (rangeIdx >= rangeCount) rangeIdx = 0;

        if (rangeCount > 1) {
            for (int r = 0; r < rangeCount; r++) {
                final int rIdx = r;
                int a = r * pageSize;
                int b = Math.min(total, a + pageSize);
                String rangeLabel = reverseEpisodes
                        ? ((total - a) + "–" + (total - b + 1))
                        : ((a + 1) + "–" + b);
                Button rb = Theme.makeChipButton(this, rangeLabel, r == rangeIdx);
                Theme.applyTabularNums(rb);
                rb.setOnClickListener(v -> {
                    rangeIdx = rIdx;
                    renderEpisodes();
                });
                LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                lp.rightMargin = Theme.dp(this, 6);
                rangesRow.addView(rb, lp);
            }
        }

        int start = rangeIdx * pageSize;
        int end = Math.min(total, start + pageSize);
        int cols = Theme.responsiveEpisodeCols(this);

        LinearLayout currentRow = null;
        int col = 0;
        for (int pos = start; pos < end; pos++) {
            final int realIdx = reverseEpisodes ? (total - 1 - pos) : pos;
            Models.EpisodeItem ep = line.episodes.get(realIdx);
            if (col == 0) {
                currentRow = new LinearLayout(this);
                currentRow.setOrientation(LinearLayout.HORIZONTAL);
                LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
                rlp.bottomMargin = Theme.dp(this, 8);
                episodesGrid.addView(currentRow, rlp);
            }
            boolean active = (realIdx == selectedEpIdx);
            Button epBtn = Theme.makeChipButton(this, ep.name, active);
            epBtn.setBackground(Theme.focusableCardBg(this, Theme.BG_SURFACE, active, 10f));
            epBtn.setMinHeight(Theme.dp(this, 40));
            epBtn.setPadding(Theme.dp(this, 6), Theme.dp(this, 8), Theme.dp(this, 6), Theme.dp(this, 8));
            Theme.applyTabularNums(epBtn);
            epBtn.setOnClickListener(v -> {
                ++selectionVersion;
                boolean sameActiveEpisode = (realIdx == selectedEpIdx);
                if (!sameActiveEpisode) invalidatePreview();
                selectedEpIdx = realIdx;
                renderEpisodes();
                if (sameActiveEpisode && canHandoffPreviewToFullscreen()) {
                    openFullscreenPlayer();
                } else {
                    openFullscreenForEpisode(realIdx);
                }
            });
            LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            if (col < cols - 1) elp.rightMargin = Theme.dp(this, 8);
            currentRow.addView(epBtn, elp);
            col = (col + 1) % cols;
        }
        if (currentRow != null && col > 0) {
            while (col < cols) {
                currentRow.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1f));
                col++;
            }
        }
    }

    private void cancelActivePreviewResolve() {
        if (activePlayCancel != null) {
            activePlayCancel.cancel();
            activePlayCancel = null;
        }
    }

    private void resolveAndStartPreview() {
        invalidatePreview();
        if (ActivePlaybackSession.shouldDeferDetailPreview(ActivePlaybackSession.get().isPipActive())) {
            showPipPlaybackPlaceholder();
            return;
        }
        if (detail == null || detail.playLines.isEmpty()) return;
        if (selectedLineIdx < 0 || selectedLineIdx >= detail.playLines.size()) selectedLineIdx = 0;
        Models.PlayLine line = detail.playLines.get(selectedLineIdx);
        if (line == null || line.episodes == null || line.episodes.isEmpty()) return;
        if (selectedEpIdx >= line.episodes.size()) selectedEpIdx = 0;
        if (selectedEpIdx < 0) selectedEpIdx = 0;
        Models.EpisodeItem ep = line.episodes.get(selectedEpIdx);
        if (ep == null) return;

        deferredByPip = false;
        final PreviewRequest request = new PreviewRequest(detail.siteKey, detail.vodId, selectedLineIdx,
                selectedEpIdx, line.flag, selectionVersion, playReqSeq);
        showPreviewLoadingImmediate();
        previewHint.setText("正在解析：" + line.flag + " · " + ep.name);
        previewResolvedUrl = "";

        Models.ActiveRepo repo = HybridSpiderService.get().getActiveRepo();
        Models.SiteItem site = repo != null ? repo.findSite(detail.siteKey) : null;
        activePlayCancel = HybridSpiderService.get().resolvePlay(this, site, request.flag, ep.url, new HybridSpiderService.ResultCallback<Models.PlayResolved>() {
            @Override
            public void onSuccess(Models.PlayResolved data) {
                if (isFinishing() || !request.current(selectionVersion, playReqSeq)) return;
                if (ActivePlaybackSession.shouldDeferDetailPreview(ActivePlaybackSession.get().isPipActive())) {
                    showPipPlaybackPlaceholder();
                    return;
                }
                activePlayCancel = null;
                bindPreview(request);
                previewResolvedUrl = data.url;
                previewHeaders = dev.dragonfly.android.player.PlaybackUiPolicy.copyHeaders(data.headers);
                previewVariants = data.variants != null ? new ArrayList<>(data.variants) : new ArrayList<>();
                previewSubtitles = data.subtitles != null ? new ArrayList<>(data.subtitles) : new ArrayList<>();
                previewDanmaku = data.danmakuTracks != null ? new ArrayList<>(data.danmakuTracks) : new ArrayList<>();
                if (ImageHelper.looksLikeQrImageUrl(previewResolvedUrl)) {
                    hidePreviewLoadingNow();
                    previewHint.setText("需要网盘扫码授权 · 请扫描屏幕居中二维码");
                    showCenteredQrOverlay(previewResolvedUrl, previewHeaders, "网盘扫码授权", "请使用对应网盘 App 扫描二维码，授权完成后点击下方按钮重新加载");
                    return;
                }
                dismissCenteredQrOverlay();
                if (!inForeground || launchedFullscreen) {
                    pausedByLifecycle = !launchedFullscreen;
                    return;
                }
                startPreviewExo(previewResolvedUrl, previewHeaders, false);
            }

            @Override
            public void onError(String message) {
                if (isFinishing() || !request.current(selectionVersion, playReqSeq)) return;
                activePlayCancel = null;
                hidePreviewLoadingNow();
                previewHint.setText("解析失败，可切换线路或全站换源");
            }
        });
    }

    /**
     * Full-screen centered QR modal overlay with a clearly visible gray translucent scrim
     * mounted at `activityRoot` (never confined to the small top preview player),
     * with strict TV D-pad focus containment and uncached uncropped QR rendering.
     */
    private void showCenteredQrOverlay(String imageUrl, HashMap<String, String> headers, String title, String hint) {
        dismissCenteredQrOverlay();
        if (activityRoot == null) return;

        qrReturnFocusView = getCurrentFocus();
        if (mainContentContainer != null) {
            mainContentContainer.setDescendantFocusability(ViewGroup.FOCUS_BLOCK_DESCENDANTS);
        }

        FrameLayout scrim = new FrameLayout(this);
        scrim.setBackgroundColor(0xCC1A1D26);
        scrim.setClickable(true);
        scrim.setFocusable(false);
        scrim.setOnClickListener(v -> dismissCenteredQrOverlay());

        boolean compactLandscape = !BuildConfig.IS_TV && Theme.screenHeightDp(this) < 480;
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(compactLandscape ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        card.setGravity(Gravity.CENTER);
        card.setBackground(Theme.roundedRect(0xF5121723, 0x38FFFFFF, 1f, 20f, this));
        card.setPadding(Theme.dp(this, compactLandscape ? 18 : 22), Theme.dp(this, compactLandscape ? 16 : 20),
                Theme.dp(this, compactLandscape ? 18 : 22), Theme.dp(this, compactLandscape ? 16 : 18));
        card.setClickable(true);

        FrameLayout qrFrame = new FrameLayout(this);
        qrFrame.setBackground(Theme.roundedRect(0xFFFFFFFF, 0, 0f, 14f, this));
        qrFrame.setPadding(Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10), Theme.dp(this, 10));
        ImageView qrImg = new ImageView(this);
        qrImg.setScaleType(ImageView.ScaleType.FIT_CENTER);
        ImageHelper.loadQrImage(qrImg, imageUrl, headers);
        int qrPx = Theme.dp(this, BuildConfig.IS_TV ? 228 : (compactLandscape ? 168 : 204));
        qrFrame.addView(qrImg, new FrameLayout.LayoutParams(qrPx, qrPx, Gravity.CENTER));

        LinearLayout infoCol = new LinearLayout(this);
        infoCol.setOrientation(LinearLayout.VERTICAL);
        infoCol.setGravity(compactLandscape ? Gravity.START : Gravity.CENTER_HORIZONTAL);

        TextView titleTv = Theme.makeTitle(this, title, 16.5f);
        infoCol.addView(titleTv);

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
            dismissCenteredQrOverlay();
            resolveAndStartPreview();
        });
        btnRow.addView(retryBtn);

        Button closeBtn = Theme.makeChipButton(this, "关闭", false);
        closeBtn.setId(View.generateViewId());
        closeBtn.setOnClickListener(v -> dismissCenteredQrOverlay());
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        clp.leftMargin = Theme.dp(this, 10);
        btnRow.addView(closeBtn, clp);

        // Strict TV D-pad focus containment inside QR modal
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
                : Math.min(Theme.dp(this, 360), Math.round(getResources().getDisplayMetrics().widthPixels * 0.88f));
        ScrollView qrScroll = new ScrollView(this);
        qrScroll.setFillViewport(false);
        qrScroll.addView(card, new FrameLayout.LayoutParams(cardW, ViewGroup.LayoutParams.WRAP_CONTENT));
        scrim.addView(qrScroll, new FrameLayout.LayoutParams(
                cardW, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.CENTER));

        qrOverlayScrim = scrim;
        activityRoot.addView(scrim, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        retryBtn.post(retryBtn::requestFocus);
    }

    private void dismissCenteredQrOverlay() {
        if (qrOverlayScrim != null && activityRoot != null) {
            activityRoot.removeView(qrOverlayScrim);
            qrOverlayScrim = null;
        }
        if (mainContentContainer != null) {
            mainContentContainer.setDescendantFocusability(ViewGroup.FOCUS_AFTER_DESCENDANTS);
        }
        if (BuildConfig.IS_TV && qrReturnFocusView != null) {
            qrReturnFocusView.requestFocus();
        }
        qrReturnFocusView = null;
    }

    private void showPreviewLoadingImmediate() {
        uiHandler.removeCallbacks(showPreviewLoadingTask);
        if (previewLoading != null) {
            previewLoading.setVisibility(View.VISIBLE);
        }
    }

    private void schedulePreviewLoadingDebounced() {
        if (previewLoading == null || previewLoading.getVisibility() == View.VISIBLE) return;
        uiHandler.removeCallbacks(showPreviewLoadingTask);
        uiHandler.postDelayed(showPreviewLoadingTask, PREVIEW_REBUFFER_SPINNER_DELAY_MS);
    }

    private void hidePreviewLoadingNow() {
        uiHandler.removeCallbacks(showPreviewLoadingTask);
        if (previewLoading != null) {
            previewLoading.setVisibility(View.GONE);
        }
    }

    private void cancelPreviewExternalSub() {
        uiHandler.removeCallbacks(previewSubTickTask);
        if (previewSubCancel != null) {
            previewSubCancel.cancel();
            previewSubCancel = null;
        }
        previewSubReqSeq++;
        previewExternalSubTrack = null;
        lastPreviewExtSubText = "";
        if (previewExternalSubtitleView != null) {
            previewExternalSubtitleView.setText("");
            previewExternalSubtitleView.setVisibility(View.GONE);
        }
    }

    private void restartPreviewSubTickIfNeeded() {
        uiHandler.removeCallbacks(previewSubTickTask);
        if (previewPlayer != null
                && previewExternalSubTrack != null
                && !previewUserDisabledSub
                && (previewPlayer.isPlaying() || previewPlayer.getPlayWhenReady())) {
            uiHandler.post(previewSubTickTask);
        } else if (previewPlayer != null && previewExternalSubTrack != null && !previewUserDisabledSub) {
            renderPreviewExternalSubtitleAt(Math.max(0L, previewPlayer.getCurrentPosition()));
        }
    }

    private void renderPreviewExternalSubtitleAt(long posMs) {
        if (previewExternalSubtitleView == null) return;
        if (previewUserDisabledSub || previewExternalSubTrack == null || previewActiveExtSubIdx < 0) {
            if (previewExternalSubtitleView.getVisibility() != View.GONE) {
                previewExternalSubtitleView.setText("");
                previewExternalSubtitleView.setVisibility(View.GONE);
                lastPreviewExtSubText = "";
            }
            return;
        }
        String line = previewExternalSubTrack.activeTextAt(posMs, previewSubtitleOffsetMs);
        if (line.equals(lastPreviewExtSubText)) return;
        lastPreviewExtSubText = line;
        if (line.isEmpty()) {
            previewExternalSubtitleView.setVisibility(View.GONE);
        } else {
            previewExternalSubtitleView.setText(line);
            previewExternalSubtitleView.setVisibility(View.VISIBLE);
        }
    }

    private void loadPreviewExternalSubtitleIfNeeded() {
        cancelPreviewExternalSub();
        if (previewUserDisabledSub
                || previewSubtitles.isEmpty()
                || previewActiveExtSubIdx == ActivePlaybackSession.EXT_SUB_EMBEDDED) {
            return;
        }
        int targetIdx = (previewActiveExtSubIdx >= 0 && previewActiveExtSubIdx < previewSubtitles.size())
                ? previewActiveExtSubIdx
                : 0;
        Models.SubtitleItem sub = previewSubtitles.get(targetIdx);
        if (sub == null || sub.url == null || sub.url.trim().isEmpty()) return;

        previewActiveExtSubIdx = targetIdx;
        if (previewPlayer != null) {
            ExoPlayerHolder.disableSubtitles(previewPlayer);
        }
        ActivePlaybackSession.get().syncSubtitleState(
                detailOwnerToken, previewSubtitles, previewActiveExtSubIdx, previewUserDisabledSub);

        ExternalSubtitleEngine.CueTrack cached =
                ExternalSubtitleEngine.getCached(sub.url, previewResolvedUrl, previewHeaders);
        if (cached != null) {
            previewExternalSubTrack = cached;
            restartPreviewSubTickIfNeeded();
            return;
        }
        final long mySeq = ++previewSubReqSeq;
        previewSubCancel = ExternalSubtitleEngine.loadAsync(
                this, sub.url, previewResolvedUrl, previewHeaders,
                new ExternalSubtitleEngine.Callback() {
                    @Override
                    public void onLoaded(ExternalSubtitleEngine.CueTrack track) {
                        if (isFinishing() || mySeq != previewSubReqSeq) return;
                        previewSubCancel = null;
                        previewExternalSubTrack = track;
                        restartPreviewSubTickIfNeeded();
                    }

                    @Override
                    public void onError(String message) {
                        if (mySeq == previewSubReqSeq) previewSubCancel = null;
                    }
                });
    }

    private void detachForcedFromSession() {
        uiHandler.removeCallbacks(showPreviewLoadingTask);
        cancelPreviewExternalSub();
        if (previewPlayer != null) {
            if (previewPlayerListener != null) {
                try {
                    previewPlayer.removeListener(previewPlayerListener);
                } catch (Throwable ignored) {
                }
                previewPlayerListener = null;
            }
            if (previewView != null) {
                previewView.setPlayer(null);
            }
            previewPlayer = null;
        }
        previewPrepared = false;
    }

    private void startPreviewExo(String url, HashMap<String, String> headers, boolean useProxy) {
        if (!previewMatches() || !url.equals(previewResolvedUrl)) return;
        if (ActivePlaybackSession.shouldDeferDetailPreview(ActivePlaybackSession.get().isPipActive())) {
            showPipPlaybackPlaceholder();
            return;
        }
        releasePreviewPlayer();
        previewPrepared = false;
        previewUseProxy = useProxy;
        previewActiveExtSubIdx = previewSubtitles.isEmpty()
                ? ActivePlaybackSession.EXT_SUB_AUTO
                : 0;
        previewUserDisabledSub = false;
        previewSubtitleOffsetMs = 0L;

        int prefDecoder = ExoPlayerHolder.loadPreferredDecoder(this);
        previewDecoderMode = prefDecoder;
        ExoPlayer exo = ExoPlayerHolder.create(this, headers, prefDecoder);
        if (!previewSubtitles.isEmpty()) {
            ExoPlayerHolder.disableSubtitles(exo);
        }
        String playFlag = (detail != null && selectedLineIdx >= 0 && selectedLineIdx < detail.playLines.size())
                ? detail.playLines.get(selectedLineIdx).flag : "";
        if (!ActivePlaybackSession.get().register(
                detailOwnerToken,
                detailDetachCallback,
                exo,
                detail != null ? detail.siteKey : currentSiteKey,
                detail != null ? detail.vodId : currentVodId,
                playFlag,
                selectedLineIdx,
                selectedEpIdx,
                url,
                headers,
                useProxy,
                prefDecoder,
                previewVariants,
                previewSubtitles,
                previewActiveExtSubIdx,
                previewUserDisabledSub)) {
            exo.release();
            showPipPlaybackPlaceholder();
            return;
        }

        ActivePlaybackSession.get().syncDanmakuTracks(detailOwnerToken, previewDanmaku);

        attachPreviewPlayer(exo, useProxy, false);

        exo.setMediaItem(ExoPlayerHolder.buildMediaItem(url, headers, useProxy));
        if (resumeMs > 2000L) {
            exo.seekTo(resumeMs);
            resumeMs = 0L;
        }
        exo.prepare();
        if (inForeground && !launchedFullscreen) {
            exo.play();
        } else {
            exo.setPlayWhenReady(false);
            if (!launchedFullscreen) pausedByLifecycle = true;
        }
    }

    private void updatePreviewHintForState() {
        if (previewHint == null || previewPlayer == null) return;
        int st = previewPlayer.getPlaybackState();
        if (st == Player.STATE_ENDED) {
            previewHint.setText("已播完 · 点击画面重播或进入全屏");
        } else if (previewPlayer.isPlaying() || previewPlayer.getPlayWhenReady()) {
            previewHint.setText("播放中 · 点击画面进入全屏");
        } else {
            previewHint.setText("已暂停 · 点击画面进入全屏");
        }
    }

    private void attachPreviewPlayer(ExoPlayer exo, boolean useProxy, boolean alreadyPrepared) {
        previewPlayer = exo;
        previewUseProxy = useProxy;
        if (previewHint != null) previewHint.setOnClickListener(null);
        if (!BuildConfig.IS_TV) {
            if (previewPlayBtn != null) previewPlayBtn.setVisibility(View.VISIBLE);
            if (previewMuteBtn != null) previewMuteBtn.setVisibility(View.VISIBLE);
        }
        int initialState = exo.getPlaybackState();
        previewPrepared = alreadyPrepared || initialState == Player.STATE_READY;
        previewPlayer.setVolume(previewMuted ? 0f : 1f);
        previewView.setPlayer(previewPlayer);
        ExoPlayerHolder.SubtitleStyle subStyle = ExoPlayerHolder.loadSubtitleStyle(this);
        ExoPlayerHolder.applySubtitleStyle(
                previewView.getSubtitleView(),
                subStyle,
                BuildConfig.IS_TV);
        if (previewExternalSubtitleView != null) {
            ExoPlayerHolder.applyExternalSubtitleStyle(
                    previewExternalSubtitleView, subStyle, BuildConfig.IS_TV, true);
        }

        if (previewPlayerListener != null) {
            try {
                previewPlayer.removeListener(previewPlayerListener);
            } catch (Throwable ignored) {
            }
        }
        final long boundSeq = playReqSeq;
        final String boundUrl = previewResolvedUrl;
        final HashMap<String, String> boundHeaders = new HashMap<>(previewHeaders);
        previewPlayerListener = new Player.Listener() {
            @Override
            public void onPlaybackStateChanged(int state) {
                if (state == Player.STATE_READY) {
                    previewPrepared = true;
                    ActivePlaybackSession.get().markPrepared(detailOwnerToken, true);
                    hidePreviewLoadingNow();
                    if (previewBackdrop != null) previewBackdrop.setVisibility(View.GONE);
                    updatePreviewHintForState();
                    syncPreviewControlIcons();
                } else if (state == Player.STATE_BUFFERING) {
                    if (previewPrepared) {
                        schedulePreviewLoadingDebounced();
                    } else {
                        showPreviewLoadingImmediate();
                    }
                } else if (state == Player.STATE_IDLE || state == Player.STATE_ENDED) {
                    hidePreviewLoadingNow();
                    updatePreviewHintForState();
                }
            }

            @Override
            public void onIsPlayingChanged(boolean isPlaying) {
                syncPreviewControlIcons();
                updatePreviewHintForState();
                if (isPlaying) {
                    restartPreviewSubTickIfNeeded();
                } else {
                    uiHandler.removeCallbacks(previewSubTickTask);
                }
            }

            @Override
            public void onPlayerError(@NonNull PlaybackException error) {
                if (boundSeq != playReqSeq || !previewMatches()) return;
                if (!useProxy && !WebViewSniffer.isLocalProxyUrl(boundUrl)) {
                    if (previewPlayer != null) {
                        long curPos = Math.max(0L, previewPlayer.getCurrentPosition());
                        if (curPos > 2000L) resumeMs = curPos;
                    }
                    previewHint.setText("直连异常，自动切换本地媒体代理重试...");
                    startPreviewExo(boundUrl, boundHeaders, true);
                    return;
                }
                hidePreviewLoadingNow();
                previewHint.setText("小窗加载失败，点击全屏可用外部播放或换源");
            }
        };
        previewPlayer.addListener(previewPlayerListener);

        // Reflect exact current playback state cleanly (even if alreadyReady && currently rebuffering!)
        if (initialState == Player.STATE_BUFFERING) {
            if (previewPrepared) {
                schedulePreviewLoadingDebounced();
            } else {
                showPreviewLoadingImmediate();
            }
        } else {
            hidePreviewLoadingNow();
        }
        if (previewPrepared) {
            if (previewBackdrop != null) previewBackdrop.setVisibility(View.GONE);
            updatePreviewHintForState();
        }
        syncPreviewControlIcons();
        loadPreviewExternalSubtitleIfNeeded();
    }

    private boolean canHandoffPreviewToFullscreen() {
        return ExoPlayerHolder.loadPreferredEngine(this) == ExoPlayerHolder.ENGINE_EXO
                && previewPlayer != null
                && previewPlayer.getPlayerError() == null
                && previewPlayer.getPlaybackState() != Player.STATE_IDLE
                && previewMatches() && !previewResolvedUrl.isEmpty()
                && ActivePlaybackSession.get().isOwnedBy(detailOwnerToken);
    }

    private void openFullscreenPlayer() {
        if (launchingFullscreenGuard) return;
        if (detail == null || detail.playLines.isEmpty()) {
            Toast.makeText(this, "当前暂无可播线路，请稍候或选择匹配片源", Toast.LENGTH_SHORT).show();
            return;
        }
        if (!currentSiteKey.equals(detail.siteKey) || !currentVodId.equals(detail.vodId)) return;
        launchingFullscreenGuard = true;
        deferredByPip = false;
        launchedFullscreen = true;
        ActivePlaybackSession session = ActivePlaybackSession.get();
        if (session.isPipActive() && !session.isLivePip()
                && detail.siteKey.equals(session.getPipSiteKey())
                && detail.vodId.equals(session.getPipVodId())) {
            invalidatePreview();
            pendingPipWindowGen = session.getPipWindowGen();
            PlayerActivity.expandPip(this, detail, pendingPipWindowGen);
            return;
        }
        // A fresh ordinary fullscreen launch must not consume a stale PiP-close snapshot
        // from an earlier visit with a different selected episode.
        pendingPipWindowGen = 0L;
        session.discardClosedSnapshot();
        if (session.isLivePip()) LiveActivity.stopLivePipForVod();
        if (!previewMatches()) {
            invalidatePreview();
            releasePreviewPlayer();
            PlayerActivity.launch(this, detail, selectedLineIdx, selectedEpIdx, resumeMs,
                    null, null, null, null, true);
            return;
        }
        long pos = previewPlayer != null ? Math.max(0L, previewPlayer.getCurrentPosition()) : resumeMs;
        cancelActivePreviewResolve();

        // 0ms seamless handoff to PlayerActivity: keep ExoPlayer alive and streaming!
        if (canHandoffPreviewToFullscreen()) {
            String playFlag = detail.playLines.get(selectedLineIdx).flag;
            ActivePlaybackSession.get().syncMetadata(
                    detailOwnerToken,
                    playFlag,
                    selectedLineIdx,
                    selectedEpIdx,
                    previewResolvedUrl,
                    previewHeaders,
                    previewUseProxy,
                    previewDecoderMode,
                    previewVariants,
                    previewSubtitles,
                    previewActiveExtSubIdx,
                    previewUserDisabledSub,
                    previewPrepared);
            ActivePlaybackSession.get().syncSubtitleOffset(detailOwnerToken, previewSubtitleOffsetMs);
            ActivePlaybackSession.get().syncDanmakuTracks(detailOwnerToken, previewDanmaku);
            uiHandler.removeCallbacks(showPreviewLoadingTask);
            cancelPreviewExternalSub();
            if (previewPlayerListener != null) {
                try {
                    previewPlayer.removeListener(previewPlayerListener);
                } catch (Throwable ignored) {
                }
                previewPlayerListener = null;
            }
            previewPlayer.setVolume(1f);
            previewView.setPlayer(null);
            if (ActivePlaybackSession.get().beginHandoff(detailOwnerToken, ActivePlaybackSession.HANDOFF_TO_PLAYER)) {
                previewPlayer = null;
                PlayerActivity.launch(
                        this,
                        detail,
                        selectedLineIdx,
                        selectedEpIdx,
                        pos,
                        previewResolvedUrl,
                        previewHeaders,
                        previewVariants,
                        previewSubtitles,
                        previewDanmaku,
                        true);
                return;
            }
        }

        releasePreviewPlayer();
        PlayerActivity.launch(
                this,
                detail,
                selectedLineIdx,
                selectedEpIdx,
                pos,
                previewResolvedUrl,
                previewHeaders,
                previewVariants,
                previewSubtitles,
                previewDanmaku,
                true);
    }

    private void openFullscreenForEpisode(int epIdx) {
        if (detail == null || !currentSiteKey.equals(detail.siteKey) || !currentVodId.equals(detail.vodId)) return;
        if (launchingFullscreenGuard) return;
        if (detail == null || detail.playLines.isEmpty()) return;
        launchingFullscreenGuard = true;
        launchedFullscreen = true;
        deferredByPip = false;
        pendingPipWindowGen = 0L;
        ActivePlaybackSession.get().discardClosedSnapshot();
        invalidatePreview();
        if (ActivePlaybackSession.get().isLivePip()) LiveActivity.stopLivePipForVod();
        releasePreviewPlayer();
        PlayerActivity.launch(this, detail, selectedLineIdx, epIdx, 0L, null, null, null, null, true);
    }

    private void refreshFavoriteState(String siteKey, String vodId) {
        CoreBridge.listFavorites(120, 0, (ok, env, err) -> {
            if (!ok || env == null || isFinishing()) return;
            JSONArray arr = env.optJSONArray("data");
            boolean matched = false;
            if (arr != null) {
                for (int i = 0; i < arr.length(); i++) {
                    JSONObject f = arr.optJSONObject(i);
                    if (f != null && siteKey.equals(f.optString("site_key", ""))
                            && vodId.equals(f.optString("vod_id", ""))) {
                        matched = true;
                        break;
                    }
                }
            }
            applyFavoriteUi(matched);
        });
    }

    private void applyFavoriteUi(boolean fav) {
        isFavorited = fav;
        if (favPill == null) return;
        favPill.setBackground(Theme.focusableCardBg(DetailActivity.this, Theme.BG_PILL_SUBTLE, isFavorited, 20f));
        if (favPillLabel != null) {
            favPillLabel.setText(isFavorited ? "已收藏" : "收藏");
            favPillLabel.setTextColor(isFavorited ? Theme.ACCENT_AMBER : Theme.TEXT_PRIMARY);
        }
        if (favPill.getChildCount() > 0 && favPill.getChildAt(0) instanceof ImageView) {
            ((ImageView) favPill.getChildAt(0)).setImageDrawable(Icons.of(
                    DetailActivity.this,
                    isFavorited ? Icons.Name.STAR_FILLED : Icons.Name.STAR,
                    16f,
                    isFavorited ? Theme.ACCENT_AMBER : Theme.TEXT_PRIMARY));
        }
    }

    private void toggleFavorite() {
        if (detail == null) return;
        try {
            JSONObject obj = new JSONObject();
            obj.put("id", detail.siteKey + "::" + detail.vodId);
            obj.put("site_key", detail.siteKey);
            obj.put("vod_id", detail.vodId);
            obj.put("title", detail.title);
            obj.put("poster", detail.poster);
            obj.put("remarks", detail.remarks);
            obj.put("created_at", System.currentTimeMillis() / 1000L);
            CoreBridge.toggleFavorite(obj.toString(), (ok, env, err) -> {
                if (ok && env != null) {
                    applyFavoriteUi(env.optBoolean("data", false));
                    Toast.makeText(DetailActivity.this, isFavorited ? "已加入收藏" : "已取消收藏", Toast.LENGTH_SHORT).show();
                }
            });
        } catch (Throwable ignored) {
        }
    }

    private void releasePreviewPlayer() {
        uiHandler.removeCallbacks(showPreviewLoadingTask);
        cancelPreviewExternalSub();
        if (previewPlayer != null) {
            try {
                if (previewPlayerListener != null) {
                    previewPlayer.removeListener(previewPlayerListener);
                    previewPlayerListener = null;
                }
                if (previewView != null) {
                    previewView.setPlayer(null);
                }
            } catch (Throwable ignored) {
            }
            if (ActivePlaybackSession.get().isOwnedBy(detailOwnerToken)) {
                ActivePlaybackSession.get().forceReleaseIfOwned(detailOwnerToken);
            } else if (!ActivePlaybackSession.get().isCurrentPlayer(previewPlayer)) {
                try {
                    previewPlayer.release();
                } catch (Throwable ignored) {
                }
            }
            previewPlayer = null;
        } else {
            ActivePlaybackSession.get().releaseIfOwned(detailOwnerToken);
        }
        previewPrepared = false;
    }

    @Override
    protected void onPause() {
        super.onPause();
        inForeground = false;
        uiHandler.removeCallbacks(previewSubTickTask);
        if (ActivePlaybackSession.get().isHandingOffFrom(detailOwnerToken)) {
            return;
        }
        if (previewPlayer != null && (previewPlayer.isPlaying() || previewPlayer.getPlayWhenReady())) {
            pausedByLifecycle = true;
            previewPlayer.pause();
            syncPreviewControlIcons();
        }
    }

    @Override
    protected void onStop() {
        super.onStop();
        ActivePlaybackSession.get().pauseIfStillOwnedOnStop(detailOwnerToken);
    }

    @Override
    protected void onDestroy() {
        ActivePlaybackSession.get().removePipListener(pipListener);
        ++selectionVersion;
        invalidatePreview();
        cancelPreviewExternalSub();
        uiHandler.removeCallbacksAndMessages(null);
        releasePreviewPlayer();
        super.onDestroy();
    }
}
