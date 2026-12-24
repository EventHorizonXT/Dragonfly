package android.graphics.drawable;

import android.graphics.Bitmap;

public abstract class Drawable {
    public abstract static class ConstantState {
        public abstract Drawable newDrawable();
        public int getChangingConfigurations() { return 0; }
    }

    public Bitmap getCapturedBitmap() {
        return null;
    }

    public ConstantState getConstantState() { return null; }
    public Drawable mutate() { return this; }
    public void setAlpha(int alpha) {}
    public void setBounds(int left, int top, int right, int bottom) {}
}
