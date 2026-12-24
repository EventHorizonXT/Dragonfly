package android.graphics;

public class Paint {
    public static final int ANTI_ALIAS_FLAG = 1;
    public enum Style { FILL, STROKE, FILL_AND_STROKE }
    public enum Align { LEFT, CENTER, RIGHT }
    public enum Cap { BUTT, ROUND, SQUARE }
    public enum Join { MITER, ROUND, BEVEL }
    public static class FontMetrics { public float top, ascent, descent, bottom, leading; }

    public Paint() {}
    public Paint(int flags) {}
    public void setColor(int color) {}
    public void setAlpha(int a) {}
    public void setAntiAlias(boolean aa) {}
    public void setStyle(Style style) {}
    public void setStrokeWidth(float width) {}
    public void setStrokeCap(Cap cap) {}
    public void setStrokeJoin(Join join) {}
    public void setTextSize(float textSize) {}
    public void setTextAlign(Align align) {}
    public void setTypeface(Typeface typeface) {}
    public void setShader(Shader shader) {}
    public float measureText(String text) { return text != null ? text.length() * 12f : 0f; }
    public FontMetrics getFontMetrics() { return new FontMetrics(); }
}
