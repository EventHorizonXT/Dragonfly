package android.content.res;

import android.util.DisplayMetrics;

public class Resources {
    private static final Resources SYSTEM = new Resources(new AssetManager());
    private final AssetManager assets;
    private final DisplayMetrics metrics = new DisplayMetrics();
    private final Configuration config = new Configuration();

    public Resources(AssetManager assets) {
        this.assets = assets;
    }

    public static Resources getSystem() {
        return SYSTEM;
    }

    public AssetManager getAssets() {
        return assets;
    }

    public DisplayMetrics getDisplayMetrics() {
        return metrics;
    }

    public Configuration getConfiguration() {
        return config;
    }

    public int getIdentifier(String name, String defType, String defPackage) {
        return 0;
    }

    public String getString(int id) {
        return "";
    }

    public int getDimensionPixelSize(int id) {
        return 0;
    }
}
