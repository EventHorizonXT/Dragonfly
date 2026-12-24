package android.os;

import java.io.File;

import dev.dragonfly.javahost.HostRuntimeState;

public class Environment {
    public static final String MEDIA_MOUNTED = "mounted";
    public static final String DIRECTORY_DOWNLOADS = "Download";
    public static final String DIRECTORY_DOCUMENTS = "Documents";

    public static File getExternalStorageDirectory() {
        return HostRuntimeState.getVirtualStorageDir();
    }

    public static File getExternalStoragePublicDirectory(String type) {
        File dir = new File(getExternalStorageDirectory(), type != null ? type : "Download");
        dir.mkdirs();
        return dir;
    }

    public static String getExternalStorageState() {
        return MEDIA_MOUNTED;
    }

    public static boolean isExternalStorageManager() {
        return true;
    }
}
