package dev.dragonfly.android;

import android.app.Application;
import android.util.Log;

import dev.dragonfly.android.core.LocalProxyServer;

/**
 * Dragonfly Android Application entry point (shared by Phone & TV flavors).
 * Starts the embedded local HTTP proxy server on port 9978..9999 so dynamic TVBox JAR
 * spiders (`http://127.0.0.1:9978/proxy?...`), media header proxying, and LAN push
 * are immediately available from launch.
 */
public class DragonflyApp extends Application {
    private static final String TAG = "DragonflyApp";
    private static volatile DragonflyApp sInstance;

    public static DragonflyApp get() {
        return sInstance;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        sInstance = this;
        try {
            LocalProxyServer.startIfNeeded(this);
            Log.i(TAG, "LocalProxyServer listening at " + LocalProxyServer.getBaseUrl());
        } catch (Throwable t) {
            Log.e(TAG, "Failed to start LocalProxyServer", t);
        }
    }
}
