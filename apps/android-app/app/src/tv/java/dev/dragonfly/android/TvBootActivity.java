package dev.dragonfly.android;

import android.app.Activity;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;

/**
 * Zero-dependency API-19-safe launcher router for the Universal Android TV APK:
 * - Android 5.0–15 (API 21+): routes to {@code dev.dragonfly.android.ui.MainActivity}
 *   (Media3 ExoPlayer + TVBox JAR DexClassLoader + full FongMi TV UI)
 * - Android 4.4 (API 19–20): routes to {@code dev.dragonfly.tv.legacy.MainActivity}
 *   (pure API-19 TV shell + shared Rust core-ffi with local TLS 1.3 media/image proxy)
 */
public final class TvBootActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Intent target = new Intent();
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            target.setClassName(this, "dev.dragonfly.android.ui.MainActivity");
        } else {
            target.setClassName(this, "dev.dragonfly.tv.legacy.MainActivity");
        }
        target.addFlags(Intent.FLAG_ACTIVITY_NO_ANIMATION);
        startActivity(target);
        finish();
        overridePendingTransition(0, 0);
    }
}
