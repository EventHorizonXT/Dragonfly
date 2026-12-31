package dev.dragonfly.tv.legacy;

/** No Android dependencies: these decisions run identically on Dalvik and in JVM tests. */
final class LegacyPlaybackPolicy {
    enum PlayerLifecycleState { IDLE, PREPARING, READY, COMPLETED, ERROR }
    enum Key { PLAY, PAUSE, TOGGLE }
    enum Action { NONE, START, PAUSE, PAUSE_PENDING_RECONNECT, REPLAY, RETRY }
    PlayerLifecycleState state = PlayerLifecycleState.IDLE;
    boolean userPaused, interruptedByAudio, audioDucked;
    boolean introSkipApplied, outroSkipApplied;
    long introMs, outroMs;

    boolean terminal() {
        return state == PlayerLifecycleState.COMPLETED || state == PlayerLifecycleState.ERROR;
    }

    boolean mayStart(boolean visible, boolean surface) {
        return visible && surface && state == PlayerLifecycleState.READY && !userPaused && !interruptedByAudio;
    }

    boolean mayReconnect(boolean visible, boolean surface) {
        return visible && surface && state == PlayerLifecycleState.IDLE && !userPaused && !interruptedByAudio;
    }

    boolean maySave(boolean live, boolean prepared, long position, long duration) {
        return !live && prepared && (state == PlayerLifecycleState.READY || state == PlayerLifecycleState.COMPLETED)
                && position >= 0 && (position > 0 || duration > 0);
    }

    boolean validMarkers(long duration) {
        return validMarkers(duration, introMs, outroMs);
    }

    static boolean validMarkers(long duration, long intro, long outro) {
        return duration > 0 && intro >= 0 && outro >= 0 && outro < duration && intro < duration - outro;
    }

    void resetEpisode() {
        introSkipApplied = false;
        outroSkipApplied = false;
    }

    long startPosition(long resume, long duration) {
        // The near-end restart rule is for opening history, never for an output rebind.
        long start = !introSkipApplied && duration > 0 && resume >= duration - 3000 ? 0 : Math.max(0, resume);
        if (!introSkipApplied && duration > 0) {
            introSkipApplied = true;
            if (validMarkers(duration)) start = Math.max(start, introMs);
        }
        return start;
    }

    boolean consumeEnd(long position, long duration, boolean natural) {
        if (state != PlayerLifecycleState.READY || outroSkipApplied) return false;
        if (!natural && (outroMs == 0 || !validMarkers(duration) || position < duration - outroMs)) return false;
        outroSkipApplied = true;
        state = PlayerLifecycleState.COMPLETED;
        return true;
    }

    float effectiveVolume() { return audioDucked ? 0.25f : 1f; }

    void interrupt(boolean temporary) {
        interruptedByAudio = temporary && !userPaused && !terminal();
        if (!temporary) userPaused = true;
    }

    boolean gain() {
        audioDucked = false;
        boolean resume = interruptedByAudio && !userPaused && !terminal();
        interruptedByAudio = false;
        return resume;
    }

    Action key(Key key, boolean playing) {
        return key(key, playing, false);
    }

    Action key(Key key, boolean playing, boolean pendingReconnect) {
        // A live stream waiting to reconnect still has play intent, even without a player.
        boolean toggleToPause = key == Key.TOGGLE && state == PlayerLifecycleState.IDLE
                && pendingReconnect && !userPaused && !interruptedByAudio;
        if (key == Key.PAUSE || toggleToPause) {
            if (terminal()) return Action.NONE;
            boolean alreadyPaused = userPaused;
            userPaused = true;
            interruptedByAudio = false;
            if (playing || state == PlayerLifecycleState.PREPARING) return Action.PAUSE;
            if (pendingReconnect) return Action.PAUSE_PENDING_RECONNECT;
            return state == PlayerLifecycleState.READY && !alreadyPaused ? Action.PAUSE : Action.NONE;
        }
        if (state == PlayerLifecycleState.COMPLETED) return Action.REPLAY;
        if (state == PlayerLifecycleState.ERROR) return Action.RETRY;
        if (!userPaused && !interruptedByAudio && (playing || state == PlayerLifecycleState.PREPARING)) {
            return key == Key.PLAY ? Action.NONE : Action.PAUSE;
        }
        return Action.START;
    }

    static boolean current(int request, int latest, boolean active) {
        return request == latest && active;
    }
}
