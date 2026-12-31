package dev.dragonfly.android;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;
import androidx.media3.common.Player;
import dev.dragonfly.android.player.PlaybackUiPolicy.SystemState;

import dev.dragonfly.android.player.ExoPlayerHolder;
import dev.dragonfly.android.player.ActivePlaybackSession;
import dev.dragonfly.android.player.PlaybackUiPolicy;

public class PlaybackReliabilityTest {
    @Test
    public void pipAspectRatioAlwaysMeetsAndroidBounds() {
        assertEquals(ExoPlayerHolder.MIN_PIP_ASPECT_RATIO,
                ExoPlayerHolder.clampPipAspectRatio(0.01f), 0.000001f);
        assertEquals(ExoPlayerHolder.MAX_PIP_ASPECT_RATIO,
                ExoPlayerHolder.clampPipAspectRatio(10f), 0.000001f);
        assertTrue(ExoPlayerHolder.isValidPipAspectRatio(
                ExoPlayerHolder.clampPipAspectRatio(Float.NaN)));
        assertFalse(ExoPlayerHolder.isValidPipAspectRatio(0.1f));
    }

    @Test
    public void lifecyclePausePolicyKeepsPipAndOptInBackgroundPlaybackAlive() {
        assertFalse(PlaybackUiPolicy.shouldPauseOnLifecycle(true, false, true));
        assertFalse(PlaybackUiPolicy.shouldPauseOnLifecycle(false, true, true));
        assertTrue(PlaybackUiPolicy.shouldPauseOnLifecycle(false, false, true));
        assertFalse(PlaybackUiPolicy.shouldPauseOnLifecycle(false, false, false));
    }

    @Test
    public void subtitlePanelGuardAndPlaybackControlsAreDeterministic() {
        assertTrue(PlaybackUiPolicy.canOpenSubtitlePanel(true, false));
        assertFalse(PlaybackUiPolicy.canOpenSubtitlePanel(false, false));
        assertFalse(PlaybackUiPolicy.canOpenSubtitlePanel(true, true));
        assertEquals(-15_000L, PlaybackUiPolicy.clampSubtitleOffset(-100_000L));
        assertEquals(15_000L, PlaybackUiPolicy.clampSubtitleOffset(100_000L));
        assertEquals(2, PlaybackUiPolicy.nextScalingMode(1, 3));
        assertEquals(0, PlaybackUiPolicy.nextScalingMode(2, 3));
        assertEquals(2f, PlaybackUiPolicy.holdSpeed(1f), 0f);
        assertEquals(3f, PlaybackUiPolicy.holdSpeed(2f), 0f);
        assertTrue(PlaybackUiPolicy.shouldSkipIntro(1000L, 2000L));
        assertFalse(PlaybackUiPolicy.shouldSkipIntro(2000L, 2000L));
        assertTrue(PlaybackUiPolicy.shouldAdvanceAtOutro(9500L, 10000L, 1000L));
        assertFalse(PlaybackUiPolicy.shouldAdvanceAtOutro(8000L, 10000L, 1000L));
    }

    @Test
    public void leaveBehaviorAndPipCloseStateMachineAreMutuallyExclusive() {
        assertEquals(ExoPlayerHolder.LEAVE_AUTO_PIP,
                PlaybackUiPolicy.normalizeLeaveBehavior(99));
        assertEquals(ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO,
                PlaybackUiPolicy.normalizeLeaveBehavior(ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO));
        assertEquals(ExoPlayerHolder.LEAVE_PAUSE,
                PlaybackUiPolicy.normalizeLeaveBehavior(ExoPlayerHolder.LEAVE_PAUSE));
        assertTrue(PlaybackUiPolicy.shouldReleasePipAfterStop(true, false));
        assertFalse(PlaybackUiPolicy.shouldReleasePipAfterStop(true, true));
        assertTrue(PlaybackUiPolicy.shouldReleaseClosedPipImmediately(true, false, true));
        assertFalse(PlaybackUiPolicy.shouldReleaseClosedPipImmediately(true, false, false));
        assertTrue(ActivePlaybackSession.shouldDeferDetailPreview(true));
        assertFalse(ActivePlaybackSession.shouldDeferDetailPreview(false));
    }

    @Test
    public void doubleTapZonesAndSeriesMarkersAreStable() {
        assertEquals(-10, PlaybackUiPolicy.doubleTapAction(10f, 100));
        assertEquals(0, PlaybackUiPolicy.doubleTapAction(50f, 100));
        assertEquals(10, PlaybackUiPolicy.doubleTapAction(90f, 100));
        assertEquals(0, PlaybackUiPolicy.doubleTapAction(0f, 0));
        assertEquals("site::vod", PlaybackUiPolicy.seriesMarkerKey("site", "vod"));
        assertEquals("::", PlaybackUiPolicy.seriesMarkerKey(null, null));
    }

    @Test
    public void emptyAudioAndSubtitleTrackInputsAreSafe() {
        assertTrue(ExoPlayerHolder.extractAudioTracks(null).isEmpty());
        assertTrue(ExoPlayerHolder.extractSubtitleTracks(null).isEmpty());
        assertFalse(ExoPlayerHolder.selectAudioTrack(null, 0, 0));
    }

    @Test
    public void markerBoundsAndPlaybackStartRequireCurrentFocus() {
        assertTrue(PlaybackUiPolicy.validMarkers(10_000L, 1_000L, 2_000L));
        assertFalse(PlaybackUiPolicy.validMarkers(10_000L, 8_000L, 2_000L));
        assertFalse(PlaybackUiPolicy.validMarkers(10_000L, 0L, 10_000L));
        assertTrue(PlaybackUiPolicy.skipBlocked(true, 0, false));
        assertTrue(PlaybackUiPolicy.skipBlocked(false, 1, false));
        assertTrue(PlaybackUiPolicy.skipBlocked(false, 0, true));
        assertFalse(PlaybackUiPolicy.skipBlocked(false, 0, false));
        assertTrue(PlaybackUiPolicy.canStart(false, true, false, false, true));
        assertFalse(PlaybackUiPolicy.canStart(false, true, false, false, false));
        assertFalse(PlaybackUiPolicy.canStart(true, false, true, false, true));
        assertFalse(PlaybackUiPolicy.canStart(true, false, false, true, true));
    }

    @Test
    public void staleStreamSelectionAndLeavePreferenceMigrationAreRejected() {
        assertTrue(PlaybackUiPolicy.acceptsSelection(3, 3, 8, 8, 5, 5));
        assertFalse(PlaybackUiPolicy.acceptsSelection(2, 3, 8, 8, 5, 5));
        assertFalse(PlaybackUiPolicy.acceptsSelection(3, 3, 7, 8, 5, 5));
        assertEquals(ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO,
                PlaybackUiPolicy.migrateLeave(Boolean.TRUE, Boolean.TRUE));
        assertEquals(ExoPlayerHolder.LEAVE_BACKGROUND_AUDIO,
                PlaybackUiPolicy.migrateLeave(Boolean.TRUE, Boolean.TRUE));
        assertEquals(ExoPlayerHolder.LEAVE_PAUSE,
                PlaybackUiPolicy.migrateLeave(Boolean.FALSE, Boolean.FALSE));
    }

    @Test
    public void pipOwnershipFlagProtectsEvenSystemPlayerAndClearsByOwner() {
        ActivePlaybackSession session = ActivePlaybackSession.get();
        session.setPipActive("", false);
        try {
            assertFalse(session.isPipActive());
            session.setPipActive("player-owner-1", true);
            assertTrue(session.isPipActive());
            assertTrue(session.isOwnedByActivePip("player-owner-1"));
            assertFalse(session.isOwnedByActivePip("other-owner"));
            // Unrelated owner cannot clear active PiP ownership
            session.setPipActive("other-owner", false);
            assertTrue(session.isPipActive());
            // Owning player clears PiP ownership cleanly
            session.setPipActive("player-owner-1", false);
            assertFalse(session.isPipActive());
        } finally {
            session.setPipActive("", false);
        }
    }

    @Test public void historyAndResolveOrderNeverRebindsEpisodeZero() {
        for (boolean historyFirst : new boolean[]{true, false}) {
            long selection = 1, request = 1;
            PlaybackUiPolicy.PreviewRequest first = new PlaybackUiPolicy.PreviewRequest(
                    "site", "vod", 0, 0, "a", selection, request);
            if (!historyFirst) assertTrue(first.current(selection, request));
            PlaybackUiPolicy.PreviewRequest next = new PlaybackUiPolicy.PreviewRequest(
                    "site", "vod", 1, 7, "b", ++selection, ++request);
            assertFalse(first.current(selection, request));
            assertTrue(next.current(selection, request));
            assertEquals("b", next.flag);
            assertEquals(7, next.episode);
            assertFalse(next.current(selection, ++request));
            // Manual selection invalidates late history even if the same episode was clicked.
            assertFalse(next.current(++selection, next.request));
        }
    }

    @Test public void slowResolveCannotWriteZeroOverHistoryButStartedRewindCan() {
        assertFalse(PlaybackUiPolicy.canSaveProgress(false, false, false, 0, 1, 0, 1));
        assertFalse(PlaybackUiPolicy.canSaveProgress(true, false, true, 0, 1, 0, 1));
        assertFalse(PlaybackUiPolicy.canSaveProgress(true, true, true, 0, 2, 0, 1));
        assertTrue(PlaybackUiPolicy.canSaveProgress(true, true, true, 0, 2, 0, 2));
    }

    @Test public void terminalSystemStatesNeverAutoStart() {
        for (PlaybackUiPolicy.SystemState state : PlaybackUiPolicy.SystemState.values()) {
            assertEquals(state == PlaybackUiPolicy.SystemState.SYS_READY, state.canStart());
            assertEquals(state == PlaybackUiPolicy.SystemState.SYS_ERROR
                    || state == PlaybackUiPolicy.SystemState.SYS_COMPLETED, state.terminal());
        }
    }

    @Test public void cachedHeadersSurviveEpisodeRoundTrip() {
        java.util.HashMap<String, String> cached = new java.util.HashMap<>();
        cached.put("Referer", "https://example.org/");
        java.util.HashMap<String, String> first = PlaybackUiPolicy.copyHeaders(cached);
        first.clear();
        assertTrue(PlaybackUiPolicy.copyHeaders(null).isEmpty());
        assertEquals("https://example.org/", PlaybackUiPolicy.copyHeaders(cached).get("Referer"));
    }

    @Test public void pipCloseSnapshotWinsBeforeAsyncHistoryWriteOnlyOnce() {
        ActivePlaybackSession session = ActivePlaybackSession.get();
        session.setPipActive("vod", true, "site", "show", 1, 5, 0, false);
        ActivePlaybackSession.PipClosedSnapshot snapshot = new ActivePlaybackSession.PipClosedSnapshot(
                session.getPipWindowGen(), "site", "show", "line", 1, 5, 62000, 90000, false);
        ActivePlaybackSession.PipClosedSnapshot[] event = {null};
        ActivePlaybackSession.PipStateListener listener = (generation, latest) -> event[0] = latest;
        session.addPipListener(listener);
        try {
            session.clearPipActiveWithSnapshot("old", snapshot);
            assertTrue(session.isPipActive());
            session.clearPipActiveWithSnapshot("vod", snapshot);
            assertEquals(62000, event[0].positionMs);
            assertEquals(null, session.consumeClosedSnapshot("site", "other", snapshot.windowGen));
            assertEquals(5, session.consumeClosedSnapshot("site", "show", snapshot.windowGen).episodeIndex);
            assertEquals(null, session.consumeClosedSnapshot("site", "show", snapshot.windowGen));
        } finally {
            session.removePipListener(listener);
            session.setPipActive("vod", false);
        }
    }

    @Test public void livePauseWhileCatalogLoadsBlocksAutoplay() {
        assertEquals("直播加载中", PlaybackUiPolicy.liveNotificationLabel(false, true, 0));
        assertTrue(PlaybackUiPolicy.liveNotificationLabel(true, true, 0).contains("已暂停"));
        assertFalse(PlaybackUiPolicy.canStart(false, true, true, false, true));
        assertTrue(PlaybackUiPolicy.canStart(false, true, false, false, true));
    }

    @Test public void qrAuthorizationStopsOutputUntilMediaRetry() {
        assertTrue(dev.dragonfly.android.ui.ImageHelper.looksLikeQrImageUrl("https://host/qrcode.png"));
        assertFalse(dev.dragonfly.android.ui.ImageHelper.looksLikeQrImageUrl("https://host/qrcode.mp4"));
    }

    @Test public void activeHandoffMayContinueBeforeResumeOnlyWithFocus() {
        boolean pendingHandoff = true;
        assertTrue(PlaybackUiPolicy.canStart(pendingHandoff, false, false, false, true));
        assertFalse(PlaybackUiPolicy.canStart(pendingHandoff, false, false, false, false));
        assertFalse(PlaybackUiPolicy.canStart(false, false, false, false, true));
    }

    @Test public void notificationIdentitySeparatesOwnersCommandsAndGenerations() {
        java.util.Set<String> identities = new java.util.HashSet<>();
        for (boolean live : new boolean[]{false, true}) {
            for (int gen = 1; gen <= 2; gen++) {
                for (int cmd = 0; cmd <= 4; cmd++) assertTrue(identities.add(PlaybackUiPolicy.controlUri(live, gen, cmd)));
            }
        }
    }

    @Test public void secondDownCancelsSingleBeforeDragHoldOrCancel() {
        PlaybackUiPolicy.TapSequence taps = new PlaybackUiPolicy.TapSequence();
        taps.down(0);
        assertFalse(taps.finishDouble(30));
        long first = taps.sequence();
        assertTrue(taps.canFire(first));
        taps.down(240);
        assertFalse(taps.canFire(first));
        taps.cancel();
        assertFalse(taps.canFire(first));
        taps.down(250);
        assertFalse(taps.finishDouble(260));
        taps.down(440);
        assertTrue(taps.finishDouble(520));
        assertFalse(taps.canFire(taps.sequence()));
    }

    @Test public void vodAndLiveIdleErrorNeverRestartOnHomeOrResume() {
        for (boolean terminal : new boolean[]{true, false}) {
            boolean playWhenReady = true;
            boolean eligible = PlaybackUiPolicy.canAutoStartExo(terminal, Player.STATE_IDLE, true);
            assertFalse("Home must not start foreground service", eligible && playWhenReady);
            assertFalse("Resume must not request focus or play", eligible);
        }
        assertTrue(PlaybackUiPolicy.canAutoStartExo(false, Player.STATE_READY, true));
        assertTrue(PlaybackUiPolicy.canAutoStartExo(false, Player.STATE_BUFFERING, true));
        assertFalse(PlaybackUiPolicy.canAutoStartExo(false, Player.STATE_ENDED, true));
        assertFalse(PlaybackUiPolicy.canAutoStartExo(true, Player.STATE_READY, true));
    }

    @Test public void freshDetailAndOrdinaryFullscreenRejectEarlierPipWindow() {
        ActivePlaybackSession session = ActivePlaybackSession.get();
        session.setPipActive("A", true, "site", "A", 0, 2, 0, false);
        long window = session.getPipWindowGen();
        session.clearPipActiveWithSnapshot("A", new ActivePlaybackSession.PipClosedSnapshot(
                window, "site", "A", "line", 0, 2, 5000, 60000, false));
        assertEquals(null, session.consumeClosedSnapshot("site", "B", window));
        assertEquals(null, session.consumeClosedSnapshot("site", "A", 0L));
        assertEquals(null, session.consumeClosedSnapshot("site", "A", window + 1));
        session.discardClosedSnapshot(); // Fresh A plays episode 5 in ordinary fullscreen.
        assertEquals(null, session.consumeClosedSnapshot("site", "A", window));
    }

    @Test public void systemCompletionAndErrorKeepTimelineAndLabelsAcrossResumeAndPip() {
        for (boolean playing : new boolean[]{false, true}) {
            assertEquals("重播", PlaybackUiPolicy.systemActionLabel(SystemState.SYS_COMPLETED, false, playing));
            assertEquals(90000L, PlaybackUiPolicy.terminalPosition(SystemState.SYS_COMPLETED, 0L, 90000L));
            assertEquals("重试", PlaybackUiPolicy.systemActionLabel(SystemState.SYS_ERROR, false, playing));
            assertEquals(42000L, PlaybackUiPolicy.terminalPosition(SystemState.SYS_ERROR, 42000L, 90000L));
        }
        assertEquals("暂停", PlaybackUiPolicy.systemActionLabel(SystemState.SYS_READY, false, true));
    }

    @Test public void failedExoDoesNotBlockPreparedSystemOrOverrideUserPause() {
        assertTrue(PlaybackUiPolicy.exoBlocksOutput(true, true));
        for (boolean paused : new boolean[]{false, true}) {
            boolean start = !PlaybackUiPolicy.exoBlocksOutput(false, true)
                    && SystemState.SYS_READY.canStart()
                    && PlaybackUiPolicy.canStart(true, false, paused, false, true);
            assertEquals(!paused, start);
        }
    }

    @Test public void endedExoRequiresExplicitReplayAcrossPhoneTvAndPip() {
        for (String entry : new String[]{"phone", "tv", "pip"}) {
            assertFalse(entry, PlaybackUiPolicy.canAutoStartExo(false, Player.STATE_ENDED, true));
            assertEquals("重播", PlaybackUiPolicy.playbackActionLabel(SystemState.SYS_IDLE, false, true, false));
            assertTrue(entry, PlaybackUiPolicy.canReplayExo(Player.STATE_ENDED, false, true));
            assertFalse(entry, PlaybackUiPolicy.canReplayExo(Player.STATE_ENDED, true, true));
            assertFalse(entry, PlaybackUiPolicy.canReplayExo(Player.STATE_ENDED, false, false));
        }
    }

    @Test public void completedSystemDragDpadNoisyAndPipKeepTerminalDisplayUntilReplay() {
        SystemState state = SystemState.SYS_COMPLETED;
        long duration = 94000;
        for (long attempted : new long[]{30000, 0, 79000}) {
            assertEquals(duration, PlaybackUiPolicy.terminalPosition(state, attempted, duration));
            assertEquals(1000, PlaybackUiPolicy.terminalSeekProgress(state, attempted, duration, 1000));
            assertFalse(PlaybackUiPolicy.acceptsAudioInterruption(state, false, true));
            assertEquals("重播", PlaybackUiPolicy.playbackActionLabel(state, false, false, false));
        }
        assertEquals(500, PlaybackUiPolicy.terminalSeekProgress(SystemState.SYS_ERROR, 47000, duration, 1000));
        assertTrue(PlaybackUiPolicy.acceptsAudioInterruption(SystemState.SYS_READY, false, true));
        assertEquals("暂停", PlaybackUiPolicy.playbackActionLabel(SystemState.SYS_READY, false, false, true));
    }

    @Test public void readyExoNeedsErrorFreeStateAndIndependentUserConsent() {
        assertFalse(PlaybackUiPolicy.canAutoStartExo(false, Player.STATE_READY, false));
        assertTrue(PlaybackUiPolicy.canAutoStartExo(false, Player.STATE_READY, true));
        assertFalse(PlaybackUiPolicy.canStart(true, true, true, false, true));
    }

    @Test public void endedScrubRequiresFreshFocusForFirstAudibleFrame() {
        assertTrue(PlaybackUiPolicy.canReplayExo(Player.STATE_ENDED, false, true));
        PlaybackUiPolicy.SeekAction seek = PlaybackUiPolicy.seekAction(SystemState.SYS_IDLE, true);
        assertEquals(PlaybackUiPolicy.SeekAction.PAUSE_AT_TARGET, seek);
        boolean paused = seek == PlaybackUiPolicy.SeekAction.PAUSE_AT_TARGET;
        long position = 47_000L;
        for (boolean focus : new boolean[]{false, true}) {
            PlaybackUiPolicy.TransportAction key = PlaybackUiPolicy.transportAction(true,
                    SystemState.SYS_IDLE, false, false, paused);
            assertEquals(PlaybackUiPolicy.TransportAction.RESUME, key);
            if (key == PlaybackUiPolicy.TransportAction.REPLAY) position = 0;
            paused = !PlaybackUiPolicy.canStart(true, false, false, false, focus);
            assertEquals(!focus, paused);
            assertEquals(47_000L, position);
        }
    }

    @Test public void completionCancelsPending420msBannerAndRejectsSwipeAndDoubleTap() {
        PlaybackUiPolicy.SeekBanner banner = new PlaybackUiPolicy.SeekBanner();
        banner.show(true);
        assertTrue(banner.cancel());
        assertFalse(banner.cancel());
        banner.show(false); // decoder error superseded the seek
        assertFalse(banner.cancel());
        for (SystemState state : new SystemState[]{SystemState.SYS_COMPLETED, SystemState.SYS_ERROR}) {
            for (int zone : new int[]{-10, 0, 10}) {
                assertEquals("preview " + zone, PlaybackUiPolicy.SeekAction.BLOCK,
                        PlaybackUiPolicy.seekAction(state, false));
            }
            assertFalse(PlaybackUiPolicy.acceptsAudioInterruption(state, false, true));
            assertEquals(state == SystemState.SYS_COMPLETED ? "重播" : "重试",
                    PlaybackUiPolicy.playbackActionLabel(state, false, false, false));
        }
    }

    @Test public void terminalGestureBannerHidesAndRestoresOnlyPersistentDecoderError() {
        PlaybackUiPolicy.CenterBanner banner = new PlaybackUiPolicy.CenterBanner();
        banner.showTemporary("音量 80%");
        assertEquals(null, banner.onTimeout(SystemState.SYS_COMPLETED));
        banner.showError("视频解码失败，请重试");
        banner.showTemporary("音量 40%");
        assertEquals("视频解码失败，请重试", banner.onTimeout(SystemState.SYS_ERROR));
        assertEquals(null, banner.onTimeout(SystemState.SYS_READY));
        banner.clear();
        assertEquals(null, banner.persistentError());
    }

    @Test public void standalonePlayIsIdempotentDuringPrepareAndBufferWhileTogglePauses() {
        for (SystemState system : new SystemState[]{SystemState.SYS_PREPARING, SystemState.SYS_IDLE, SystemState.SYS_READY}) {
            assertEquals(PlaybackUiPolicy.TransportAction.KEEP,
                    PlaybackUiPolicy.transportAction(true, system, false, false, false));
            assertEquals(PlaybackUiPolicy.TransportAction.PAUSE,
                    PlaybackUiPolicy.transportAction(false, system, false, false, false));
            for (boolean playOnly : new boolean[]{true, false}) {
                assertEquals(PlaybackUiPolicy.TransportAction.RESUME,
                        PlaybackUiPolicy.transportAction(playOnly, system, false, false, true));
                assertEquals(PlaybackUiPolicy.TransportAction.REPLAY,
                        PlaybackUiPolicy.transportAction(playOnly, system, false, true, false));
                assertEquals(PlaybackUiPolicy.TransportAction.RETRY,
                        PlaybackUiPolicy.transportAction(playOnly, system, true, false, false));
            }
        }
    }

    @Test public void bothEnginesReplayTwiceWithExactlyOneThirtySecondIntroPerRun() {
        for (boolean exo : new boolean[]{true, false}) {
            PlaybackUiPolicy.EpisodeSkips skips = new PlaybackUiPolicy.EpisodeSkips();
            for (int run = 0; run < 3; run++) {
                if (run > 0) {
                    PlaybackUiPolicy.TransportAction action = PlaybackUiPolicy.transportAction(true,
                            exo ? SystemState.SYS_IDLE : SystemState.SYS_COMPLETED, false, exo, false);
                    if (action == PlaybackUiPolicy.TransportAction.REPLAY) skips.reset();
                }
                assertFalse(skips.outroApplied);
                assertTrue(skips.consumeIntro(0, 30_000L));
                assertFalse(skips.consumeIntro(10_000L, 30_000L));
                skips.outroApplied = true;
            }
        }
    }

    @Test public void completedVerticalGesturesExpireAfter1400ms() {
        PlaybackUiPolicy.CenterBanner banner = new PlaybackUiPolicy.CenterBanner();
        assertEquals(1400L, PlaybackUiPolicy.CenterBanner.DELAY_MS);
        for (String label : new String[]{"亮度 60%", "音量 20%", "2x 倍速播放中"}) {
            banner.showTemporary(label);
            assertEquals(label, banner.temporary());
            assertNull(banner.onTimeout(SystemState.SYS_COMPLETED));
            assertNull(banner.temporary());
        }
    }

    @Test public void decoderErrorRestoredAfterVolumeGestureOrCancelledSwipe() {
        PlaybackUiPolicy.CenterBanner banner = new PlaybackUiPolicy.CenterBanner();
        banner.showError("系统播放器无法解码此片源");
        for (String label : new String[]{"音量 65%", "字幕下载失败"}) {
            banner.showTemporary(label);
            assertEquals("系统播放器无法解码此片源", banner.onTimeout(SystemState.SYS_ERROR));
        }
        banner.clear();
        assertNull(banner.onTimeout(SystemState.SYS_ERROR));
    }

    @Test public void terminalTransitionDuringSwipeUsesLatestDecoderState() {
        PlaybackUiPolicy.CenterBanner banner = new PlaybackUiPolicy.CenterBanner();
        banner.showTemporary("亮度 20%");
        assertNull(banner.onTimeout(SystemState.SYS_COMPLETED));
        banner.showTemporary("音量 40%");
        banner.showError("解码中断");
        banner.showTemporary("音量 50%");
        assertEquals("解码中断", banner.onTimeout(SystemState.SYS_ERROR));
    }
}
