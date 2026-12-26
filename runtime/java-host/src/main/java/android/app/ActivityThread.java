package android.app;

import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.Map;

import dev.dragonfly.javahost.HostRuntimeState;

/**
 * Minimal `android.app.ActivityThread` shim matching Android's standard reflective contract
 * used by TVBox/FongMi spiders (`Init.getActivity()`, `currentActivityThread().mActivities`,
 * `currentApplication()`, `currentPackageName()`).
 */
public final class ActivityThread {
    public static final class ActivityClientRecord {
        public final Activity activity;
        public boolean paused = false;
        public boolean stopped = false;

        public ActivityClientRecord(Activity activity) {
            this.activity = activity;
        }
    }

    private static final ActivityThread INSTANCE = new ActivityThread();

    private final Map<Object, Object> mActivities = new LinkedHashMap<>();

    private ActivityThread() {
        mActivities.put("dragonfly-main", new ActivityClientRecord(HostRuntimeState.getActivity()));
    }

    public static ActivityThread currentActivityThread() {
        return INSTANCE;
    }

    public static Application currentApplication() {
        return HostRuntimeState.getApplication();
    }

    public static String currentPackageName() {
        Application app = HostRuntimeState.getApplication();
        return app != null ? app.getPackageName() : "dev.dragonfly.app";
    }

    public static String currentProcessName() {
        return currentPackageName();
    }

    public Application getApplication() {
        return HostRuntimeState.getApplication();
    }

    public Map<Object, Object> getActivities() {
        return Collections.unmodifiableMap(mActivities);
    }
}
