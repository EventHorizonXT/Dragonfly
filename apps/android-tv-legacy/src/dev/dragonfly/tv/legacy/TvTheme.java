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

    /** HIG-15: TV 5% overscan horizontal safe inset (at least 48dp). */
    public static int safeH(Context ctx) {
        int widthPx = ctx.getResources().getDisplayMetrics().widthPixels;
        return Math.max(dp(ctx, 48), Math.round(widthPx * 0.05f));
    }

    /** HIG-15: TV 5% overscan vertical safe inset (at least 27dp). */
    public static int safeV(Context ctx) {
        int heightPx = ctx.getResources().getDisplayMetrics().heightPixels;
        return Math.max(dp(ctx, 27), Math.round(heightPx * 0.05f));
    }

    /** HIG-40: Map raw technical/network/JNI errors to concise user-facing guidance. */
    public static String humanizeError(String raw, String fallback) {
        if (raw == null) return fallback;
        String t = raw.trim();
        if (t.length() == 0) return fallback;
        String lower = t.toLowerCase(java.util.Locale.ROOT);
        if (lower.contains("timeout") || lower.contains("timed out")) {
            return "网络连接超时，请检查网络或稍后重试";
        }
        if (lower.contains("unknownhost") || lower.contains("dns") || lower.contains("nodename")
                || lower.contains("connect") || lower.contains("network is unreachable")
                || lower.contains("broken pipe") || lower.contains("connection reset")) {
            return "无法连接到服务器，请检查网络或切换配置源";
        }
        if (lower.contains("ssl") || lower.contains("tls") || lower.contains("cert")
                || lower.contains("handshake")) {
            return "安全连接建立失败，请检查网络或尝试更换源";
        }
        if (lower.contains("403") || lower.contains("forbidden") || lower.contains("401")) {
            return "当前源拒绝访问，请尝试切换其他线路或站点";
        }
        if (lower.contains("404") || lower.contains("not found")) {
            return "未找到对应资源，请刷新配置或更换站点";
        }
        if (lower.contains("500") || lower.contains("502") || lower.contains("503") || lower.contains("504")) {
            return "源站服务暂时不可用，请稍后重试或切换其他站点";
        }
        if (lower.contains("json") || lower.contains("parse") || lower.contains("syntax")
                || lower.contains("eof")) {
            return "配置或内容格式解析失败，请确认地址有效后重试";
        }
        if (lower.contains("exception") || lower.contains("error:") || lower.contains("errno")
                || lower.contains("127.0.0.1") || lower.contains("localhost")
                || lower.contains("java.") || lower.contains("rust") || lower.contains("panic")
                || lower.contains("eacces") || lower.contains("enoent") || lower.contains("eperm")
                || t.length() > 72) {
            return fallback;
        }
        // HIG-40: Require CJK prose so short raw POSIX/ASCII codes (e.g. EACCES, ECONNRESET) never leak verbatim
        boolean hasCjk = false;
        for (int i = 0; i < t.length(); i++) {
            char c = t.charAt(i);
            if (c >= '\u4e00' && c <= '\u9fff') {
                hasCjk = true;
                break;
            }
        }
        return hasCjk ? t : fallback;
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
