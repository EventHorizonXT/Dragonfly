package dev.dragonfly.android.ui;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.ColorFilter;
import android.graphics.LinearGradient;
import android.graphics.Paint;
import android.graphics.Path;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.graphics.RectF;
import android.graphics.Shader;
import android.graphics.drawable.Drawable;

import androidx.annotation.NonNull;
import androidx.annotation.Nullable;

/**
 * Crisp 24x24 Lucide-inspired vector icons & Cinema poster fallback drawables.
 * Zero emoji chrome: unified 1.85dp stroke weight, rounded caps/joins, sharp at every DPI.
 */
public final class Icons {
    public enum Name {
        HOME,
        LIVE_TV,
        SEARCH,
        HISTORY,
        SETTINGS,
        CHEVRON_DOWN,
        CHEVRON_LEFT,
        CHEVRON_RIGHT,
        FILTER,
        REFRESH,
        PLAY,
        PAUSE,
        FULLSCREEN,
        STAR,
        STAR_FILLED,
        SORT,
        CLOSE,
        EXTERNAL,
        FILM,
        CHECK,
        PLUS,
        EDIT,
        TRASH,
        WIFI,
        LAYERS,
        SUBTITLES,
        SLIDERS,
        LOCK,
        UNLOCK,
        PIP,
        VOLUME_ON,
        VOLUME_OFF,
        DANMAKU,
        DANMAKU_OFF
    }

    private Icons() {
    }

    public static Drawable of(Context ctx, Name name, float sizeDp, int color) {
        return new VectorIconDrawable(name, Theme.dp(ctx, sizeDp), color);
    }

    public static Drawable posterFallback(Context ctx, String title) {
        return new PosterFallbackDrawable(ctx, title);
    }

    private static final class VectorIconDrawable extends Drawable {
        private final Name name;
        private final int sizePx;
        private final Paint strokePaint;
        private final Paint fillPaint;

        VectorIconDrawable(Name name, int sizePx, int color) {
            this.name = name;
            this.sizePx = Math.max(1, sizePx);
            this.strokePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
            this.strokePaint.setStyle(Paint.Style.STROKE);
            this.strokePaint.setColor(color);
            this.strokePaint.setStrokeCap(Paint.Cap.ROUND);
            this.strokePaint.setStrokeJoin(Paint.Join.ROUND);

            this.fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
            this.fillPaint.setStyle(Paint.Style.FILL);
            this.fillPaint.setColor(color);
            setBounds(0, 0, this.sizePx, this.sizePx);
        }

        @Override
        public int getIntrinsicWidth() {
            return sizePx;
        }

        @Override
        public int getIntrinsicHeight() {
            return sizePx;
        }

        @Override
        public void draw(@NonNull Canvas c) {
            Rect b = getBounds();
            float w = b.width() > 0 ? b.width() : sizePx;
            float h = b.height() > 0 ? b.height() : sizePx;
            float s = Math.min(w, h) / 24f;

            c.save();
            c.translate(b.left + (w - 24f * s) * 0.5f, b.top + (h - 24f * s) * 0.5f);
            c.scale(s, s);
            strokePaint.setStrokeWidth(1.9f);

            Path p = new Path();
            switch (name) {
                case HOME:
                    p.moveTo(3.5f, 10.5f);
                    p.lineTo(12f, 3.5f);
                    p.lineTo(20.5f, 10.5f);
                    c.drawPath(p, strokePaint);
                    p.reset();
                    p.moveTo(5.5f, 9.5f);
                    p.lineTo(5.5f, 19.5f);
                    p.quadTo(5.5f, 20.5f, 6.5f, 20.5f);
                    p.lineTo(17.5f, 20.5f);
                    p.quadTo(18.5f, 20.5f, 18.5f, 19.5f);
                    p.lineTo(18.5f, 9.5f);
                    c.drawPath(p, strokePaint);
                    c.drawLine(10f, 20.5f, 10f, 14.5f, strokePaint);
                    c.drawLine(14f, 20.5f, 14f, 14.5f, strokePaint);
                    c.drawLine(10f, 14.5f, 14f, 14.5f, strokePaint);
                    break;

                case LIVE_TV:
                    c.drawRoundRect(new RectF(2.5f, 6.5f, 21.5f, 19f), 2.5f, 2.5f, strokePaint);
                    c.drawLine(8.5f, 3f, 12f, 6.5f, strokePaint);
                    c.drawLine(15.5f, 3f, 12f, 6.5f, strokePaint);
                    c.drawLine(8.5f, 21.5f, 15.5f, 21.5f, strokePaint);
                    c.drawCircle(8f, 12.8f, 1.5f, fillPaint);
                    c.drawLine(12f, 11.3f, 17f, 11.3f, strokePaint);
                    c.drawLine(12f, 14.3f, 15.5f, 14.3f, strokePaint);
                    break;

                case SEARCH:
                    c.drawCircle(11f, 11f, 6.8f, strokePaint);
                    c.drawLine(16f, 16f, 20.5f, 20.5f, strokePaint);
                    break;

                case HISTORY:
                    c.drawCircle(12f, 12f, 8.5f, strokePaint);
                    c.drawLine(12f, 7.5f, 12f, 12.2f, strokePaint);
                    c.drawLine(12f, 12.2f, 15.5f, 14.2f, strokePaint);
                    break;

                case SETTINGS:
                    c.drawCircle(12f, 12f, 3.2f, strokePaint);
                    c.drawCircle(12f, 12f, 7.6f, strokePaint);
                    for (int deg = 0; deg < 360; deg += 45) {
                        double rad = Math.toRadians(deg);
                        float x1 = 12f + (float) (Math.cos(rad) * 7.6f);
                        float y1 = 12f + (float) (Math.sin(rad) * 7.6f);
                        float x2 = 12f + (float) (Math.cos(rad) * 10f);
                        float y2 = 12f + (float) (Math.sin(rad) * 10f);
                        c.drawLine(x1, y1, x2, y2, strokePaint);
                    }
                    break;

                case CHEVRON_DOWN:
                    p.moveTo(6.5f, 9.5f);
                    p.lineTo(12f, 15f);
                    p.lineTo(17.5f, 9.5f);
                    c.drawPath(p, strokePaint);
                    break;

                case CHEVRON_LEFT:
                    p.moveTo(15f, 6f);
                    p.lineTo(9f, 12f);
                    p.lineTo(15f, 18f);
                    c.drawPath(p, strokePaint);
                    break;

                case CHEVRON_RIGHT:
                    p.moveTo(9f, 6f);
                    p.lineTo(15f, 12f);
                    p.lineTo(9f, 18f);
                    c.drawPath(p, strokePaint);
                    break;

                case FILTER:
                    p.moveTo(3.5f, 5.5f);
                    p.lineTo(20.5f, 5.5f);
                    p.lineTo(14f, 12.8f);
                    p.lineTo(14f, 18.8f);
                    p.lineTo(10f, 20.2f);
                    p.lineTo(10f, 12.8f);
                    p.close();
                    c.drawPath(p, strokePaint);
                    break;

                case REFRESH:
                    c.drawArc(new RectF(4.2f, 4.2f, 19.8f, 19.8f), -45f, 290f, false, strokePaint);
                    p.moveTo(16.8f, 4.2f);
                    p.lineTo(20.2f, 4.2f);
                    p.lineTo(20.2f, 7.8f);
                    c.drawPath(p, strokePaint);
                    break;

                case PLAY:
                    p.moveTo(7.5f, 5.2f);
                    p.lineTo(19f, 12f);
                    p.lineTo(7.5f, 18.8f);
                    p.close();
                    c.drawPath(p, fillPaint);
                    break;

                case PAUSE:
                    c.drawRoundRect(new RectF(6.2f, 5.2f, 10.2f, 18.8f), 1.2f, 1.2f, fillPaint);
                    c.drawRoundRect(new RectF(13.8f, 5.2f, 17.8f, 18.8f), 1.2f, 1.2f, fillPaint);
                    break;

                case FULLSCREEN:
                    p.moveTo(4f, 9f); p.lineTo(4f, 4f); p.lineTo(9f, 4f);
                    p.moveTo(15f, 4f); p.lineTo(20f, 4f); p.lineTo(20f, 9f);
                    p.moveTo(20f, 15f); p.lineTo(20f, 20f); p.lineTo(15f, 20f);
                    p.moveTo(9f, 20f); p.lineTo(4f, 20f); p.lineTo(4f, 15f);
                    c.drawPath(p, strokePaint);
                    break;

                case STAR:
                case STAR_FILLED:
                    buildStarPath(p);
                    c.drawPath(p, name == Name.STAR_FILLED ? fillPaint : strokePaint);
                    break;

                case SORT:
                    c.drawLine(4.5f, 7f, 19.5f, 7f, strokePaint);
                    c.drawLine(4.5f, 12f, 15.5f, 12f, strokePaint);
                    c.drawLine(4.5f, 17f, 11.5f, 17f, strokePaint);
                    break;

                case CLOSE:
                    c.drawLine(6.5f, 6.5f, 17.5f, 17.5f, strokePaint);
                    c.drawLine(17.5f, 6.5f, 6.5f, 17.5f, strokePaint);
                    break;

                case EXTERNAL:
                    p.moveTo(14.5f, 4.5f); p.lineTo(19.5f, 4.5f); p.lineTo(19.5f, 9.5f);
                    c.drawPath(p, strokePaint);
                    c.drawLine(11f, 13f, 19.5f, 4.5f, strokePaint);
                    p.reset();
                    p.moveTo(18.5f, 13.5f);
                    p.lineTo(18.5f, 18.5f);
                    p.quadTo(18.5f, 19.5f, 17.5f, 19.5f);
                    p.lineTo(5.5f, 19.5f);
                    p.quadTo(4.5f, 19.5f, 4.5f, 18.5f);
                    p.lineTo(4.5f, 6.5f);
                    p.quadTo(4.5f, 5.5f, 5.5f, 5.5f);
                    p.lineTo(10.5f, 5.5f);
                    c.drawPath(p, strokePaint);
                    break;

                case FILM:
                    c.drawRoundRect(new RectF(3f, 4.5f, 21f, 19.5f), 2.2f, 2.2f, strokePaint);
                    c.drawLine(7.5f, 4.5f, 7.5f, 19.5f, strokePaint);
                    c.drawLine(16.5f, 4.5f, 16.5f, 19.5f, strokePaint);
                    c.drawLine(3f, 9.5f, 7.5f, 9.5f, strokePaint);
                    c.drawLine(3f, 14.5f, 7.5f, 14.5f, strokePaint);
                    c.drawLine(16.5f, 9.5f, 21f, 9.5f, strokePaint);
                    c.drawLine(16.5f, 14.5f, 21f, 14.5f, strokePaint);
                    break;

                case CHECK:
                    p.moveTo(5.5f, 12.5f);
                    p.lineTo(10f, 17f);
                    p.lineTo(19f, 7.5f);
                    c.drawPath(p, strokePaint);
                    break;

                case PLUS:
                    c.drawLine(12f, 5.5f, 12f, 18.5f, strokePaint);
                    c.drawLine(5.5f, 12f, 18.5f, 12f, strokePaint);
                    break;

                case EDIT:
                    p.moveTo(15.5f, 4.5f);
                    p.lineTo(19.5f, 8.5f);
                    p.lineTo(9.5f, 18.5f);
                    p.lineTo(5f, 19.5f);
                    p.lineTo(6f, 15f);
                    p.close();
                    c.drawPath(p, strokePaint);
                    break;

                case TRASH:
                    c.drawLine(4.5f, 6.5f, 19.5f, 6.5f, strokePaint);
                    c.drawLine(9.5f, 4f, 14.5f, 4f, strokePaint);
                    c.drawRoundRect(new RectF(6.5f, 6.5f, 17.5f, 20f), 1.5f, 1.5f, strokePaint);
                    c.drawLine(10f, 10.5f, 10f, 16.5f, strokePaint);
                    c.drawLine(14f, 10.5f, 14f, 16.5f, strokePaint);
                    break;

                case WIFI:
                    c.drawArc(new RectF(3f, 6f, 21f, 24f), 225f, 90f, false, strokePaint);
                    c.drawArc(new RectF(6.5f, 9.5f, 17.5f, 20.5f), 225f, 90f, false, strokePaint);
                    c.drawCircle(12f, 17.5f, 1.4f, fillPaint);
                    break;

                case LAYERS:
                    p.moveTo(12f, 4f); p.lineTo(20.5f, 8.5f); p.lineTo(12f, 13f); p.lineTo(3.5f, 8.5f); p.close();
                    c.drawPath(p, strokePaint);
                    p.reset();
                    p.moveTo(3.5f, 12.8f); p.lineTo(12f, 17.3f); p.lineTo(20.5f, 12.8f);
                    c.drawPath(p, strokePaint);
                    p.reset();
                    p.moveTo(3.5f, 16.8f); p.lineTo(12f, 21.3f); p.lineTo(20.5f, 16.8f);
                    c.drawPath(p, strokePaint);
                    break;

                case SUBTITLES:
                    c.drawRoundRect(new RectF(2.5f, 5f, 21.5f, 19f), 2.5f, 2.5f, strokePaint);
                    c.drawLine(6f, 11.5f, 10.5f, 11.5f, strokePaint);
                    c.drawLine(13.5f, 11.5f, 18f, 11.5f, strokePaint);
                    c.drawLine(6f, 15f, 14f, 15f, strokePaint);
                    c.drawLine(16.5f, 15f, 18f, 15f, strokePaint);
                    break;

                case SLIDERS:
                    c.drawLine(4f, 7f, 20f, 7f, strokePaint);
                    c.drawCircle(9f, 7f, 2.2f, fillPaint);
                    c.drawLine(4f, 12f, 20f, 12f, strokePaint);
                    c.drawCircle(15.5f, 12f, 2.2f, fillPaint);
                    c.drawLine(4f, 17f, 20f, 17f, strokePaint);
                    c.drawCircle(10.5f, 17f, 2.2f, fillPaint);
                    break;

                case LOCK:
                    c.drawRoundRect(new RectF(5f, 11f, 19f, 20.5f), 2.2f, 2.2f, strokePaint);
                    c.drawArc(new RectF(8f, 4.5f, 16f, 13.5f), 180f, 180f, false, strokePaint);
                    c.drawLine(8f, 9f, 8f, 11f, strokePaint);
                    c.drawLine(16f, 9f, 16f, 11f, strokePaint);
                    c.drawCircle(12f, 15.8f, 1.3f, fillPaint);
                    break;

                case UNLOCK:
                    c.drawRoundRect(new RectF(5f, 11f, 19f, 20.5f), 2.2f, 2.2f, strokePaint);
                    c.drawArc(new RectF(8f, 4.5f, 16f, 13.5f), 180f, 150f, false, strokePaint);
                    c.drawLine(8f, 9f, 8f, 11f, strokePaint);
                    c.drawCircle(12f, 15.8f, 1.3f, fillPaint);
                    break;

                case PIP:
                    c.drawRoundRect(new RectF(3f, 5f, 21f, 19f), 2.2f, 2.2f, strokePaint);
                    c.drawRoundRect(new RectF(11.5f, 11f, 18.5f, 16.5f), 1.4f, 1.4f, fillPaint);
                    break;

                case VOLUME_ON:
                    p.moveTo(4f, 9.5f); p.lineTo(8.5f, 9.5f); p.lineTo(13.5f, 5.5f);
                    p.lineTo(13.5f, 18.5f); p.lineTo(8.5f, 14.5f); p.lineTo(4f, 14.5f); p.close();
                    c.drawPath(p, strokePaint);
                    c.drawArc(new RectF(14.5f, 8.5f, 18.5f, 15.5f), -45f, 90f, false, strokePaint);
                    c.drawArc(new RectF(15.5f, 6f, 21.5f, 18f), -45f, 90f, false, strokePaint);
                    break;

                case VOLUME_OFF:
                    p.moveTo(4f, 9.5f); p.lineTo(8.5f, 9.5f); p.lineTo(13.5f, 5.5f);
                    p.lineTo(13.5f, 18.5f); p.lineTo(8.5f, 14.5f); p.lineTo(4f, 14.5f); p.close();
                    c.drawPath(p, strokePaint);
                    c.drawLine(16.5f, 9.5f, 21f, 14.5f, strokePaint);
                    c.drawLine(21f, 9.5f, 16.5f, 14.5f, strokePaint);
                    break;

                case DANMAKU:
                    c.drawRoundRect(new RectF(2.5f, 4.5f, 21.5f, 19.5f), 2.5f, 2.5f, strokePaint);
                    c.drawLine(6f, 9.2f, 13.5f, 9.2f, strokePaint);
                    c.drawCircle(16.8f, 9.2f, 1.1f, fillPaint);
                    c.drawLine(8.5f, 12.6f, 18f, 12.6f, strokePaint);
                    c.drawLine(6f, 15.8f, 12f, 15.8f, strokePaint);
                    break;

                case DANMAKU_OFF:
                    c.drawRoundRect(new RectF(2.5f, 4.5f, 21.5f, 19.5f), 2.5f, 2.5f, strokePaint);
                    c.drawLine(6f, 10f, 11.5f, 10f, strokePaint);
                    c.drawLine(12.5f, 14.5f, 18f, 14.5f, strokePaint);
                    c.drawLine(4.5f, 4.5f, 19.5f, 19.5f, strokePaint);
                    break;
            }
            c.restore();
        }

        private void buildStarPath(Path p) {
            float cx = 12f, cy = 12f, outer = 8.4f, inner = 3.9f;
            for (int i = 0; i < 10; i++) {
                double angle = Math.toRadians(-90 + i * 36);
                float r = (i % 2 == 0) ? outer : inner;
                float x = cx + (float) (Math.cos(angle) * r);
                float y = cy + (float) (Math.sin(angle) * r);
                if (i == 0) p.moveTo(x, y);
                else p.lineTo(x, y);
            }
            p.close();
        }

        @Override
        public void setAlpha(int alpha) {
            strokePaint.setAlpha(alpha);
            fillPaint.setAlpha(alpha);
        }

        @Override
        public void setColorFilter(@Nullable ColorFilter colorFilter) {
            strokePaint.setColorFilter(colorFilter);
            fillPaint.setColorFilter(colorFilter);
        }

        @Override
        public int getOpacity() {
            return PixelFormat.TRANSLUCENT;
        }
    }

    /**
     * Refined Cinema placeholder artwork for missing or loading posters:
     * subtle dark tonal diagonal gradient + faint geometric film emblem + centered title monogram.
     */
    private static final class PosterFallbackDrawable extends Drawable {
        private final int topColor;
        private final int bottomColor;
        private final String monogram;
        private final Paint bgPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint glyphPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint ringPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final float density;

        PosterFallbackDrawable(Context ctx, String title) {
            this.density = ctx.getResources().getDisplayMetrics().density;
            int[][] pairs = new int[][]{
                    {0xFF1A2538, 0xFF0E131E},
                    {0xFF231D34, 0xFF100E1B},
                    {0xFF2C1F17, 0xFF120E0C},
                    {0xFF162A29, 0xFF0C1517},
                    {0xFF2B1A26, 0xFF120C14},
                    {0xFF1E2430, 0xFF0D1018}
            };
            int idx = (title == null || title.isEmpty()) ? 0 : Math.abs(title.hashCode()) % pairs.length;
            this.topColor = pairs[idx][0];
            this.bottomColor = pairs[idx][1];
            String trimmed = title != null ? title.trim() : "";
            this.monogram = trimmed.isEmpty() ? "D" : trimmed.substring(0, 1).toUpperCase();

            ringPaint.setStyle(Paint.Style.STROKE);
            ringPaint.setStrokeWidth(1.2f * density);
            ringPaint.setColor(0x22FFFFFF);

            glyphPaint.setColor(0x52E2E8F0);
            glyphPaint.setTextAlign(Paint.Align.CENTER);
            glyphPaint.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        }

        @Override
        public void draw(@NonNull Canvas c) {
            Rect b = getBounds();
            if (b.width() <= 0 || b.height() <= 0) return;
            bgPaint.setShader(new LinearGradient(
                    b.left, b.top, b.right, b.bottom,
                    topColor, bottomColor, Shader.TileMode.CLAMP));
            c.drawRect(b, bgPaint);

            float cx = b.exactCenterX();
            float cy = b.exactCenterY();
            float radius = Math.min(b.width(), b.height()) * 0.21f;
            c.drawCircle(cx, cy, radius, ringPaint);

            glyphPaint.setTextSize(radius * 0.92f);
            Paint.FontMetrics fm = glyphPaint.getFontMetrics();
            float textY = cy - (fm.ascent + fm.descent) * 0.5f;
            c.drawText(monogram, cx, textY, glyphPaint);
        }

        @Override
        public void setAlpha(int alpha) {
            bgPaint.setAlpha(alpha);
            glyphPaint.setAlpha(alpha);
            ringPaint.setAlpha(alpha);
        }

        @Override
        public void setColorFilter(@Nullable ColorFilter colorFilter) {
            bgPaint.setColorFilter(colorFilter);
        }

        @Override
        public int getOpacity() {
            return PixelFormat.OPAQUE;
        }
    }
}
