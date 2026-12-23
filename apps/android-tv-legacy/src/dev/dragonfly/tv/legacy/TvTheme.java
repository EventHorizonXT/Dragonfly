package dev.dragonfly.tv.legacy;

import android.content.Context;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.StateListDrawable;

/**
 * Iridescent Slate & Arctic Sapphire TV Editorial Flat design tokens (strictly 0 blur, 0 shadow)
 * optimized for 10-foot D-Pad clarity on Android 4.4+ TV boxes.
 */
public final class TvTheme {
    public static final int BG_CANVAS    = 0xFF080A0F;
    public static final int BG_SURFACE   = 0xFF10141E;
    public static final int BG_ELEVATED  = 0xFF171E2E;
    public static final int BG_ACTIVE    = 0xFF122238;
    public static final int BORDER_SUB   = 0xFF232C3F;
    public static final int ACCENT_AMBER = 0xFF4A9EFF;
    public static final int ACCENT_CYAN  = 0xFF38D9C0;
    public static final int TEXT_PRIMARY = 0xFFF2F5FA;
    public static final int TEXT_MUTED   = 0xFF8A97B0;
    public static final int TEXT_DARK    = 0xFF06111E;
    public static final int LIVE_RED     = 0xFFEF4444;

    public static int dp(Context ctx, int dp) {
        float density = ctx.getResources().getDisplayMetrics().density;
        return Math.round(dp * density);
    }

    /** Flat rounded background with high-contrast amber D-Pad focus ring (API 16+). */
    public static Drawable focusableBox(Context ctx, int normalFill, int focusedFill, int radiusDp, int strokeDp) {
        int rad = dp(ctx, radiusDp);
        int sw = dp(ctx, strokeDp);

        GradientDrawable focused = new GradientDrawable();
        focused.setColor(focusedFill);
        focused.setCornerRadius(rad);
        focused.setStroke(sw, ACCENT_AMBER);

        GradientDrawable normal = new GradientDrawable();
        normal.setColor(normalFill);
        normal.setCornerRadius(rad);
        normal.setStroke(dp(ctx, 1), BORDER_SUB);

        StateListDrawable states = new StateListDrawable();
        states.addState(new int[]{android.R.attr.state_focused}, focused);
        states.addState(new int[]{android.R.attr.state_selected}, focused);
        states.addState(new int[]{android.R.attr.state_pressed}, focused);
        states.addState(new int[]{}, normal);
        return states;
    }

    public static Drawable solidBox(Context ctx, int fill, int radiusDp) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(fill);
        d.setCornerRadius(dp(ctx, radiusDp));
        return d;
    }

    public static Drawable borderedBox(Context ctx, int fill, int border, int radiusDp, int strokeDp) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(fill);
        d.setCornerRadius(dp(ctx, radiusDp));
        d.setStroke(dp(ctx, strokeDp), border);
        return d;
    }
}
