package dev.dragonfly.android.player;

import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.os.Build;

/** Main-thread focus lease. Each request captures a generation so an abandoned gain cannot resume playback. */
public final class PlaybackFocus {
    public interface Host {
        void pauseForLoss();
        void resumeAfterGain();
        void duck(boolean enabled);
    }

    private final Host host;
    private AudioManager manager;
    private AudioManager.OnAudioFocusChangeListener listener;
    private AudioFocusRequest request;
    private int generation;
    private boolean held, transientLoss, ducked;

    public PlaybackFocus(Host host) { this.host = host; }

    public boolean acquire(AudioManager audio) {
        if (held) return true;
        if (audio == null || transientLoss) return false;
        manager = audio;
        int current = ++generation;
        listener = change -> {
            if (generation == current) onChange(change);
        };
        try {
            int result;
            if (Build.VERSION.SDK_INT >= 26) {
                request = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                        .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
                                .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build())
                        .setOnAudioFocusChangeListener(listener).build();
                result = audio.requestAudioFocus(request);
            } else {
                result = audio.requestAudioFocus(listener, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN);
            }
            held = result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
        } catch (RuntimeException denied) {
            held = false;
        }
        if (!held) abandon();
        return held;
    }

    void onChange(int change) {
        if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
            if (!ducked) {
                ducked = true;
                host.duck(true);
            }
        } else if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT || change == AudioManager.AUDIOFOCUS_LOSS) {
            held = false;
            transientLoss = change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT;
            host.pauseForLoss();
            if (!transientLoss) abandon();
        } else if (change == AudioManager.AUDIOFOCUS_GAIN) {
            boolean resume = transientLoss;
            held = true;
            transientLoss = false;
            if (ducked) {
                ducked = false;
                host.duck(false);
            }
            if (resume) host.resumeAfterGain();
        }
    }

    public float effectiveVolume() { return ducked ? 0.25f : 1f; }

    public boolean waiting() { return transientLoss; }

    public void abandon() {
        ++generation;
        held = transientLoss = false;
        if (ducked) {
            ducked = false;
            host.duck(false);
        }
        if (manager != null && listener != null) {
            try {
                if (Build.VERSION.SDK_INT >= 26 && request != null) manager.abandonAudioFocusRequest(request);
                else manager.abandonAudioFocus(listener);
            } catch (RuntimeException ignored) {
            }
        }
        listener = null;
        request = null;
    }
}
