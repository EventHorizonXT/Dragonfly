package dev.dragonfly.android.ui;

import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.StateListDrawable;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.TextView;

/**
 * Unified dark cinema palette & TV/Mobile focusable control builders (FongMi-inspired).
 */
public final class Theme {
    public static final int BG_CANVAS = 0xFF0B0E14;
    public static final int BG_SURFACE = 0xFF141923;
    public static final int BG_CARD = 0xFF1A2130;
    public static final int BG_CARD_FOCUS = 0xFF253147;
    public static final int ACCENT_AMBER = 0xFFF5A524;
    public static final int ACCENT_CYAN = 0xFF38BDF8;
    public static final int ACCENT_GREEN = 0xFF34D399;
    public static final int ACCENT_RED = 0xFFFB7185;
    public static final int TEXT_PRIMARY = 0xFFF8FAFC;
    public static final int TEXT_SECONDARY = 0xFFCBD5E1;
    public static final int TEXT_MUTED = 0xFF94A3B8;
    public static final int BORDER_SUBTLE = 0xFF253047;
    public static final int TEXT_ON_AMBER = 0xFF0B0E14;

    private Theme() {
    }

    public static int dp(Context ctx, float dp) {
        return Math.round(TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, dp, ctx.getResources().getDisplayMetrics()));
    }

    public static GradientDrawable roundedRect(int fill, int stroke, int strokeDp, float radiusDp, Context ctx) {
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadius(dp(ctx, radiusDp));
        if (strokeDp > 0) {
            gd.setStroke(dp(ctx, strokeDp), stroke);
        }
        return gd;
    }

    public static StateListDrawable focusableCardBg(Context ctx, int normalFill, boolean active, float radiusDp) {
        StateListDrawable sld = new StateListDrawable();
        GradientDrawable focused = roundedRect(active ? 0xFF2C2312 : BG_CARD_FOCUS, 0xFFFFFFFF, 2, radiusDp, ctx);
        GradientDrawable pressed = roundedRect(0xFF2F3E5B, ACCENT_AMBER, 2, radiusDp, ctx);
        GradientDrawable normal = roundedRect(
                active ? 0xFF2A2112 : normalFill,
                active ? ACCENT_AMBER : BORDER_SUBTLE,
                1,
                radiusDp,
                ctx
        );
        sld.addState(new int[]{android.R.attr.state_focused}, focused);
        sld.addState(new int[]{android.R.attr.state_pressed}, pressed);
        sld.addState(new int[]{}, normal);
        return sld;
    }

    public static StateListDrawable primaryButtonBg(Context ctx, float radiusDp) {
        StateListDrawable sld = new StateListDrawable();
        sld.addState(new int[]{android.R.attr.state_focused},
                roundedRect(0xFFFFBC4A, 0xFFFFFFFF, 2, radiusDp, ctx));
        sld.addState(new int[]{android.R.attr.state_pressed},
                roundedRect(0xFFD98E14, 0xFFFFFFFF, 2, radiusDp, ctx));
        sld.addState(new int[]{},
                roundedRect(ACCENT_AMBER, ACCENT_AMBER, 0, radiusDp, ctx));
        return sld;
    }

    public static Button makeChipButton(Context ctx, String label, boolean active) {
        Button b = new Button(ctx);
        b.setAllCaps(false);
        b.setText(label);
        b.setTextSize(13f);
        b.setSingleLine(true);
        b.setGravity(Gravity.CENTER);
        b.setFocusable(true);
        b.setFocusableInTouchMode(false);
        int ph = dp(ctx, 14);
        int pv = dp(ctx, 8);
        b.setPadding(ph, pv, ph, pv);
        b.setMinHeight(dp(ctx, 38));
        b.setMinWidth(0);
        styleChip(ctx, b, active);
        return b;
    }

    public static void styleChip(Context ctx, Button b, boolean active) {
        b.setBackground(focusableCardBg(ctx, BG_CARD, active, 10f));
        b.setTextColor(active ? ACCENT_AMBER : TEXT_PRIMARY);
    }

    public static Button makePrimaryButton(Context ctx, String label) {
        Button b = new Button(ctx);
        b.setAllCaps(false);
        b.setText(label);
        b.setTextSize(14f);
        b.setSingleLine(true);
        b.setTextColor(TEXT_ON_AMBER);
        b.setBackground(primaryButtonBg(ctx, 10f));
        b.setFocusable(true);
        int ph = dp(ctx, 18);
        int pv = dp(ctx, 10);
        b.setPadding(ph, pv, ph, pv);
        b.setMinHeight(dp(ctx, 42));
        return b;
    }

    public static EditText makeInput(Context ctx, String hint) {
        EditText et = new EditText(ctx);
        et.setHint(hint);
        et.setHintTextColor(TEXT_MUTED);
        et.setTextColor(TEXT_PRIMARY);
        et.setTextSize(14f);
        et.setSingleLine(true);
        et.setBackground(roundedRect(BG_SURFACE, BORDER_SUBTLE, 1, 10f, ctx));
        int ph = dp(ctx, 14);
        int pv = dp(ctx, 10);
        et.setPadding(ph, pv, ph, pv);
        et.setMinHeight(dp(ctx, 44));
        return et;
    }

    public static TextView makeTitle(Context ctx, String text, float sp) {
        TextView tv = new TextView(ctx);
        tv.setText(text);
        tv.setTextColor(TEXT_PRIMARY);
        tv.setTextSize(sp);
        tv.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        return tv;
    }

    public static TextView makeMuted(Context ctx, String text, float sp) {
        TextView tv = new TextView(ctx);
        tv.setText(text);
        tv.setTextColor(TEXT_MUTED);
        tv.setTextSize(sp);
        return tv;
    }

    public static void applyFocusScale(View v, float scale) {
        v.setOnFocusChangeListener((view, hasFocus) -> {
            view.animate().scaleX(hasFocus ? scale : 1.0f).scaleY(hasFocus ? scale : 1.0f).setDuration(120).start();
        });
    }

    public static ColorStateList singleColor(int color) {
        return ColorStateList.valueOf(color);
    }

    public static int cinemaAccentForTitle(String title) {
        int[] palette = new int[]{0xFF152842, 0xFF281D38, 0xFF3A2212, 0xFF12302A, 0xFF331824, 0xFF1E293B};
        if (title == null || title.isEmpty()) return palette[0];
        return palette[Math.abs(title.hashCode()) % palette.length];
    }
}
