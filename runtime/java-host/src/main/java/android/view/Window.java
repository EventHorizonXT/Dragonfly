package android.view;

import android.graphics.drawable.Drawable;

public class Window {
    public static class LayoutParams {
        public int width = -2;
        public int height = -2;
        public int gravity = Gravity.CENTER;
        public float dimAmount = 0.7f;
    }

    private final LayoutParams attrs = new LayoutParams();

    public void setBackgroundDrawable(Drawable d) {}
    public void setBackgroundDrawableResource(int resId) {}
    public void setLayout(int w, int h) { attrs.width = w; attrs.height = h; }
    public void setDimAmount(float amount) { attrs.dimAmount = amount; }
    public void addFlags(int flags) {}
    public void clearFlags(int flags) {}
    public LayoutParams getAttributes() { return attrs; }
    public void setAttributes(LayoutParams lp) {}
}
