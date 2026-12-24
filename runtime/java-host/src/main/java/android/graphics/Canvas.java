package android.graphics;

public class Canvas {
    public Canvas() {}
    public Canvas(Bitmap bitmap) {}
    public void drawColor(int color) {}
    public void drawRect(float l, float t, float r, float b, Paint p) {}
    public void drawRect(Rect r, Paint p) {}
    public void drawRect(RectF r, Paint p) {}
    public void drawRoundRect(RectF rect, float rx, float ry, Paint paint) {}
    public void drawCircle(float cx, float cy, float radius, Paint paint) {}
    public void drawPath(Path path, Paint paint) {}
    public void drawText(String text, float x, float y, Paint paint) {}
    public void drawBitmap(Bitmap bitmap, float left, float top, Paint paint) {}
    public int save() { return 1; }
    public void restore() {}
    public void translate(float dx, float dy) {}
    public void scale(float sx, float sy) {}
}
