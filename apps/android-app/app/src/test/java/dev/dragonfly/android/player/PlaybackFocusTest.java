package dev.dragonfly.android.player;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import android.media.AudioManager;

import org.junit.Test;

public class PlaybackFocusTest {
    @Test
    public void transientLossDucksAndGainResumesOnlyInterruptedPlayback() {
        final int[] paused = {0};
        final int[] resumed = {0};
        final boolean[] ducked = {false};
        PlaybackFocus focus = new PlaybackFocus(new PlaybackFocus.Host() {
            @Override public void pauseForLoss() { paused[0]++; }
            @Override public void resumeAfterGain() { resumed[0]++; }
            @Override public void duck(boolean enabled) { ducked[0] = enabled; }
        });
        focus.onChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK);
        assertTrue(ducked[0]);
        focus.onChange(AudioManager.AUDIOFOCUS_GAIN);
        assertFalse(ducked[0]);
        assertEquals(0, resumed[0]);
        focus.onChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT);
        assertEquals(1, paused[0]);
        assertTrue(focus.waiting());
        focus.onChange(AudioManager.AUDIOFOCUS_GAIN);
        assertEquals(1, resumed[0]);
        assertFalse(focus.waiting());
    }

    @Test
    public void permanentLossDoesNotResumeAfterGain() {
        final int[] resumed = {0};
        PlaybackFocus focus = new PlaybackFocus(new PlaybackFocus.Host() {
            @Override public void pauseForLoss() {}
            @Override public void resumeAfterGain() { resumed[0]++; }
            @Override public void duck(boolean enabled) {}
        });
        focus.onChange(AudioManager.AUDIOFOCUS_LOSS);
        assertFalse(focus.waiting());
        focus.onChange(AudioManager.AUDIOFOCUS_GAIN);
        assertEquals(0, resumed[0]);
    }

    @Test public void replacementPlayerInheritsDuckUntilGain() {
        PlaybackFocus focus = new PlaybackFocus(new PlaybackFocus.Host() {
            @Override public void pauseForLoss() {}
            @Override public void resumeAfterGain() {}
            @Override public void duck(boolean enabled) {}
        });
        focus.onChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK);
        assertEquals(0.25f, focus.effectiveVolume(), 0f);
        focus.onChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK);
        assertEquals(0.25f, focus.effectiveVolume(), 0f);
        focus.onChange(AudioManager.AUDIOFOCUS_GAIN);
        assertEquals(1f, focus.effectiveVolume(), 0f);
    }
}
