package dev.dragonfly.android.player;

import android.content.Context;
import android.content.SharedPreferences;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.os.SystemClock;
import android.view.View;

import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;

/**
 * Lightweight 60fps Canvas Danmaku overlay view for Android Mobile, Tablet & TV:
 * - Supports scrolling, top-pinned, and bottom-pinned bullet comments with RGB colors
 * - Anti-overlap lane scheduler + crisp black stroke outline for universal readability
 * - Exact sync with video playback position, play/pause, playback speed, and seek jumps
 */
public final class DanmakuOverlayView extends View {
    private static final String PREFS = "dragonfly_player_prefs";
    private static final String KEY_ENABLED = "dm_enabled";
    private static final String KEY_OPACITY = "dm_opacity";
    private static final String KEY_FONT_PRESET = "dm_font_preset";
    private static final String KEY_AREA_PRESET = "dm_area_preset";
    private static final String KEY_SPEED_PRESET = "dm_speed_preset";

    public static final class Config {
        public boolean enabled = true;
        /** 0=50%, 1=75%, 2=90%, 3=100% */
        public int opacityPreset = 2;
        /** 0=小, 1=标准, 2=大 */
        public int fontPreset = 1;
        /** 0=顶部1/4, 1=半屏, 2=3/4屏 */
        public int areaPreset = 1;
        /** 0=慢, 1=标准, 2=快 */
        public int speedPreset = 1;

        public int alphaByte() {
            if (opacityPreset == 0) return 128;
            if (opacityPreset == 1) return 191;
            if (opacityPreset == 3) return 255;
            return 228;
        }

        public float fontSizeSp(boolean isTv) {
            if (fontPreset == 0) return isTv ? 18f : 13.5f;
            if (fontPreset == 2) return isTv ? 26f : 19f;
            return isTv ? 22f : 16f;
        }

        public float areaFraction() {
            if (areaPreset == 0) return 0.28f;
            if (areaPreset == 2) return 0.72f;
            return 0.48f;
        }

        public float speedMultiplier() {
            if (speedPreset == 0) return 0.75f;
            if (speedPreset == 2) return 1.35f;
            return 1.0f;
        }

        public static Config load(Context ctx) {
            Config c = new Config();
            if (ctx == null) return c;
            SharedPreferences sp = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
            c.enabled = sp.getBoolean(KEY_ENABLED, true);
            c.opacityPreset = clamp(sp.getInt(KEY_OPACITY, 2), 0, 3);
            c.fontPreset = clamp(sp.getInt(KEY_FONT_PRESET, 1), 0, 2);
            c.areaPreset = clamp(sp.getInt(KEY_AREA_PRESET, 1), 0, 2);
            c.speedPreset = clamp(sp.getInt(KEY_SPEED_PRESET, 1), 0, 2);
            return c;
        }

        public void save(Context ctx) {
            if (ctx == null) return;
            ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
                    .putBoolean(KEY_ENABLED, enabled)
                    .putInt(KEY_OPACITY, clamp(opacityPreset, 0, 3))
                    .putInt(KEY_FONT_PRESET, clamp(fontPreset, 0, 2))
                    .putInt(KEY_AREA_PRESET, clamp(areaPreset, 0, 2))
                    .putInt(KEY_SPEED_PRESET, clamp(speedPreset, 0, 2))
                    .apply();
        }

        private static int clamp(int v, int lo, int hi) {
            return Math.max(lo, Math.min(hi, v));
        }
    }

    private static final class ActiveItem {
        final DanmakuEngine.Comment comment;
        final float textWidth;
        final int lane;
        final float speedPxPerMs;
        float x;
        long remainFixedMs;

        ActiveItem(DanmakuEngine.Comment comment, float textWidth, int lane, float x, float speedPxPerMs, long remainFixedMs) {
            this.comment = comment;
            this.textWidth = textWidth;
            this.lane = lane;
            this.x = x;
            this.speedPxPerMs = speedPxPerMs;
            this.remainFixedMs = remainFixedMs;
        }
    }

    private final boolean isTv;
    private final Paint fillPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Paint strokePaint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final List<ActiveItem> active = new ArrayList<>(48);

    private Config config = new Config();
    private DanmakuEngine.DanmakuTrack track;
    private int cursorIndex = 0;
    private long lastMediaPosMs = -1L;
    private long lastFrameUptimeMs = 0L;
    private boolean playing = false;
    private float playbackSpeed = 1.0f;
    private boolean suppressedByPip = false;

    public DanmakuOverlayView(Context context, boolean isTv) {
        super(context);
        this.isTv = isTv;
        setWillNotDraw(false);
        setClickable(false);
        setFocusable(false);

        fillPaint.setTypeface(Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD));
        fillPaint.setStyle(Paint.Style.FILL);

        strokePaint.setTypeface(Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD));
        strokePaint.setStyle(Paint.Style.STROKE);
        strokePaint.setStrokeJoin(Paint.Join.ROUND);

        applyConfig(Config.load(context));
    }

    public Config getConfig() {
        return config;
    }

    public void applyConfig(Config cfg) {
        if (cfg == null) return;
        this.config = cfg;
        float sp = cfg.fontSizeSp(isTv);
        float px = sp * getResources().getDisplayMetrics().scaledDensity;
        fillPaint.setTextSize(px);
        strokePaint.setTextSize(px);
        strokePaint.setStrokeWidth(Math.max(2.2f, px * 0.11f));
        if (!cfg.enabled) {
            active.clear();
        }
        invalidate();
    }

    public void setSuppressedByPip(boolean suppressed) {
        if (this.suppressedByPip == suppressed) return;
        this.suppressedByPip = suppressed;
        if (suppressed) {
            active.clear();
        }
        invalidate();
    }

    public void setTrack(DanmakuEngine.DanmakuTrack newTrack, long currentPosMs) {
        this.track = newTrack;
        active.clear();
        lastMediaPosMs = currentPosMs;
        cursorIndex = (newTrack != null && !newTrack.isEmpty()) ? newTrack.lowerBound(currentPosMs) : 0;
        lastFrameUptimeMs = SystemClock.uptimeMillis();
        invalidate();
    }

    public void clearTrack() {
        this.track = null;
        active.clear();
        cursorIndex = 0;
        lastMediaPosMs = -1L;
        invalidate();
    }

    public void setPlaybackState(boolean isPlaying, float speed) {
        this.playing = isPlaying;
        this.playbackSpeed = Math.max(0.25f, Math.min(4.0f, speed));
        if (isPlaying && shouldRender()) {
            lastFrameUptimeMs = SystemClock.uptimeMillis();
            postInvalidateOnAnimation();
        }
    }

    /** Called periodically (~150ms) and on seek to keep danmaku strictly locked to video time. */
    public void syncMediaTime(long posMs, boolean isPlaying, float speed) {
        this.playing = isPlaying;
        this.playbackSpeed = Math.max(0.25f, Math.min(4.0f, speed));
        if (!shouldRender()) {
            lastMediaPosMs = posMs;
            return;
        }
        if (lastMediaPosMs < 0L || posMs < lastMediaPosMs - 400L || posMs > lastMediaPosMs + 2_200L) {
            // Seek or large jump detected: clear active comments and jump cursor cleanly
            active.clear();
            cursorIndex = track.lowerBound(posMs);
            lastMediaPosMs = posMs;
            lastFrameUptimeMs = SystemClock.uptimeMillis();
            invalidate();
            return;
        }
        lastMediaPosMs = posMs;
        int dispatched = 0;
        while (cursorIndex < track.size() && dispatched < 10) {
            DanmakuEngine.Comment c = track.comments.get(cursorIndex);
            if (c.timeMs > posMs) break;
            cursorIndex++;
            if (posMs - c.timeMs <= 1_800L) {
                spawnComment(c);
                dispatched++;
            }
        }
        if (playing && (!active.isEmpty() || cursorIndex < track.size())) {
            postInvalidateOnAnimation();
        }
    }

    private boolean shouldRender() {
        return config.enabled && !suppressedByPip && track != null && !track.isEmpty();
    }

    private int bottomExclusionPx = 0;

    /** HIG-86: Reserves bottom subtitle & HUD exclusion height and reflows/prunes active lanes. */
    public void setBottomExclusionPx(int px) {
        int clamped = Math.max(0, px);
        if (this.bottomExclusionPx != clamped) {
            this.bottomExclusionPx = clamped;
            int h = getHeight();
            if (h > 0 && !active.isEmpty()) {
                int lanes = laneCount(h);
                Iterator<ActiveItem> it = active.iterator();
                while (it.hasNext()) {
                    ActiveItem a = it.next();
                    if (lanes <= 0 || a.lane >= lanes) {
                        it.remove();
                    }
                }
            }
            invalidate();
        }
    }

    public int getBottomExclusionPx() {
        return bottomExclusionPx;
    }

    private int laneCount(int viewH) {
        float textSize = fillPaint.getTextSize();
        float lineH = Math.max(24f, textSize * 1.32f);
        float topMargin = Math.max(textSize * 1.25f, getPaddingTop() + textSize);
        float bottomReserve = Math.max(getPaddingBottom(), bottomExclusionPx + textSize * 0.6f);
        float safeH = Math.max(0f, viewH - topMargin - bottomReserve);
        float usableH = safeH * config.areaFraction();
        // HIG-86: Never force 2+ lanes when safe viewport height cannot fit them; drop overflow cleanly!
        return Math.max(0, Math.min(14, (int) (usableH / lineH)));
    }

    /**
     * HIG-86: Unified vertical lane grid shared by Scrolling, Top-pinned, AND Bottom-pinned comments.
     * Every mode allocates a concrete lane index in [0, lanes) so Top, Scroll, and Bottom never intersect.
     */
    private void spawnComment(DanmakuEngine.Comment c) {
        int w = getWidth();
        int h = getHeight();
        if (w <= 0 || h <= 0 || active.size() >= 64) return;

        int lanes = laneCount(h);
        if (lanes <= 0) return;
        float textW = fillPaint.measureText(c.text);

        if (c.mode == DanmakuEngine.MODE_TOP) {
            int chosen = -1;
            for (int l = 0; l < lanes; l++) {
                boolean busy = false;
                for (ActiveItem a : active) {
                    if (a.lane == l) {
                        busy = true;
                        break;
                    }
                }
                if (!busy) {
                    chosen = l;
                    break;
                }
            }
            if (chosen < 0) return;
            float cx = (w - textW) * 0.5f;
            active.add(new ActiveItem(c, textW, chosen, cx, 0f, 3_600L));
            return;
        }

        if (c.mode == DanmakuEngine.MODE_BOTTOM) {
            int bottomStart = Math.max(0, lanes - Math.min(4, lanes));
            int chosen = -1;
            for (int l = lanes - 1; l >= bottomStart; l--) {
                boolean busy = false;
                for (ActiveItem a : active) {
                    if (a.lane == l) {
                        busy = true;
                        break;
                    }
                }
                if (!busy) {
                    chosen = l;
                    break;
                }
            }
            if (chosen < 0) return;
            float cx = (w - textW) * 0.5f;
            active.add(new ActiveItem(c, textW, chosen, cx, 0f, 3_600L));
            return;
        }

        // Scrolling lane selection: avoid both occupied pinned rows (TOP & BOTTOM) AND overlapping SCROLL tails
        float baseDurationMs = 7_600f / config.speedMultiplier();
        float speedPxMs = (w + textW) / baseDurationMs;
        float minGap = Math.max(36f, fillPaint.getTextSize() * 1.8f);
        int chosen = -1;
        for (int l = 0; l < lanes; l++) {
            boolean ok = true;
            for (ActiveItem a : active) {
                if (a.lane != l) continue;
                if (a.comment.mode == DanmakuEngine.MODE_TOP || a.comment.mode == DanmakuEngine.MODE_BOTTOM) {
                    ok = false;
                    break;
                }
                if (a.comment.mode == DanmakuEngine.MODE_SCROLL && a.x + a.textWidth + minGap > w) {
                    ok = false;
                    break;
                }
            }
            if (ok) {
                chosen = l;
                break;
            }
        }
        if (chosen < 0) return;
        active.add(new ActiveItem(c, textW, chosen, w + 8f, speedPxMs, 0L));
    }

    @Override
    protected void onDraw(Canvas canvas) {
        super.onDraw(canvas);
        if (!shouldRender() || active.isEmpty()) return;

        long now = SystemClock.uptimeMillis();
        long dtMs = (lastFrameUptimeMs > 0L && playing)
                ? Math.min(80L, Math.max(0L, now - lastFrameUptimeMs))
                : 0L;
        lastFrameUptimeMs = now;
        float scaledDt = dtMs * playbackSpeed;

        int h = getHeight();
        int lanes = laneCount(h);
        int alpha = config.alphaByte();
        float textSize = fillPaint.getTextSize();
        float lineH = Math.max(24f, textSize * 1.32f);
        float topMargin = Math.max(textSize * 1.25f, getPaddingTop() + textSize);
        int strokeAlpha = Math.round(alpha * 0.85f);
        strokePaint.setColor((strokeAlpha << 24));

        Iterator<ActiveItem> it = active.iterator();
        while (it.hasNext()) {
            ActiveItem a = it.next();
            if (lanes <= 0 || a.lane >= lanes) {
                it.remove();
                continue;
            }
            float y = topMargin + a.lane * lineH;
            if (a.comment.mode == DanmakuEngine.MODE_SCROLL) {
                if (scaledDt > 0f) {
                    a.x -= a.speedPxPerMs * scaledDt;
                }
                if (a.x + a.textWidth < -24f) {
                    it.remove();
                    continue;
                }
                drawBullet(canvas, a.comment.text, a.x, y, a.comment.colorRgb, alpha);
            } else {
                if (scaledDt > 0f) {
                    a.remainFixedMs -= Math.round(scaledDt);
                }
                if (a.remainFixedMs <= 0L) {
                    it.remove();
                    continue;
                }
                drawBullet(canvas, a.comment.text, a.x, y, a.comment.colorRgb, alpha);
            }
        }

        if (playing && !active.isEmpty()) {
            postInvalidateOnAnimation();
        }
    }

    private void drawBullet(Canvas canvas, String text, float x, float y, int rgb, int alpha) {
        canvas.drawText(text, x, y, strokePaint);
        fillPaint.setColor((alpha << 24) | (rgb & 0x00FFFFFF));
        canvas.drawText(text, x, y, fillPaint);
    }
}
