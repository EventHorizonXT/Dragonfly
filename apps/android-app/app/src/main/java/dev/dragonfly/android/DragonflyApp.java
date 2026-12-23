package dev.dragonfly.android;

import android.app.Activity;
import android.os.Build;
import android.os.Bundle;

import androidx.multidex.MultiDexApplication;

import java.lang.ref.WeakReference;

/**
 * Dragonfly Android Application entry point (shared by Phone/Tablet & Universal TV 4.4–15).
 * - Extends MultiDexApplication so Android 4.4 (API 19) Dalvik loads secondary dexes safely.
 * - Zero direct imports of Glide / OkHttp4 / Media3 / AppCompat so API 19 class verification
 *   never fails; delegates modern API 21+ initialization to {@link ModernAppInit}.
 */
public class DragonflyApp extends MultiDexApplication {
    private static volatile DragonflyApp sInstance;
    private static volatile WeakReference<Activity> sCurrentActivity = new WeakReference<>(null);

    public static DragonflyApp get() {
        return sInstance;
    }

    public static Activity getCurrentActivity() {
        return sCurrentActivity != null ? sCurrentActivity.get() : null;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        sInstance = this;
        registerActivityLifecycleCallbacks(new ActivityLifecycleCallbacks() {
            @Override public void onActivityCreated(Activity a, Bundle b) { sCurrentActivity = new WeakReference<>(a); }
            @Override public void onActivityStarted(Activity a) { sCurrentActivity = new WeakReference<>(a); }
            @Override public void onActivityResumed(Activity a) { sCurrentActivity = new WeakReference<>(a); }
            @Override public void onActivityPaused(Activity a) {}
            @Override public void onActivityStopped(Activity a) {}
            @Override public void onActivitySaveInstanceState(Activity a, Bundle out) {}
            @Override public void onActivityDestroyed(Activity a) {
                Activity cur = sCurrentActivity.get();
                if (cur == a) sCurrentActivity = new WeakReference<>(null);
            }
        });
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            ModernAppInit.init(this);
        }
    }
}
