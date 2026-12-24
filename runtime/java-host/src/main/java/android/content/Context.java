package android.content;

import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.res.AssetManager;
import android.content.res.Resources;
import android.os.Looper;

import java.io.File;

/** Lightweight Android Context shim for cross-platform TVBox/CatVod JAR execution. */
public abstract class Context {
    public static final int MODE_PRIVATE = 0;
    public static final int MODE_MULTI_PROCESS = 4;
    public static final String CLIPBOARD_SERVICE = "clipboard";
    public static final String CONNECTIVITY_SERVICE = "connectivity";
    public static final String WIFI_SERVICE = "wifi";
    public static final String ACTIVITY_SERVICE = "activity";
    public static final String WINDOW_SERVICE = "window";
    public static final String INPUT_METHOD_SERVICE = "input_method";
    public static final String LAYOUT_INFLATER_SERVICE = "layout_inflater";
    public static final String AUDIO_SERVICE = "audio";
    public static final String TELEPHONY_SERVICE = "phone";

    public abstract Context getApplicationContext();
    public abstract String getPackageName();
    public abstract File getFilesDir();
    public abstract File getCacheDir();
    public abstract File getExternalFilesDir(String type);
    public abstract File getExternalCacheDir();
    public abstract SharedPreferences getSharedPreferences(String name, int mode);
    public abstract ContentResolver getContentResolver();
    public abstract PackageManager getPackageManager();
    public abstract ApplicationInfo getApplicationInfo();
    public abstract AssetManager getAssets();
    public abstract Resources getResources();
    public abstract ClassLoader getClassLoader();
    public abstract Object getSystemService(String name);

    public Looper getMainLooper() {
        return Looper.getMainLooper();
    }

    public File getCodeCacheDir() {
        File f = new File(getCacheDir(), "code_cache");
        f.mkdirs();
        return f;
    }

    public File getNoBackupFilesDir() {
        File f = new File(getFilesDir(), "no_backup");
        f.mkdirs();
        return f;
    }

    public File getDataDir() {
        return getFilesDir().getParentFile() != null ? getFilesDir().getParentFile() : getFilesDir();
    }

    public File getObbDir() {
        File f = new File(getFilesDir(), "obb");
        f.mkdirs();
        return f;
    }

    public String getPackageCodePath() {
        return getApplicationInfo().sourceDir;
    }

    public String getPackageResourcePath() {
        return getApplicationInfo().sourceDir;
    }

    public File getDir(String name, int mode) {
        File f = new File(getFilesDir(), "app_" + name);
        f.mkdirs();
        return f;
    }

    public File getDatabasePath(String name) {
        File d = new File(getFilesDir(), "databases");
        d.mkdirs();
        return new File(d, name);
    }

    public android.database.sqlite.SQLiteDatabase openOrCreateDatabase(
            String name, int mode, android.database.sqlite.SQLiteDatabase.CursorFactory factory) {
        return android.database.sqlite.SQLiteDatabase.openOrCreateDatabase(getDatabasePath(name), factory);
    }

    public File getFileStreamPath(String name) {
        return new File(getFilesDir(), name);
    }

    public void startActivity(Intent intent) {
    }

    public int checkSelfPermission(String permission) {
        return PackageManager.PERMISSION_GRANTED;
    }

    public int checkCallingOrSelfPermission(String permission) {
        return PackageManager.PERMISSION_GRANTED;
    }

    public String getString(int resId) {
        return "";
    }

    public String getString(int resId, Object... formatArgs) {
        return "";
    }
}
