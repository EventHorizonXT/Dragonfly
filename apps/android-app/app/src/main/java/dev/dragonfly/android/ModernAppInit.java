package dev.dragonfly.android;

import android.app.Activity;
import android.app.Application;
import android.os.Bundle;
import android.util.Log;

import com.bumptech.glide.Glide;
import com.bumptech.glide.integration.okhttp3.OkHttpUrlLoader;
import com.bumptech.glide.load.model.GlideUrl;

import java.io.InputStream;
import java.util.HashSet;
import java.util.Set;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.player.ActivePlaybackSession;

/**
 * Isolated Android 5.0+ (API 21+) Application initialization helper.
 * Kept in a separate class so Android 4.4 (API 19) Dalvik NEVER loads or verifies
 * Glide, OkHttp4, or NanoHTTPD classes when booting the Universal TV APK.
 */
final class ModernAppInit {
    private static final String TAG = "ModernAppInit";

    private ModernAppInit() {
    }

    static void init(Application app) {
        try {
            Glide.get(app).getRegistry().replace(
                    GlideUrl.class,
                    InputStream.class,
                    new OkHttpUrlLoader.Factory(HttpClients.get())
            );
            Log.i(TAG, "Wired Glide OkHttpUrlLoader with relaxed HttpClients");
        } catch (Throwable t) {
            Log.w(TAG, "Failed to register Glide OkHttpUrlLoader: " + t.getMessage());
        }
        try {
            LocalProxyServer.startIfNeeded(app);
            Log.i(TAG, "LocalProxyServer listening at " + LocalProxyServer.getBaseUrl());
        } catch (Throwable t) {
            Log.e(TAG, "Failed to start LocalProxyServer", t);
        }

        // Track active foreground (started) Activities so pressing Home or locking the screen
        // mid-handoff immediately stops/releases any pending ActivePlaybackSession (0ms leak!).
        final Set<Integer> startedActivities = new HashSet<>();
        app.registerActivityLifecycleCallbacks(new Application.ActivityLifecycleCallbacks() {
            @Override public void onActivityCreated(Activity a, Bundle b) {}

            @Override
            public void onActivityStarted(Activity a) {
                startedActivities.add(System.identityHashCode(a));
            }

            @Override public void onActivityResumed(Activity a) {}
            @Override public void onActivityPaused(Activity a) {}

            @Override
            public void onActivityStopped(Activity a) {
                startedActivities.remove(System.identityHashCode(a));
                if (startedActivities.isEmpty() && !a.isChangingConfigurations()) {
                    ActivePlaybackSession.get().onAppEnteredBackground();
                }
            }

            @Override public void onActivitySaveInstanceState(Activity a, Bundle out) {}

            @Override
            public void onActivityDestroyed(Activity a) {
                startedActivities.remove(System.identityHashCode(a));
            }
        });
    }
}
