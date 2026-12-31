package dev.dragonfly.android.player;

import android.os.Handler;
import android.os.Looper;

import androidx.annotation.Nullable;
import androidx.media3.common.Player;
import androidx.media3.exoplayer.ExoPlayer;

import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Objects;

import dev.dragonfly.android.core.Models;

/**
 * Application-scoped active Media3 playback session enabling 0ms zero-reload handoff between
 * {@code DetailActivity} inline preview and {@code PlayerActivity} fullscreen playback.
 *
 * <p>Lifecycle guarantees:
 * <ul>
 *   <li>Only holds an {@link ExoPlayer} created with {@code ApplicationContext} (zero Activity leak).</li>
 *   <li>Strict handoff-direction gating: {@link #claimForPlayer} ONLY succeeds during
 *       {@link #HANDOFF_TO_PLAYER}, and {@link #claimForDetail} ONLY succeeds during
 *       {@link #HANDOFF_TO_DETAIL}, making PiP hijacking and double-tap races impossible.</li>
 *   <li>Holds a {@link WeakReference} to the active owner's {@link OwnerDetachCallback} so any
 *       forced takeover cleanly detaches surfaces/listeners before releasing the prior player.</li>
 *   <li>Immediate process-background hook ({@link #onAppEnteredBackground()}) plus a 2.5s watchdog
 *       eliminates ghost background audio when pressing Home or locking the screen mid-handoff.</li>
 * </ul>
 */
public final class ActivePlaybackSession {
    public static final int HANDOFF_NONE = 0;
    public static final int HANDOFF_TO_PLAYER = 1;
    public static final int HANDOFF_TO_DETAIL = 2;

    /** Sentinel: initial state, auto-select external subtitle #0 if present. */
    public static final int EXT_SUB_AUTO = -1;
    /** Sentinel: user explicitly selected an embedded subtitle track (do NOT auto-override with external #0). */
    public static final int EXT_SUB_EMBEDDED = -2;

    /** Callback invoked on the previous owner before a new registration replaces its shared player. */
    public interface OwnerDetachCallback {
        void onForceDetached();
    }

    private static final long HANDOFF_WATCHDOG_MS = 2_500L;
    private static final ActivePlaybackSession INSTANCE = new ActivePlaybackSession();

    private volatile Handler mainHandler;

    private ExoPlayer player;
    private String ownerToken = "";
    private WeakReference<OwnerDetachCallback> ownerDetachRef = new WeakReference<>(null);
    private String siteKey = "";
    private String vodId = "";
    private String playFlag = "";
    private int lineIndex = 0;
    private int episodeIndex = 0;
    private String resolvedUrl = "";
    private HashMap<String, String> headers = new HashMap<>();
    private boolean forceLocalProxy = false;
    private int decoderMode = ExoPlayerHolder.DECODER_AUTO;
    private ArrayList<Models.QualityVariant> variants = new ArrayList<>();
    private ArrayList<Models.SubtitleItem> subtitles = new ArrayList<>();
    private ArrayList<Models.DanmakuItem> danmakuTracks = new ArrayList<>();
    private int activeDanmakuIdx = 0;
    private String activeDanmakuUrl = "";
    private int activeExternalSubIdx = EXT_SUB_AUTO;
    private boolean userDisabledSubtitles = false;
    private long subtitleOffsetMs = 0L;
    private boolean prepared = false;
    private boolean backgroundPlaybackAllowed = false;
    private boolean pipActive = false;
    // A window survives decoder replacement, including intervals with no ExoPlayer.
    private String pipWindowOwner = "", pipSiteKey = "", pipVodId = "";
    private int pipLineIndex, pipEpisodeIndex, pipEngine;
    private boolean pipIsLive;
    private long pipWindowGen;

    public static final class PipClosedSnapshot {
        public final long windowGen, positionMs, durationMs;
        public final String siteKey, vodId, playFlag;
        public final int lineIndex, episodeIndex;
        public final boolean isLive;

        public PipClosedSnapshot(long generation, String site, String vod, String flag,
                                 int line, int episode, long position, long duration, boolean live) {
            windowGen = generation;
            siteKey = site;
            vodId = vod;
            playFlag = flag;
            lineIndex = line;
            episodeIndex = episode;
            positionMs = position;
            durationMs = duration;
            isLive = live;
        }

        public boolean matches(String site, String vod) {
            return !isLive && siteKey.equals(site) && vodId.equals(vod);
        }
    }

    private PipClosedSnapshot lastClosed;
    public interface PipStateListener {
        default void onPipOpened(long generation, String site, String vod) {}
        void onPipClosed(long generation, PipClosedSnapshot snapshot);
    }

    public PipClosedSnapshot consumeClosedSnapshot(String site, String vod, long expectedWindow) {
        if (lastClosed == null || expectedWindow <= 0 || lastClosed.windowGen != expectedWindow
                || !lastClosed.matches(site, vod)) return null;
        PipClosedSnapshot snapshot = lastClosed;
        lastClosed = null;
        return snapshot;
    }

    /**
     * Invalidates a delayed PiP-close snapshot when a new ordinary fullscreen session starts.
     * This prevents a stale window from being consumed after the user explicitly selected a
     * different episode or opened the same title through a fresh playback session.
     */
    public void discardClosedSnapshot() {
        lastClosed = null;
    }

    public void clearPipActiveWithSnapshot(String owner, PipClosedSnapshot snapshot) {
        if (!isOwnedByActivePip(owner)) return;
        lastClosed = snapshot != null && snapshot.windowGen == pipWindowGen && !pipIsLive
                && snapshot.matches(pipSiteKey, pipVodId) ? snapshot : null;
        pipActive = false;
        pipWindowOwner = pipSiteKey = pipVodId = "";
        pipLineIndex = pipEpisodeIndex = pipEngine = 0;
        pipIsLive = false;
        long closed = ++pipWindowGen;
        PipClosedSnapshot event = lastClosed;
        for (PipStateListener listener : new ArrayList<>(pipListeners)) {
            if (listener != null) listener.onPipClosed(closed, event);
        }
    }
    private final java.util.Set<PipStateListener> pipListeners =
            java.util.Collections.newSetFromMap(new java.util.WeakHashMap<>());

    public void addPipListener(PipStateListener listener) { pipListeners.add(listener); }
    public void removePipListener(PipStateListener listener) { pipListeners.remove(listener); }

    private int handoffDirection = HANDOFF_NONE;
    private String handoffFromOwner = "";

    private final Runnable handoffWatchdog = () -> {
        if (handoffDirection == HANDOFF_NONE || player == null) return;
        int dir = handoffDirection;
        handoffDirection = HANDOFF_NONE;
        handoffFromOwner = "";
        if (dir == HANDOFF_TO_DETAIL) {
            releaseAllInternal(true);
        } else {
            try {
                player.pause();
            } catch (Throwable ignored) {
            }
        }
    };

    private ActivePlaybackSession() {
    }

    public static ActivePlaybackSession get() {
        return INSTANCE;
    }

    private Handler getMainHandler() {
        if (mainHandler == null) {
            synchronized (this) {
                if (mainHandler == null) {
                    mainHandler = new Handler(Looper.getMainLooper());
                }
            }
        }
        return mainHandler;
    }

    /** Pure validation helper for deterministic unit testing of handoff guards. */
    public static boolean canClaimPlayerTransition(
            int currentHandoffDirection,
            int playbackState,
            boolean hasError,
            boolean urlNonEmpty,
            String sessionSite,
            String sessionVod,
            int sessionLine,
            int sessionEp,
            int sessionDecoder,
            String targetSite,
            String targetVod,
            int targetLine,
            int targetEp,
            int preferredDecoder) {
        if (currentHandoffDirection != HANDOFF_TO_PLAYER) return false;
        if (hasError || !urlNonEmpty || playbackState == Player.STATE_IDLE) return false;
        if (!Objects.equals(sessionSite, targetSite != null ? targetSite : "")) return false;
        if (!Objects.equals(sessionVod, targetVod != null ? targetVod : "")) return false;
        if (sessionLine != targetLine || sessionEp != targetEp) return false;
        return (sessionDecoder == preferredDecoder)
                || (preferredDecoder == ExoPlayerHolder.DECODER_AUTO
                        && sessionDecoder == ExoPlayerHolder.DECODER_FFMPEG_PREFER);
    }

    /** Pure validation helper for deterministic unit testing of return-to-detail handoff guards. */
    public static boolean canClaimDetailTransition(
            int currentHandoffDirection,
            int playbackState,
            boolean hasError,
            boolean urlNonEmpty,
            String sessionSite,
            String sessionVod,
            String targetSite,
            String targetVod) {
        if (currentHandoffDirection != HANDOFF_TO_DETAIL) return false;
        if (hasError || !urlNonEmpty || playbackState == Player.STATE_IDLE) return false;
        if (!Objects.equals(sessionSite, targetSite != null ? targetSite : "")) return false;
        return Objects.equals(sessionVod, targetVod != null ? targetVod : "");
    }

    /**
     * Registers a freshly created player as the sole active Media3 session.
     * Cleanly notifies and detaches any prior owner (e.g. a background PiP Activity) BEFORE
     * releasing the prior {@link ExoPlayer} so no Activity ever retains a released player reference.
     */
    public boolean register(
            String owner,
            @Nullable OwnerDetachCallback detachCallback,
            ExoPlayer newPlayer,
            String siteKey,
            String vodId,
            String playFlag,
            int lineIndex,
            int episodeIndex,
            String resolvedUrl,
            @Nullable HashMap<String, String> headers,
            boolean forceLocalProxy,
            int decoderMode,
            @Nullable List<Models.QualityVariant> variants,
            @Nullable List<Models.SubtitleItem> subtitles,
            int activeExternalSubIdx,
            boolean userDisabledSubtitles) {
        if (pipActive && !isOwnedByActivePip(owner)) return false;
        cancelHandoffWatchdog();
        if (this.player != null && this.player != newPlayer) {
            if (!Objects.equals(this.ownerToken, owner)) {
                notifyOwnerForceDetached();
            }
            try {
                this.player.release();
            } catch (Throwable ignored) {
            }
        }
        this.player = newPlayer;
        this.ownerToken = owner != null ? owner : "";
        this.ownerDetachRef = new WeakReference<>(detachCallback);
        this.siteKey = siteKey != null ? siteKey : "";
        this.vodId = vodId != null ? vodId : "";
        this.playFlag = playFlag != null ? playFlag : "";
        this.lineIndex = Math.max(0, lineIndex);
        this.episodeIndex = Math.max(0, episodeIndex);
        this.resolvedUrl = resolvedUrl != null ? resolvedUrl : "";
        this.headers = headers != null ? new HashMap<>(headers) : new HashMap<>();
        this.forceLocalProxy = forceLocalProxy;
        this.decoderMode = decoderMode;
        this.variants = variants != null ? new ArrayList<>(variants) : new ArrayList<>();
        this.subtitles = subtitles != null ? new ArrayList<>(subtitles) : new ArrayList<>();
        this.activeExternalSubIdx = activeExternalSubIdx;
        this.userDisabledSubtitles = userDisabledSubtitles;
        this.subtitleOffsetMs = 0L;
        this.prepared = newPlayer != null && newPlayer.getPlaybackState() == Player.STATE_READY;
        this.handoffDirection = HANDOFF_NONE;
        this.handoffFromOwner = "";
        backgroundPlaybackAllowed = false;
        if (isOwnedByActivePip(owner)) {
            setPipActive(owner, true, siteKey, vodId, lineIndex, episodeIndex,
                    ExoPlayerHolder.ENGINE_EXO, false);
        }
        return true;
    }

    /** Updates mutable metadata on the active session when owned by {@code owner}. */
    public void syncMetadata(
            String owner,
            String playFlag,
            int lineIndex,
            int episodeIndex,
            String resolvedUrl,
            @Nullable HashMap<String, String> headers,
            boolean forceLocalProxy,
            int decoderMode,
            @Nullable List<Models.QualityVariant> variants,
            @Nullable List<Models.SubtitleItem> subtitles,
            int activeExternalSubIdx,
            boolean userDisabledSubtitles,
            boolean prepared) {
        if (!isOwnedBy(owner)) return;
        this.playFlag = playFlag != null ? playFlag : "";
        this.lineIndex = Math.max(0, lineIndex);
        this.episodeIndex = Math.max(0, episodeIndex);
        this.resolvedUrl = resolvedUrl != null ? resolvedUrl : "";
        this.headers = headers != null ? new HashMap<>(headers) : new HashMap<>();
        this.forceLocalProxy = forceLocalProxy;
        this.decoderMode = decoderMode;
        this.variants = variants != null ? new ArrayList<>(variants) : new ArrayList<>();
        this.subtitles = subtitles != null ? new ArrayList<>(subtitles) : new ArrayList<>();
        this.activeExternalSubIdx = activeExternalSubIdx;
        this.userDisabledSubtitles = userDisabledSubtitles;
        this.prepared = prepared;
    }

    public void markPrepared(String owner, boolean isPrepared) {
        if (isOwnedBy(owner)) {
            this.prepared = isPrepared;
        }
    }

    public void syncDanmakuTracks(String owner, @Nullable List<Models.DanmakuItem> tracks) {
        syncDanmakuTracks(owner, tracks, this.activeDanmakuIdx, this.activeDanmakuUrl);
    }

    public void syncDanmakuTracks(
            String owner,
            @Nullable List<Models.DanmakuItem> tracks,
            int activeIdx,
            @Nullable String activeUrl) {
        if (!isOwnedBy(owner)) return;
        this.danmakuTracks = tracks != null ? new ArrayList<>(tracks) : new ArrayList<>();
        this.activeDanmakuIdx = activeIdx;
        this.activeDanmakuUrl = activeUrl != null ? activeUrl : "";
    }

    public ArrayList<Models.DanmakuItem> getDanmakuTracksCopy() {
        return new ArrayList<>(danmakuTracks);
    }

    public int getActiveDanmakuIdx() {
        return activeDanmakuIdx;
    }

    public String getActiveDanmakuUrl() {
        return activeDanmakuUrl;
    }

    public void syncSubtitleState(
            String owner,
            @Nullable List<Models.SubtitleItem> subtitles,
            int activeExternalSubIdx,
            boolean userDisabledSubtitles) {
        if (!isOwnedBy(owner)) return;
        if (subtitles != null) {
            this.subtitles = new ArrayList<>(subtitles);
        }
        this.activeExternalSubIdx = activeExternalSubIdx;
        this.userDisabledSubtitles = userDisabledSubtitles;
    }

    public void syncSubtitleOffset(String owner, long offsetMs) {
        if (isOwnedBy(owner)) {
            this.subtitleOffsetMs = offsetMs;
        }
    }

    public long getSubtitleOffsetMs() {
        return subtitleOffsetMs;
    }

    /**
     * Marks the active session as transitioning between {@code DetailActivity} and
     * {@code PlayerActivity} without pausing or releasing the underlying {@link ExoPlayer}.
     */
    public boolean beginHandoff(String owner, int direction) {
        if (direction != HANDOFF_TO_PLAYER && direction != HANDOFF_TO_DETAIL) {
            return false;
        }
        if (!isOwnedBy(owner) || player == null || player.getPlayerError() != null) {
            return false;
        }
        if (player.getPlaybackState() == Player.STATE_IDLE) {
            return false;
        }
        this.handoffDirection = direction;
        this.handoffFromOwner = owner;
        cancelHandoffWatchdog();
        getMainHandler().postDelayed(handoffWatchdog, HANDOFF_WATCHDOG_MS);
        return true;
    }

    public boolean isHandingOffFrom(String owner) {
        return handoffDirection != HANDOFF_NONE && Objects.equals(handoffFromOwner, owner);
    }

    public boolean isOwnedBy(String owner) {
        return player != null && owner != null && !owner.isEmpty() && owner.equals(ownerToken);
    }

    /** Returns true if {@code candidate} is the live shared player instance (regardless of owner). */
    public boolean isCurrentPlayer(@Nullable ExoPlayer candidate) {
        return candidate != null && candidate == this.player;
    }

    /** Returns true if a {@link #HANDOFF_TO_DETAIL} transition is waiting for {@code (siteKey, vodId)}. */
    public boolean peekPendingDetailHandoffMatch(String targetSiteKey, String targetVodId) {
        if (player == null) return false;
        return canClaimDetailTransition(
                handoffDirection,
                player.getPlaybackState(),
                player.getPlayerError() != null,
                !resolvedUrl.isEmpty(),
                siteKey,
                vodId,
                targetSiteKey,
                targetVodId);
    }

    /**
     * Claims the live {@link ExoPlayer} for {@code PlayerActivity} ONLY during an explicit
     * {@link #HANDOFF_TO_PLAYER} transition.
     */
    @Nullable
    public ActivePlaybackSession claimForPlayer(
            String newOwner,
            @Nullable OwnerDetachCallback detachCallback,
            String targetSiteKey,
            String targetVodId,
            int targetLineIdx,
            int targetEpIdx,
            int preferredDecoderMode) {
        if (player == null || pipActive) return null;
        if (!canClaimPlayerTransition(
                handoffDirection,
                player.getPlaybackState(),
                player.getPlayerError() != null,
                !resolvedUrl.isEmpty(),
                siteKey,
                vodId,
                lineIndex,
                episodeIndex,
                decoderMode,
                targetSiteKey,
                targetVodId,
                targetLineIdx,
                targetEpIdx,
                preferredDecoderMode)) {
            return null;
        }
        cancelHandoffWatchdog();
        this.ownerToken = newOwner != null ? newOwner : "";
        this.ownerDetachRef = new WeakReference<>(detachCallback);
        this.handoffDirection = HANDOFF_NONE;
        this.handoffFromOwner = "";
        return this;
    }

    /**
     * Reclaims the live {@link ExoPlayer} for {@code DetailActivity} ONLY during an explicit
     * {@link #HANDOFF_TO_DETAIL} transition — never hijacks an active PiP {@code PlayerActivity}!
     */
    @Nullable
    public ActivePlaybackSession claimForDetail(
            String newOwner,
            @Nullable OwnerDetachCallback detachCallback,
            String targetSiteKey,
            String targetVodId) {
        if (player == null || pipActive) return null;
        if (!canClaimDetailTransition(
                handoffDirection,
                player.getPlaybackState(),
                player.getPlayerError() != null,
                !resolvedUrl.isEmpty(),
                siteKey,
                vodId,
                targetSiteKey,
                targetVodId)) {
            return null;
        }
        cancelHandoffWatchdog();
        this.ownerToken = newOwner != null ? newOwner : "";
        this.ownerDetachRef = new WeakReference<>(detachCallback);
        this.handoffDirection = HANDOFF_NONE;
        this.handoffFromOwner = "";
        return this;
    }

    /**
     * Invoked by {@code ModernAppInit} when ALL non-PiP Activities have stopped (app entered background
     * or screen locked). Immediately cancels pending handoffs so audio NEVER leaks for 2.5s!
     */
    public void onAppEnteredBackground() {
        if (player == null) return;
        if (isOwnedByActivePip(ownerToken)) return;
        if (backgroundPlaybackAllowed && handoffDirection == HANDOFF_NONE) {
            return;
        }
        if (handoffDirection == HANDOFF_TO_DETAIL) {
            releaseAllInternal(true);
            return;
        }
        if (handoffDirection == HANDOFF_TO_PLAYER) {
            handoffDirection = HANDOFF_NONE;
            handoffFromOwner = "";
            cancelHandoffWatchdog();
        }
        try {
            player.pause();
        } catch (Throwable ignored) {
        }
    }

    /** Releases the player ONLY if still owned by {@code owner} and not actively handing off. */
    public void releaseIfOwned(String owner) {
        if (!isOwnedBy(owner)) return;
        if (isHandingOffFrom(owner)) return;
        releaseAllInternal(false);
    }

    /** Unconditionally releases if owned by {@code owner}, cancelling any pending handoff. */
    public void forceReleaseIfOwned(String owner) {
        if (!isOwnedBy(owner)) return;
        releaseAllInternal(false);
    }

    /** Safely pauses if this owner still holds the player when going fully to background (`onStop`). */
    public void pauseIfStillOwnedOnStop(String owner) {
        if (!isOwnedBy(owner) || player == null) return;
        if (backgroundPlaybackAllowed || isOwnedByActivePip(owner)) return;
        if (handoffDirection != HANDOFF_NONE) {
            handoffDirection = HANDOFF_NONE;
            handoffFromOwner = "";
            cancelHandoffWatchdog();
        }
        try {
            player.pause();
        } catch (Throwable ignored) {
        }
    }

    /** Enables the explicit user-selected background playback mode for the active owner. */
    public void setBackgroundPlaybackAllowed(String owner, boolean allowed) {
        if (isOwnedBy(owner)) {
            backgroundPlaybackAllowed = allowed;
        }
    }

    public boolean isBackgroundPlaybackAllowed() {
        return backgroundPlaybackAllowed;
    }

    public void setPipActive(String owner, boolean active) {
        setPipActive(owner, active, siteKey, vodId, lineIndex, episodeIndex,
                ExoPlayerHolder.ENGINE_EXO, false);
    }

    public void setPipActive(String owner, boolean active, String site, String vod,
                             int line, int episode, int engine, boolean live) {
        if (owner == null || owner.isEmpty()) return;
        if (!active) {
            clearPipActiveWithSnapshot(owner, null);
            return;
        }
        boolean opened = !isOwnedByActivePip(owner);
        if (opened) {
            ++pipWindowGen;
            lastClosed = null;
        }
        pipActive = true;
        pipWindowOwner = owner;
        pipSiteKey = site != null ? site : "";
        pipVodId = vod != null ? vod : "";
        pipLineIndex = line;
        pipEpisodeIndex = episode;
        pipEngine = engine;
        pipIsLive = live;
        if (opened && !live) {
            for (PipStateListener listener : new ArrayList<>(pipListeners)) {
                if (listener != null) listener.onPipOpened(pipWindowGen, pipSiteKey, pipVodId);
            }
        }
        if (player != null && !isOwnedBy(owner)) releaseAllInternal(true);
    }

    public boolean isPipActive() { return pipActive; }
    public boolean isOwnedByActivePip(String owner) {
        return pipActive && pipWindowOwner.equals(owner);
    }
    public static boolean shouldDeferDetailPreview(boolean active) { return active; }
    public long getPipWindowGen() { return pipWindowGen; }
    public String getPipSiteKey() { return pipSiteKey; }
    public String getPipVodId() { return pipVodId; }
    public int getPipLineIndex() { return pipLineIndex; }
    public int getPipEpisodeIndex() { return pipEpisodeIndex; }
    public int getPipEngine() { return pipEngine; }
    public boolean isLivePip() { return pipActive && pipIsLive; }

    private void notifyOwnerForceDetached() {
        OwnerDetachCallback cb = ownerDetachRef != null ? ownerDetachRef.get() : null;
        ownerDetachRef = new WeakReference<>(null);
        if (cb != null) {
            try {
                cb.onForceDetached();
            } catch (Throwable ignored) {
            }
        }
    }

    private void cancelHandoffWatchdog() {
        if (mainHandler != null) {
            mainHandler.removeCallbacks(handoffWatchdog);
        }
    }

    private void releaseAllInternal(boolean notifyOwner) {
        cancelHandoffWatchdog();
        handoffDirection = HANDOFF_NONE;
        handoffFromOwner = "";
        ownerToken = "";
        if (notifyOwner) {
            notifyOwnerForceDetached();
        } else {
            ownerDetachRef = new WeakReference<>(null);
        }
        if (player != null) {
            try {
                player.release();
            } catch (Throwable ignored) {
            }
            player = null;
        }
        siteKey = "";
        vodId = "";
        playFlag = "";
        resolvedUrl = "";
        headers.clear();
        variants.clear();
        subtitles.clear();
        danmakuTracks.clear();
        activeDanmakuIdx = 0;
        activeDanmakuUrl = "";
        activeExternalSubIdx = EXT_SUB_AUTO;
        userDisabledSubtitles = false;
        subtitleOffsetMs = 0L;
        prepared = false;
        backgroundPlaybackAllowed = false;
    }

    // ---- Read-only accessors for claiming Activities ----

    public ExoPlayer getPlayer() {
        return player;
    }

    public String getPlayFlag() {
        return playFlag;
    }

    public int getLineIndex() {
        return lineIndex;
    }

    public int getEpisodeIndex() {
        return episodeIndex;
    }

    public String getResolvedUrl() {
        return resolvedUrl;
    }

    public HashMap<String, String> getHeadersCopy() {
        return new HashMap<>(headers);
    }

    public boolean isForceLocalProxy() {
        return forceLocalProxy;
    }

    public int getDecoderMode() {
        return decoderMode;
    }

    public ArrayList<Models.QualityVariant> getVariantsCopy() {
        return new ArrayList<>(variants);
    }

    public ArrayList<Models.SubtitleItem> getSubtitlesCopy() {
        return new ArrayList<>(subtitles);
    }

    public int getActiveExternalSubIdx() {
        return activeExternalSubIdx;
    }

    public boolean isUserDisabledSubtitles() {
        return userDisabledSubtitles;
    }

    public boolean isPrepared() {
        return prepared;
    }
}
