package dev.dragonfly.android;

import android.app.Application;
import android.util.Log;

import com.bumptech.glide.Glide;
import com.bumptech.glide.integration.okhttp3.OkHttpUrlLoader;
import com.bumptech.glide.load.model.GlideUrl;

import java.io.InputStream;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;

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
    }
}
