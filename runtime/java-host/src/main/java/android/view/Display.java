package android.view;

import android.util.DisplayMetrics;

public class Display {
    public int getWidth() { return 1920; }
    public int getHeight() { return 1080; }
    public void getMetrics(DisplayMetrics outMetrics) {
        if (outMetrics != null) {
            outMetrics.widthPixels = 1920;
            outMetrics.heightPixels = 1080;
            outMetrics.density = 2.0f;
            outMetrics.scaledDensity = 2.0f;
            outMetrics.densityDpi = 320;
        }
    }
    public void getRealMetrics(DisplayMetrics outMetrics) { getMetrics(outMetrics); }
}
