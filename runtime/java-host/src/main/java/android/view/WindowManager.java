package android.view;

public interface WindowManager {
    Display getDefaultDisplay();
    void addView(View view, ViewGroup.LayoutParams params);
    void updateViewLayout(View view, ViewGroup.LayoutParams params);
    void removeView(View view);

    class LayoutParams extends ViewGroup.LayoutParams {
        public static final int TYPE_APPLICATION = 2;
        public static final int FLAG_NOT_FOCUSABLE = 8;
        public static final int FLAG_FULLSCREEN = 1024;
        public int x;
        public int y;
        public int type;
        public int flags;
        public int format;
        public int gravity;
        public float alpha = 1.0f;

        public LayoutParams() { super(WRAP_CONTENT, WRAP_CONTENT); }
        public LayoutParams(int w, int h) { super(w, h); }
        public LayoutParams(int w, int h, int type, int flags, int format) {
            super(w, h);
            this.type = type;
            this.flags = flags;
            this.format = format;
        }
    }
}
