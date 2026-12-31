package dev.dragonfly.android.player;

/** Pure playback interaction rules shared by the Activity implementations and unit tests. */
public final class PlaybackUiPolicy {
    private PlaybackUiPolicy() {
    }

    public static boolean shouldPauseOnLifecycle(boolean inPip,
                                                  boolean backgroundPlaybackEnabled,
                                                  boolean wantsPlayback) {
        return !inPip && !backgroundPlaybackEnabled && wantsPlayback;
    }

    public static String seriesMarkerKey(String siteKey, String vodId) {
        return (siteKey != null ? siteKey : "") + "::" + (vodId != null ? vodId : "");
    }

    public static boolean canOpenSubtitlePanel(boolean rootReady, boolean finishing) {
        return rootReady && !finishing;
    }

    public static long clampSubtitleOffset(long offsetMs) {
        return Math.max(-15_000L, Math.min(15_000L, offsetMs));
    }

    public static int nextScalingMode(int current, int modeCount) {
        if (modeCount <= 0) return 0;
        return (Math.max(0, current) + 1) % modeCount;
    }

    public static float holdSpeed(float normalSpeed) {
        if (Float.isNaN(normalSpeed) || Float.isInfinite(normalSpeed) || normalSpeed <= 0f) {
            return 2f;
        }
        return normalSpeed < 2.0f ? 2.0f : 3.0f;
    }

    public static boolean shouldSkipIntro(long positionMs, long introSkipMs) {
        return introSkipMs > 0L && positionMs >= 0L && positionMs < introSkipMs;
    }

    public static boolean shouldAdvanceAtOutro(long positionMs, long durationMs, long outroSkipMs) {
        return outroSkipMs > 0L && durationMs > outroSkipMs
                && positionMs >= Math.max(0L, durationMs - outroSkipMs);
    }

    public static boolean validMarkers(long duration, long intro, long outro) {
        return intro >= 0 && outro >= 0 && outro < duration && intro < duration - outro;
    }

    public static boolean skipBlocked(boolean seeking, int gesture, boolean tvPending) {
        return seeking || gesture == 1 || tvPending;
    }

    public static boolean sameTarget(String site, String vod, int line, int ep,
                                     String otherSite, String otherVod, int otherLine, int otherEp) {
        return site != null && vod != null && site.equals(otherSite) && vod.equals(otherVod)
                && line == otherLine && ep == otherEp;
    }

    public static boolean canStart(boolean visible, boolean background, boolean userPaused,
                                    boolean interrupted, boolean granted) {
        return (visible || background) && !userPaused && !interrupted && granted;
    }

    public static boolean currentRequest(long seq, long currentSeq, Object bound, Object active) {
        return seq == currentSeq && bound != null && bound == active;
    }

    public static boolean acceptsSelection(long stream, long current, long selection,
                                            long latest, long search, long latestSearch) {
        return stream == current && selection == latest && search == latestSearch;
    }

    public static int migrateLeave(Object auto, Object background) {
        if (Boolean.TRUE.equals(background)) return ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO;
        return Boolean.FALSE.equals(auto) ? ExoPlayerHolder.LEAVE_PAUSE : ExoPlayerHolder.LEAVE_AUTO_PIP;
    }

    public static boolean shouldAnimateSheet(boolean api26OrLater,
                                             boolean animatorsEnabled,
                                             float durationScale) {
        return api26OrLater && animatorsEnabled && durationScale > 0f;
    }

    /** True when the framework has delivered the PiP-dismiss path and onStop must release. */
    public static boolean shouldReleasePipAfterStop(boolean wasInPip, boolean currentlyInPip) {
        return wasInPip && !currentlyInPip;
    }

    /** True when PiP was closed while the Activity is already stopped/created. */
    public static boolean shouldReleaseClosedPipImmediately(boolean wasInPip,
                                                              boolean currentlyInPip,
                                                              boolean lifecycleCreated) {
        return wasInPip && !currentlyInPip && lifecycleCreated;
    }

    public static int normalizeLeaveBehavior(int behavior) {
        return behavior == ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO
                || behavior == ExoPlayerHolder.LEAVE_PAUSE
                ? behavior : ExoPlayerHolder.LEAVE_AUTO_PIP;
    }

    public static int doubleTapAction(float tapX, int viewWidth) {
        if (viewWidth <= 0) return 0;
        float fraction = tapX / (float) viewWidth;
        if (fraction < 0.30f) return -10;
        if (fraction > 0.70f) return 10;
        return 0;
    }


    public static final class PreviewRequest {
        public final String site, vod, flag;
        public final int line, episode;
        private final long selectionVersion;
        public final long request;

        public PreviewRequest(String site, String vod, int line, int episode, String flag,
                              long selectionVersion, long request) {
            this.site = site;
            this.vod = vod;
            this.line = line;
            this.episode = episode;
            this.flag = flag;
            this.selectionVersion = selectionVersion;
            this.request = request;
        }

        public boolean current(long selection, long sequence) {
            return selectionVersion == selection && request == sequence;
        }
    }

    public enum SystemState {
        SYS_IDLE, SYS_PREPARING, SYS_READY, SYS_COMPLETED, SYS_ERROR;

        public boolean terminal() { return this == SYS_COMPLETED || this == SYS_ERROR; }
        public boolean canStart() { return this == SYS_READY; }
    }

    public enum TransportAction { KEEP, RESUME, PAUSE, REPLAY, RETRY }

    public static TransportAction transportAction(boolean playOnly, SystemState system,
                                                   boolean failed, boolean ended, boolean paused) {
        if (failed || system == SystemState.SYS_ERROR) return TransportAction.RETRY;
        if (ended || system == SystemState.SYS_COMPLETED) return TransportAction.REPLAY;
        if (paused) return TransportAction.RESUME;
        return playOnly ? TransportAction.KEEP : TransportAction.PAUSE;
    }

    public enum SeekAction { BLOCK, PAUSE_AT_TARGET, SEEK }

    public static SeekAction seekAction(SystemState system, boolean ended) {
        if (system.terminal()) return SeekAction.BLOCK;
        return ended ? SeekAction.PAUSE_AT_TARGET : SeekAction.SEEK;
    }

    /** A decoder message superseding a seek preview owns the banner until explicitly cleared. */
    public static final class SeekBanner {
        private boolean preview;
        public void show(boolean seek) { preview = seek; }
        public boolean cancel() {
            boolean hide = preview;
            preview = false;
            return hide;
        }
    }

    /** Separates persistent decoder errors from short-lived gesture feedback. */
    public static final class CenterBanner {
        public static final long DELAY_MS = 1400L;
        private String persistentError;
        private String temporary;

        public void showError(String text) {
            persistentError = text;
            temporary = null;
        }

        public void showTemporary(String text) {
            temporary = text;
        }

        public String onTimeout(SystemState state) {
            temporary = null;
            if (state == SystemState.SYS_ERROR && persistentError != null) {
                return persistentError;
            }
            return null;
        }

        public String persistentError() { return persistentError; }
        public String temporary() { return temporary; }

        public void clear() {
            persistentError = null;
            temporary = null;
        }
    }

    public static final class EpisodeSkips {
        public boolean introApplied, outroApplied;
        public void reset() { introApplied = outroApplied = false; }
        public boolean consumeIntro(long pos, long intro) {
            if (introApplied) return false;
            introApplied = true;
            return shouldSkipIntro(pos, intro);
        }
    }

    public static long terminalPosition(SystemState state, long position, long duration) {
        return Math.max(0L, state == SystemState.SYS_COMPLETED && duration > 0 ? duration : position);
    }

    public static String systemActionLabel(SystemState state, boolean exoTerminalError,
                                            boolean activePlaying) {
        if (state == SystemState.SYS_COMPLETED) return "重播";
        if (state == SystemState.SYS_ERROR || exoTerminalError) return "重试";
        return activePlaying ? "暂停" : "播放";
    }

    public static String playbackActionLabel(SystemState state, boolean exoTerminalError,
                                              boolean exoEnded, boolean activePlaying) {
        if (exoEnded && !exoTerminalError) return "重播";
        return systemActionLabel(state, exoTerminalError, activePlaying);
    }

    /** Media3 error -> IDLE must not be accepted as a background start candidate. */
    public static boolean canAutoStartExo(boolean terminalError, int playbackState,
                                          boolean errorFree) {
        return !terminalError && errorFree
                && (playbackState == androidx.media3.common.Player.STATE_BUFFERING
                || playbackState == androidx.media3.common.Player.STATE_READY);
    }

    public static boolean exoBlocksOutput(boolean hasExo, boolean terminalError) {
        return hasExo && terminalError;
    }

    public static boolean canReplayExo(int state, boolean terminalError, boolean errorFree) {
        return state == androidx.media3.common.Player.STATE_ENDED && !terminalError && errorFree;
    }

    public static boolean acceptsAudioInterruption(SystemState state, boolean exoTerminalError,
                                                    boolean hasOutput) {
        return hasOutput && !state.terminal() && !exoTerminalError;
    }

    public static int terminalSeekProgress(SystemState state, long position, long duration, int max) {
        if (state == SystemState.SYS_COMPLETED) return max;
        return duration <= 0 ? 0 : (int) (max * Math.min(1d, Math.max(0L, position) / (double) duration));
    }

    public static boolean canSaveProgress(boolean prepared, boolean started, boolean valid,
                                          int line, int episode, int boundLine, int boundEpisode) {
        return prepared && started && valid && line == boundLine && episode == boundEpisode;
    }

    public static java.util.HashMap<String, String> copyHeaders(java.util.Map<String, String> source) {
        return source == null ? new java.util.HashMap<>() : new java.util.HashMap<>(source);
    }

    public static String liveNotificationLabel(boolean paused, boolean loading, int line) {
        if (paused) return "直播已暂停 · 点击继续";
        return loading ? "直播加载中" : "直播 · 线路 " + (line + 1) + " · 后台播放中";
    }

    public static String controlUri(boolean live, long generation, int command) {
        return "dragonfly://playback-bg/" + (live ? "live" : "vod") + "/" + generation + "/" + command;
    }

    public static final class TapSequence {
        public static final long WINDOW = 260L;
        private long tapSeq, firstUp = -1;
        private boolean doubleTapCandidate;
        public void down(long now) {
            tapSeq++;
            doubleTapCandidate = firstUp >= 0 && now - firstUp <= WINDOW;
            if (!doubleTapCandidate) firstUp = -1;
        }
        public void cancel() {
            tapSeq++;
            doubleTapCandidate = false;
            firstUp = -1;
        }
        public boolean finishDouble(long now) {
            boolean matched = doubleTapCandidate && now - firstUp <= WINDOW;
            cancel();
            if (!matched) firstUp = now;
            return matched;
        }
        public long sequence() { return tapSeq; }
        public boolean canFire(long seq) { return seq == tapSeq && firstUp >= 0 && !doubleTapCandidate; }
    }
}
