package dev.dragonfly.android;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotEquals;
import static org.junit.Assert.assertTrue;

import androidx.media3.common.Player;

import org.junit.Test;

import dev.dragonfly.android.player.ActivePlaybackSession;
import dev.dragonfly.android.player.ExoPlayerHolder;

public class ActivePlaybackSessionTest {

    @Test
    public void claimForPlayerRequiresExplicitHandoffToPlayerAndHealthyState() {
        // Valid Detail -> Player handoff while READY
        assertTrue(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_TO_PLAYER,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO));

        // Auto decoder stays compatible if stream already auto-fell-back to FFmpeg
        assertTrue(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_TO_PLAYER,
                Player.STATE_BUFFERING,
                false,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_FFMPEG_PREFER,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO));

        // Double-tap / already claimed (HANDOFF_NONE): MUST reject hijacking!
        assertFalse(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_NONE,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO));

        // Wrong direction (HANDOFF_TO_DETAIL): MUST reject!
        assertFalse(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_TO_DETAIL,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO));

        // IDLE state or player error: MUST reject!
        assertFalse(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_TO_PLAYER,
                Player.STATE_IDLE,
                false,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO));
        assertFalse(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_TO_PLAYER,
                Player.STATE_READY,
                true,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO));

        // Different episode: MUST reject!
        assertFalse(ActivePlaybackSession.canClaimPlayerTransition(
                ActivePlaybackSession.HANDOFF_TO_PLAYER,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1", 0, 2, ExoPlayerHolder.DECODER_AUTO,
                "site1", "vod1", 0, 3, ExoPlayerHolder.DECODER_AUTO));
    }

    @Test
    public void claimForDetailNeverHijacksActivePipPlayer() {
        // Active PiP PlayerActivity has HANDOFF_NONE: DetailActivity.onResume MUST NOT hijack it!
        assertFalse(ActivePlaybackSession.canClaimDetailTransition(
                ActivePlaybackSession.HANDOFF_NONE,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1",
                "site1", "vod1"));

        // Explicit return handoff (HANDOFF_TO_DETAIL): succeeds for matching movie
        assertTrue(ActivePlaybackSession.canClaimDetailTransition(
                ActivePlaybackSession.HANDOFF_TO_DETAIL,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1",
                "site1", "vod1"));

        // Rejects STATE_IDLE and mismatched movie
        assertFalse(ActivePlaybackSession.canClaimDetailTransition(
                ActivePlaybackSession.HANDOFF_TO_DETAIL,
                Player.STATE_IDLE,
                false,
                true,
                "site1", "vod1",
                "site1", "vod1"));
        assertFalse(ActivePlaybackSession.canClaimDetailTransition(
                ActivePlaybackSession.HANDOFF_TO_DETAIL,
                Player.STATE_READY,
                false,
                true,
                "site1", "vod1",
                "site1", "vod2"));
    }

    @Test
    public void externalSubtitleSentinelsAreDistinct() {
        assertNotEquals(ActivePlaybackSession.EXT_SUB_AUTO, ActivePlaybackSession.EXT_SUB_EMBEDDED);
        assertTrue(ActivePlaybackSession.EXT_SUB_AUTO < 0);
        assertTrue(ActivePlaybackSession.EXT_SUB_EMBEDDED < 0);
    }
}
