package android.content;

import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.res.AssetManager;
import android.content.res.Resources;

import java.io.File;

public class ContextWrapper extends Context {
    protected Context mBase;

    public ContextWrapper(Context base) {
        mBase = base;
    }

    protected void attachBaseContext(Context base) {
        if (mBase == null) mBase = base;
    }

    public Context getBaseContext() {
        return mBase;
    }

    @Override
    public Context getApplicationContext() {
        return mBase != null ? mBase.getApplicationContext() : this;
    }

    @Override
    public String getPackageName() {
        return mBase != null ? mBase.getPackageName() : "dev.dragonfly.app";
    }

    @Override
    public File getFilesDir() {
        return mBase != null ? mBase.getFilesDir() : new File(System.getProperty("java.io.tmpdir"));
    }

    @Override
    public File getCacheDir() {
        return mBase != null ? mBase.getCacheDir() : new File(System.getProperty("java.io.tmpdir"));
    }

    @Override
    public File getExternalFilesDir(String type) {
        return mBase != null ? mBase.getExternalFilesDir(type) : getFilesDir();
    }

    @Override
    public File getExternalCacheDir() {
        return mBase != null ? mBase.getExternalCacheDir() : getCacheDir();
    }

    @Override
    public SharedPreferences getSharedPreferences(String name, int mode) {
        return mBase.getSharedPreferences(name, mode);
    }

    @Override
    public ContentResolver getContentResolver() {
        return mBase.getContentResolver();
    }

    @Override
    public PackageManager getPackageManager() {
        return mBase.getPackageManager();
    }

    @Override
    public ApplicationInfo getApplicationInfo() {
        return mBase.getApplicationInfo();
    }

    @Override
    public AssetManager getAssets() {
        return mBase.getAssets();
    }

    @Override
    public Resources getResources() {
        return mBase.getResources();
    }

    @Override
    public ClassLoader getClassLoader() {
        return mBase != null ? mBase.getClassLoader() : getClass().getClassLoader();
    }

    @Override
    public Object getSystemService(String name) {
        return mBase != null ? mBase.getSystemService(name) : null;
    }
}
