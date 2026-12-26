package android.view;

import android.content.Context;
import android.graphics.drawable.Drawable;

public class View {
    public static final int VISIBLE = 0;
    public static final int INVISIBLE = 4;
    public static final int GONE = 8;

    public static class MeasureSpec {
        public static final int UNSPECIFIED = 0;
        public static final int EXACTLY = 1 << 30;
        public static final int AT_MOST = 2 << 30;
        public static int makeMeasureSpec(int size, int mode) { return (size & ~0xC0000000) | (mode & 0xC0000000); }
        public static int getMode(int measureSpec) { return measureSpec & 0xC0000000; }
        public static int getSize(int measureSpec) { return measureSpec & ~0xC0000000; }
    }

    public interface OnClickListener {
        void onClick(View v);
    }

    public interface OnLongClickListener {
        boolean onLongClick(View v);
    }

    public interface OnFocusChangeListener {
        void onFocusChange(View v, boolean hasFocus);
    }

    public interface OnKeyListener {
        boolean onKey(View v, int keyCode, KeyEvent event);
    }

    public interface OnTouchListener {
        boolean onTouch(View v, MotionEvent event);
    }

    private final Context context;
    private int id = -1;
    private int visibility = VISIBLE;
    private Object tag;
    private Drawable background;
    private int paddingLeft, paddingTop, paddingRight, paddingBottom;
    private ViewGroup.LayoutParams layoutParams;

    public View(Context context) {
        this.context = context;
    }

    public Context getContext() { return context; }
    public void setId(int id) { this.id = id; }
    public int getId() { return id; }
    public void setVisibility(int v) { this.visibility = v; }
    public int getVisibility() { return visibility; }
    public void setTag(Object tag) { this.tag = tag; }
    public Object getTag() { return tag; }
    public void setBackgroundColor(int color) {}
    public void setBackground(Drawable d) { this.background = d; }
    public void setBackgroundDrawable(Drawable d) { this.background = d; }
    public Drawable getBackground() { return background; }
    public void setPadding(int l, int t, int r, int b) {
        this.paddingLeft = l; this.paddingTop = t; this.paddingRight = r; this.paddingBottom = b;
    }
    public int getPaddingLeft() { return paddingLeft; }
    public int getPaddingTop() { return paddingTop; }
    public int getPaddingRight() { return paddingRight; }
    public int getPaddingBottom() { return paddingBottom; }
    public void setLayoutParams(ViewGroup.LayoutParams lp) { this.layoutParams = lp; }
    public ViewGroup.LayoutParams getLayoutParams() { return layoutParams; }
    public void setOnClickListener(OnClickListener l) {}
    public void setOnLongClickListener(OnLongClickListener l) {}
    public void setOnFocusChangeListener(OnFocusChangeListener l) {}
    public void setOnKeyListener(OnKeyListener l) {}
    public void setOnTouchListener(OnTouchListener l) {}
    public void setFocusable(boolean f) {}
    public void setFocusableInTouchMode(boolean f) {}
    public void setClickable(boolean c) {}
    public void setEnabled(boolean e) {}
    public void setSelected(boolean s) {}
    public void setAlpha(float a) {}
    public boolean requestFocus() { return true; }
    public boolean post(Runnable action) { if (action != null) action.run(); return true; }
    public android.os.IBinder getWindowToken() { return null; }
    public ViewParent getParent() { return null; }
    public int getWidth() { return 0; }
    public int getHeight() { return 0; }
    public <T extends View> T findViewById(int id) { return null; }
}
