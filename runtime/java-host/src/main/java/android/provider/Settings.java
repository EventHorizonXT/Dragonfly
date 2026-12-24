package android.provider;

import android.content.ContentResolver;

import dev.dragonfly.javahost.HostRuntimeState;

public class Settings {
    public static class Secure {
        public static final String ANDROID_ID = "android_id";

        public static String getString(ContentResolver resolver, String name) {
            if (ANDROID_ID.equals(name)) {
                return HostRuntimeState.getStableAndroidId();
            }
            return "";
        }
    }

    public static class System {
        public static String getString(ContentResolver resolver, String name) {
            return Secure.getString(resolver, name);
        }
    }
}
