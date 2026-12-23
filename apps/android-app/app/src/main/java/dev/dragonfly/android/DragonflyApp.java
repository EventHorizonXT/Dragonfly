package dev.dragonfly.android;

import android.app.Activity;
import android.app.Application;
import android.os.Bundle;
import android.util.Log;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;

import com.bumptech.glide.Glide;
import com.bumptech.glide.integration.okhttp3.OkHttpUrlLoader;
import com.bumptech.glide.load.model.GlideUrl;

import java.io.InputStream;
import java.lang.ref.WeakReference;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;

/**
 * Dragonfly Android Application entry point (shared by Phone & TV flavors).
 * 1. Tracks the current foreground Activity for JAR spiders that invoke `Init.getActivity()`
 * 2. Wires Glide's network loader to our relaxed OkHttpClient
 * 3. Starts the embedded local HTTP server on port 9978..9999 (`/proxy`, `/file`, `/media`, `/img`, LAN push)
 */
public class DragonflyApp extends Application {
    private static final String TAG = "DragonflyApp";
    private static volatile DragonflyApp sInstance;
    private static volatile WeakReference<Activity> sCurrentActivity = new WeakReference<>(null);

    public static DragonflyApp get() {
        return sInstance;
    }

    @Nullable
    public static Activity getCurrentActivity() {
        return sCurrentActivity != null ? sCurrentActivity.get() : null;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        sInstance = this;
        registerActivityLifecycleCallbacks(new ActivityLifecycleCallbacks() {
            @Override public void onActivityCreated(@NonNull Activity a, @Nullable Bundle b) { sCurrentActivity = new WeakReference<>(a); }
            @Override public void onActivityStarted(@NonNull Activity a) { sCurrentActivity = new WeakReference<>(a); }
            @Override public void onActivityResumed(@NonNull Activity a) { sCurrentActivity = new WeakReference<>(a); }
            @Override public void onActivityPaused(@NonNull Activity a) {}
            @Override public void onActivityStopped(@NonNull Activity a) {}
            @Override public void onActivitySaveInstanceState(@NonNull Activity a, @NonNull Bundle out) {}
            @Override public void onActivityDestroyed(@NonNull Activity a) {
                Activity cur = sCurrentActivity.get();
                if (cur == a) sCurrentActivity = new WeakReference<>(null);
            }
        });
        try {
            Glide.get(this).getRegistry().replace(
                    GlideUrl.class,
                    InputStream.class,
                    new OkHttpUrlLoader.Factory(HttpClients.get())
            );
            Log.i(TAG, "Wired Glide OkHttpUrlLoader with relaxed HttpClients");
        } catch (Throwable t) {
            Log.w(TAG, "Failed to register Glide OkHttpUrlLoader: " + t.getMessage());
        }
        try {
            LocalProxyServer.startIfNeeded(this);
            Log.i(TAG, "LocalProxyServer listening at " + LocalProxyServer.getBaseUrl());
        } catch (Throwable t) {
            Log.e(TAG, "Failed to start LocalProxyServer", t);
        }
    }
}
