package dev.dragonfly.android.ui;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.Context;
import android.content.res.ColorStateList;
import android.graphics.Outline;
import android.graphics.Typeface;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.StateListDrawable;
import android.os.Build;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewOutlineProvider;
import android.view.Window;
import android.view.WindowManager;
import android.view.animation.Interpolator;
import android.view.animation.PathInterpolator;
import android.widget.Button;
import android.widget.EditText;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import androidx.appcompat.app.AlertDialog;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import androidx.core.view.WindowInsetsControllerCompat;

import com.google.android.material.bottomsheet.BottomSheetBehavior;
import com.google.android.material.bottomsheet.BottomSheetDialog;

/**
 * Dragonfly OLED Cinema Design System (synthesizing ui-ux-pro-max + Emil Kowalski design engineering):
 * - True Android 5–15 Edge-to-Edge WindowInsets (status bar, display cutout, gesture bar, IME)
 * - OLED deep cinema palette with WCAG AA+ contrast & subtle 1px translucent hairlines
 * - Custom `--ease-out` cubic-bezier(0.23, 1, 0.32, 1) motion + instant `scale(0.97)` press response
 * - Eased multi-stop scrims (zero harsh black boxes), tabular numerals (`tnum`), tight heading tracking
 * - Clean single-line pill truncation & emoji-stripped compact site labels
 */
public final class Theme {
    // Iridescent Slate & Arctic Sapphire Dark Tokens (matching Dragonfly 3D Icon)
    public static final int BG_CANVAS = 0xFF080A0F;
    public static final int BG_SURFACE = 0xFF10141E;
    public static final int BG_ELEVATED = 0xFF171E2E;
    public static final int BG_CARD = 0xFF121723;
    public static final int BG_CARD_FOCUS = 0xFF1D2C47;
    public static final int BG_GLASS = 0xD60C101A;
    public static final int BG_PILL_SUBTLE = 0x16FFFFFF;
    public static final int BG_PILL_ACTIVE = 0x264A9EFF;

    public static final int ACCENT_AMBER = 0xFF4A9EFF;
    public static final int ACCENT_AMBER_SOFT = 0xFF7CC0FF;
    public static final int ACCENT_CYAN = 0xFF38D9C0;
    public static final int ACCENT_GREEN = 0xFF38D9C0;
    public static final int ACCENT_RED = 0xFFFB7185;

    public static final int TEXT_PRIMARY = 0xFFF2F5FA;
    public static final int TEXT_SECONDARY = 0xFFC5D0E2;
    public static final int TEXT_MUTED = 0xFF8A97B0;
    public static final int TEXT_ON_AMBER = 0xFF06111E;

    public static final int BORDER_HAIRLINE = 0x1AFFFFFF;
    public static final int BORDER_SUBTLE = 0x28FFFFFF;
    public static final int BORDER_ACTIVE = 0x884A9EFF;

    private static Interpolator sEaseOut;

    /** Emil Kowalski strong UI ease-out: cubic-bezier(0.23, 1, 0.32, 1) */
    public static Interpolator easeOut() {
        if (sEaseOut == null) {
            sEaseOut = new PathInterpolator(0.23f, 1f, 0.32f, 1f);
        }
        return sEaseOut;
    }

    private Theme() {
    }

    public static int dp(Context ctx, float dp) {
        return Math.round(TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, dp, ctx.getResources().getDisplayMetrics()));
    }

    public static int screenWidthDp(Context ctx) {
        return ctx.getResources().getConfiguration().screenWidthDp;
    }

    public static int screenHeightDp(Context ctx) {
        return ctx.getResources().getConfiguration().screenHeightDp;
    }

    public static boolean isTablet(Context ctx) {
        return ctx.getResources().getConfiguration().smallestScreenWidthDp >= 600;
    }

    /** Modern API 21-35 immersive fullscreen bars with transient swipe reveal. */
    public static void hideImmersiveBars(Activity activity) {
        if (activity == null || activity.getWindow() == null) return;
        WindowInsetsControllerCompat ctrl = WindowCompat.getInsetsController(
                activity.getWindow(), activity.getWindow().getDecorView());
        if (ctrl != null) {
            ctrl.setSystemBarsBehavior(WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            ctrl.hide(WindowInsetsCompat.Type.systemBars());
        }
    }

    /** Responsive poster wall columns: TV=5, Android Tablet=4..6, Phone=3. */
    public static int responsivePosterSpan(Context ctx) {
        if (dev.dragonfly.android.BuildConfig.IS_TV) return 5;
        int widthDp = screenWidthDp(ctx);
        if (widthDp >= 840) return 6;
        if (widthDp >= 600) return 4;
        return 3;
    }

    /** Responsive episode button columns: TV=6, Large Tablet=8, Tablet=6, Phone=4. */
    public static int responsiveEpisodeCols(Context ctx) {
        if (dev.dragonfly.android.BuildConfig.IS_TV) return 6;
        int widthDp = screenWidthDp(ctx);
        if (widthDp >= 900) return 8;
        if (widthDp >= 600) return 6;
        return 4;
    }

    /**
     * Enables modern Android 5–15 Edge-to-Edge with transparent system bars,
     * dark-mode light-colored icons, and shortEdges display cutout support.
     */
    public static void setupEdgeToEdge(Activity activity) {
        Window window = activity.getWindow();
        WindowCompat.setDecorFitsSystemWindows(window, false);
        window.setStatusBarColor(0x00000000);
        window.setNavigationBarColor(0x00000000);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            WindowManager.LayoutParams lp = window.getAttributes();
            lp.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            window.setAttributes(lp);
        }
        WindowInsetsControllerCompat ctrl = WindowCompat.getInsetsController(window, window.getDecorView());
        if (ctrl != null) {
            ctrl.setAppearanceLightStatusBars(false);
            ctrl.setAppearanceLightNavigationBars(false);
        }
    }

    private static void requestApplyInsetsWhenAttached(View view) {
        if (view.isAttachedToWindow()) {
            ViewCompat.requestApplyInsets(view);
        } else {
            view.addOnAttachStateChangeListener(new View.OnAttachStateChangeListener() {
                @Override
                public void onViewAttachedToWindow(View v) {
                    v.removeOnAttachStateChangeListener(this);
                    ViewCompat.requestApplyInsets(v);
                }

                @Override
                public void onViewDetachedFromWindow(View v) {
                }
            });
        }
    }

    private static int fallbackStatusBarHeightPx(Context ctx) {
        int resId = ctx.getResources().getIdentifier("status_bar_height", "dimen", "android");
        return resId > 0 ? ctx.getResources().getDimensionPixelSize(resId) : 0;
    }

    /** HIG-15: 5% TV overscan safe insets in dp (at least 48dp horizontal, 27dp vertical). */
    public static int tvSafeHDp(Context ctx) {
        if (!dev.dragonfly.android.BuildConfig.IS_TV) return 14;
        return Math.max(48, Math.round(screenWidthDp(ctx) * 0.05f));
    }

    public static int tvSafeVDp(Context ctx) {
        if (!dev.dragonfly.android.BuildConfig.IS_TV) return 10;
        return Math.max(27, Math.round(screenHeightDp(ctx) * 0.05f));
    }

    /** HIG-40: Converts raw exception / proxy / engine codes into user-facing cause + next step. */
    public static String humanizeError(String raw, String fallback) {
        if (raw == null || raw.trim().isEmpty()) {
            return fallback != null ? fallback : "操作失败，请稍后重试";
        }
        String t = raw.trim();
        String low = t.toLowerCase(java.util.Locale.ROOT);
        if (low.contains("timeout") || low.contains("timed out") || low.contains("sockettimeout")) {
            return "连接超时，请检查网络或切换线路后重试";
        }
        if (low.contains("unknownhost") || low.contains("dns") || low.contains("unreachable")
                || low.contains("connectexception") || low.contains("failed to connect")
                || low.contains("network")) {
            return "网络连接异常，请检查网络或代理设置后重试";
        }
        if (low.contains("ssl") || low.contains("tls") || low.contains("cert") || low.contains("handshake")) {
            return "安全连接握手失败，请检查系统时间或更换源";
        }
        if (low.contains("403") || low.contains("forbidden") || low.contains("401") || low.contains("unauthorized")) {
            return "该资源暂不可访问或需要重新授权";
        }
        if (low.contains("404") || low.contains("not found")) {
            return "资源地址已失效，请切换其他线路或片源";
        }
        if (low.contains("500") || low.contains("502") || low.contains("503") || low.contains("504")) {
            return "源站服务器暂时不可用，请稍后重试或切换站点";
        }
        if (low.contains("decoder") || low.contains("codec") || low.contains("unrecognized")
                || low.contains("source_error") || low.contains("playbackexception")) {
            return "视频格式或解码异常，请点击「播放器·解码」切换软解或外部播放器";
        }
        if (low.contains("json") || low.contains("parse") || low.contains("syntax") || low.contains("malformed")) {
            return "配置或数据格式无法识别，请确认地址有效后重试";
        }
        String safeFallback = (fallback != null && !fallback.trim().isEmpty())
                ? fallback.trim()
                : "请求未能完成，请切换线路或稍后重试";
        boolean looksTechnical = low.contains("exception") || low.contains("java.") || low.contains("androidx.")
                || low.contains("error") || low.contains("errno") || low.contains("failed")
                || low.contains("null") || low.contains("eof") || low.contains("127.0.0.1")
                || low.contains("localhost") || low.contains("http") || low.contains("://")
                || t.contains("{") || t.contains("}") || t.length() > 64;
        // HIG-40: Never pass arbitrary unlocalized/ASCII exception messages directly to users
        boolean hasCjk = false;
        for (int i = 0; i < t.length(); i++) {
            char ch = t.charAt(i);
            if (ch >= '\u4E00' && ch <= '\u9FFF') {
                hasCjk = true;
                break;
            }
        }
        if (looksTechnical || !hasCjk) {
            return safeFallback;
        }
        return t;
    }

    /** HIG-35: Applies horizontal systemBars + displayCutout + optional bottom IME insets to middle content. */
    public static void applyContentInsetsPadding(View view, int extraLeftDp, int extraTopDp, int extraRightDp, int extraBottomDp, boolean includeIme) {
        Context ctx = view.getContext();
        int l = dp(ctx, extraLeftDp);
        int t = dp(ctx, extraTopDp);
        int r = dp(ctx, extraRightDp);
        int b = dp(ctx, extraBottomDp);
        view.setPadding(l, t, r, b);
        int mask = WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout()
                | (includeIme ? WindowInsetsCompat.Type.ime() : 0);
        ViewCompat.setOnApplyWindowInsetsListener(view, (v, insets) -> {
            Insets sys = insets.getInsets(mask);
            int imeBottom = includeIme ? insets.getInsets(WindowInsetsCompat.Type.ime()).bottom : 0;
            v.setPadding(l + sys.left, t, r + sys.right, b + imeBottom);
            return insets;
        });
        requestApplyInsetsWhenAttached(view);
    }

    /** Adds status-bar + display-cutout top inset to a header container without compounding on re-dispatch. */
    public static void applyTopInsetPadding(View view, int extraLeftDp, int extraTopDp, int extraRightDp, int extraBottomDp) {
        Context ctx = view.getContext();
        int l = dp(ctx, extraLeftDp);
        int t = dp(ctx, extraTopDp);
        int r = dp(ctx, extraRightDp);
        int b = dp(ctx, extraBottomDp);
        view.setPadding(l, t, r, b);
        ViewCompat.setOnApplyWindowInsetsListener(view, (v, insets) -> {
            Insets sys = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            v.setPadding(l + sys.left, t + sys.top, r + sys.right, b);
            return insets;
        });
        requestApplyInsetsWhenAttached(view);
    }

    /** Adds navigation-bar + IME bottom inset to a bottom bar or scrolling container. */
    public static void applyBottomInsetPadding(View view, int extraLeftDp, int extraTopDp, int extraRightDp, int extraBottomDp, boolean includeIme) {
        Context ctx = view.getContext();
        int l = dp(ctx, extraLeftDp);
        int t = dp(ctx, extraTopDp);
        int r = dp(ctx, extraRightDp);
        int b = dp(ctx, extraBottomDp);
        view.setPadding(l, t, r, b);
        int mask = WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout()
                | (includeIme ? WindowInsetsCompat.Type.ime() : 0);
        ViewCompat.setOnApplyWindowInsetsListener(view, (v, insets) -> {
            Insets sys = insets.getInsets(mask);
            v.setPadding(l + sys.left, t, r + sys.right, b + sys.bottom);
            return insets;
        });
        requestApplyInsetsWhenAttached(view);
    }

    /** Adds full top+bottom+horizontal cutout/systemBar insets to a root container or drawer. */
    public static void applyAllInsetsPadding(View view, int extraLeftDp, int extraTopDp, int extraRightDp, int extraBottomDp) {
        Context ctx = view.getContext();
        int l = dp(ctx, extraLeftDp);
        int t = dp(ctx, extraTopDp);
        int r = dp(ctx, extraRightDp);
        int b = dp(ctx, extraBottomDp);
        view.setPadding(l, t, r, b);
        ViewCompat.setOnApplyWindowInsetsListener(view, (v, insets) -> {
            Insets sys = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            v.setPadding(l + sys.left, t + sys.top, r + sys.right, b + sys.bottom);
            return insets;
        });
        requestApplyInsetsWhenAttached(view);
    }

    /**
     * Binds a pure-height status-bar + display-cutout safe spacer View above a non-fullscreen
     * player stage so the Android status bar / punch-hole NEVER covers the top of the video frame.
     * Uses system status_bar_height only as initial pre-inset height, then strictly trusts real
     * WindowInsets (including 0 in split-screen / fullscreen).
     */
    public static void bindStatusBarSpacer(View spacer) {
        Context ctx = spacer.getContext();
        int fallback = dev.dragonfly.android.BuildConfig.IS_TV ? 0 : fallbackStatusBarHeightPx(ctx);
        ViewGroup.LayoutParams initLp = spacer.getLayoutParams();
        if (initLp != null && initLp.height != fallback) {
            initLp.height = fallback;
            spacer.setLayoutParams(initLp);
        }
        ViewCompat.setOnApplyWindowInsetsListener(spacer, (v, insets) -> {
            Insets sys = insets.getInsets(WindowInsetsCompat.Type.statusBars() | WindowInsetsCompat.Type.displayCutout());
            int h = Math.max(0, sys.top);
            ViewGroup.LayoutParams lp = v.getLayoutParams();
            if (lp != null && lp.height != h) {
                lp.height = h;
                v.setLayoutParams(lp);
            }
            return insets;
        });
        requestApplyInsetsWhenAttached(spacer);
    }

    /** Clips any view (such as ImageView/FrameLayout) cleanly to true smooth rounded corners. */
    public static void clipRounded(View view, float radiusDp) {
        final float rPx = dp(view.getContext(), radiusDp);
        view.setOutlineProvider(new ViewOutlineProvider() {
            @Override
            public void getOutline(View v, Outline outline) {
                outline.setRoundRect(0, 0, v.getWidth(), v.getHeight(), rPx);
            }
        });
        view.setClipToOutline(true);
    }

    /** Emil Kowalski instant tactile press response: scale(0.97) on ACTION_DOWN, ease-out snap back. */
    @SuppressLint("ClickableViewAccessibility")
    public static void attachPressFeedback(View view, float pressedScale) {
        view.setOnTouchListener((v, ev) -> {
            int action = ev.getActionMasked();
            if (action == MotionEvent.ACTION_DOWN) {
                v.animate().cancel();
                v.animate().scaleX(pressedScale).scaleY(pressedScale)
                        .setDuration(100).setInterpolator(easeOut()).start();
            } else if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                v.animate().cancel();
                v.animate().scaleX(1f).scaleY(1f)
                        .setDuration(160).setInterpolator(easeOut()).start();
                if (action == MotionEvent.ACTION_UP) {
                    float x = ev.getX();
                    float y = ev.getY();
                    if (x >= 0f && x <= v.getWidth() && y >= 0f && y <= v.getHeight()) {
                        v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP);
                    }
                }
            }
            return false;
        });
    }

    public static GradientDrawable roundedRect(int fill, int stroke, float strokeDp, float radiusDp, Context ctx) {
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadius(dp(ctx, radiusDp));
        if (strokeDp > 0f && stroke != 0) {
            gd.setStroke(Math.max(1, dp(ctx, strokeDp)), stroke);
        }
        return gd;
    }

    public static GradientDrawable topRoundedSheetBg(Context ctx, int fill, float radiusDp) {
        float r = dp(ctx, radiusDp);
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadii(new float[]{r, r, r, r, 0, 0, 0, 0});
        gd.setStroke(Math.max(1, dp(ctx, 0.5f)), BORDER_HAIRLINE);
        return gd;
    }

    /** Right-edge Side Inspector Sheet surface (Apple HIG landscape compact-height pattern). */
    public static GradientDrawable leftRoundedDrawerBg(Context ctx, int fill, int stroke, float radiusDp) {
        float r = dp(ctx, radiusDp);
        GradientDrawable gd = new GradientDrawable();
        gd.setColor(fill);
        gd.setCornerRadii(new float[]{r, r, 0, 0, 0, 0, r, r});
        if (stroke != 0) {
            gd.setStroke(Math.max(1, dp(ctx, 0.6f)), stroke);
        }
        return gd;
    }

    /** Apple HIG Inset Grouped List surface (calm hairline border, zero stacked card noise). */
    public static GradientDrawable insetGroupedBg(Context ctx) {
        return roundedRect(0xFF151C2A, 0x1AFFFFFF, 0.6f, 12f, ctx);
    }

    /** Multi-stop eased bottom scrim (avoids harsh rectangular edge on posters & player HUD). */
    public static GradientDrawable easedScrimBottom() {
        GradientDrawable gd = new GradientDrawable(
                GradientDrawable.Orientation.TOP_BOTTOM,
                new int[]{0x0007090F, 0x1607090F, 0x5207090F, 0xB807090F, 0xE607090F});
        gd.setShape(GradientDrawable.RECTANGLE);
        return gd;
    }

    /** Multi-stop eased top scrim for fullscreen player & preview headers. */
    public static GradientDrawable easedScrimTop() {
        GradientDrawable gd = new GradientDrawable(
                GradientDrawable.Orientation.TOP_BOTTOM,
                new int[]{0xE007090F, 0xA807090F, 0x4507090F, 0x0007090F});
        gd.setShape(GradientDrawable.RECTANGLE);
        return gd;
    }

    public static StateListDrawable focusableCardBg(Context ctx, int normalFill, boolean active, float radiusDp) {
        StateListDrawable sld = new StateListDrawable();
        GradientDrawable focused = roundedRect(active ? 0xFF162742 : BG_CARD_FOCUS, 0xFFFFFFFF, 2f, radiusDp, ctx);
        GradientDrawable pressed = roundedRect(0xFF1F2D45, ACCENT_AMBER, 1.2f, radiusDp, ctx);
        GradientDrawable normal = roundedRect(
                active ? BG_PILL_ACTIVE : normalFill,
                active ? BORDER_ACTIVE : BORDER_HAIRLINE,
                active ? 1f : 0.75f,
                radiusDp,
                ctx
        );
        sld.addState(new int[]{android.R.attr.state_focused}, focused);
        sld.addState(new int[]{android.R.attr.state_pressed}, pressed);
        sld.addState(new int[]{}, normal);
        return sld;
    }

    public static StateListDrawable posterFocusOverlay(Context ctx, float radiusDp) {
        StateListDrawable sld = new StateListDrawable();
        sld.addState(new int[]{android.R.attr.state_focused},
                roundedRect(0x00000000, 0xFFFFFFFF, 2.5f, radiusDp, ctx));
        sld.addState(new int[]{android.R.attr.state_pressed},
                roundedRect(0x18FFFFFF, ACCENT_AMBER, 1.2f, radiusDp, ctx));
        sld.addState(new int[]{},
                roundedRect(0x00000000, BORDER_HAIRLINE, 0.6f, radiusDp, ctx));
        return sld;
    }

    public static StateListDrawable primaryButtonBg(Context ctx, float radiusDp) {
        StateListDrawable sld = new StateListDrawable();
        sld.addState(new int[]{android.R.attr.state_focused},
                roundedRect(ACCENT_AMBER_SOFT, 0xFFFFFFFF, 2f, radiusDp, ctx));
        sld.addState(new int[]{android.R.attr.state_pressed},
                roundedRect(0xFF2B7CE9, ACCENT_AMBER_SOFT, 1f, radiusDp, ctx));
        sld.addState(new int[]{},
                roundedRect(ACCENT_AMBER, 0, 0f, radiusDp, ctx));
        return sld;
    }

    public static Button makeChipButton(Context ctx, String label, boolean active) {
        Button b = new Button(ctx);
        b.setAllCaps(false);
        b.setText(label);
        b.setTextSize(13f);
        b.setSingleLine(true);
        b.setEllipsize(TextUtils.TruncateAt.END);
        b.setGravity(Gravity.CENTER);
        b.setFocusable(true);
        b.setFocusableInTouchMode(false);
        b.setIncludeFontPadding(false);
        b.setStateListAnimator(null);
        int ph = dp(ctx, 13);
        int pv = dp(ctx, 8);
        b.setPadding(ph, pv, ph, pv);
        int minH = dp(ctx, dev.dragonfly.android.BuildConfig.IS_TV ? 42 : 48);
        b.setMinHeight(minH);
        b.setMinimumHeight(minH);
        b.setMinWidth(0);
        b.setMinimumWidth(0);
        styleChip(ctx, b, active);
        attachPressFeedback(b, 0.97f);
        return b;
    }

    public static void styleChip(Context ctx, Button b, boolean active) {
        b.setSelected(active);
        b.setBackground(focusableCardBg(ctx, BG_PILL_SUBTLE, active, 18f));
        b.setTextColor(active ? ACCENT_AMBER : TEXT_SECONDARY);
        b.setTypeface(active ? Typeface.DEFAULT_BOLD : Typeface.DEFAULT);
    }

    public static Button makePrimaryButton(Context ctx, String label) {
        Button b = new Button(ctx);
        b.setAllCaps(false);
        b.setText(label);
        b.setTextSize(14f);
        b.setSingleLine(true);
        b.setEllipsize(TextUtils.TruncateAt.END);
        b.setTypeface(Typeface.DEFAULT_BOLD);
        b.setTextColor(TEXT_ON_AMBER);
        b.setBackground(primaryButtonBg(ctx, 22f));
        b.setFocusable(true);
        b.setIncludeFontPadding(false);
        b.setStateListAnimator(null);
        int ph = dp(ctx, 18);
        int pv = dp(ctx, 10);
        b.setPadding(ph, pv, ph, pv);
        int minH = dp(ctx, dev.dragonfly.android.BuildConfig.IS_TV ? 44 : 48);
        b.setMinHeight(minH);
        b.setMinimumHeight(minH);
        attachPressFeedback(b, 0.97f);
        return b;
    }

    /** Crisp translucent icon-only circular/pill button (48x48dp touch target on mobile, HIG-34). */
    public static ImageView makeIconButton(Context ctx, Icons.Name icon, int iconColor, int bgFill, String contentDesc) {
        ImageView iv = new ImageView(ctx);
        iv.setImageDrawable(Icons.of(ctx, icon, 19f, iconColor));
        iv.setScaleType(ImageView.ScaleType.CENTER);
        iv.setBackground(focusableCardBg(ctx, bgFill, false, 24f));
        iv.setFocusable(true);
        iv.setClickable(true);
        iv.setContentDescription(contentDesc);
        int minSize = dp(ctx, dev.dragonfly.android.BuildConfig.IS_TV ? 42 : 48);
        iv.setMinimumWidth(minSize);
        iv.setMinimumHeight(minSize);
        int pad = dp(ctx, dev.dragonfly.android.BuildConfig.IS_TV ? 9 : 12);
        iv.setPadding(pad, pad, pad, pad);
        attachPressFeedback(iv, 0.93f);
        return iv;
    }

    /** Sleek pill button combining a leading vector icon + single-line truncated label + optional trailing icon. */
    public static LinearLayout makeIconPill(Context ctx, Icons.Name leftIcon, String label, Icons.Name rightIcon, boolean active) {
        return makeIconPill(ctx, leftIcon, label, rightIcon, active, false);
    }

    public static LinearLayout makeIconPill(Context ctx, Icons.Name leftIcon, String label, Icons.Name rightIcon, boolean active, boolean flexLabel) {
        LinearLayout pill = new LinearLayout(ctx);
        pill.setOrientation(LinearLayout.HORIZONTAL);
        pill.setGravity(Gravity.CENTER_VERTICAL);
        pill.setFocusable(true);
        pill.setClickable(true);
        pill.setBackground(focusableCardBg(ctx, BG_PILL_SUBTLE, active, 20f));
        pill.setSelected(active);
        pill.setPadding(dp(ctx, 12), dp(ctx, 9), dp(ctx, 10), dp(ctx, 9));
        pill.setMinimumHeight(dp(ctx, dev.dragonfly.android.BuildConfig.IS_TV ? 42 : 48));

        int fg = active ? ACCENT_AMBER : TEXT_PRIMARY;
        if (leftIcon != null) {
            ImageView li = new ImageView(ctx);
            li.setImageDrawable(Icons.of(ctx, leftIcon, 16f, fg));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(dp(ctx, 16), dp(ctx, 16));
            lp.rightMargin = dp(ctx, 6);
            pill.addView(li, lp);
        }

        TextView tv = new TextView(ctx);
        tv.setText(label);
        tv.setTextColor(fg);
        tv.setTextSize(13.5f);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        tv.setSingleLine(true);
        tv.setEllipsize(TextUtils.TruncateAt.END);
        tv.setIncludeFontPadding(false);
        tv.setTag("pill_label");
        LinearLayout.LayoutParams tvLp = flexLabel
                ? new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                : new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        pill.addView(tv, tvLp);

        if (rightIcon != null) {
            ImageView ri = new ImageView(ctx);
            ri.setImageDrawable(Icons.of(ctx, rightIcon, 15f, active ? ACCENT_AMBER : TEXT_MUTED));
            LinearLayout.LayoutParams rp = new LinearLayout.LayoutParams(dp(ctx, 15), dp(ctx, 15));
            rp.leftMargin = dp(ctx, 4);
            pill.addView(ri, rp);
        }
        attachPressFeedback(pill, 0.97f);
        return pill;
    }

    public static EditText makeInput(Context ctx, String hint) {
        EditText et = new EditText(ctx);
        et.setHint(hint);
        et.setHintTextColor(TEXT_MUTED);
        et.setTextColor(TEXT_PRIMARY);
        et.setTextSize(15f);
        et.setSingleLine(true);
        et.setBackground(roundedRect(BG_ELEVATED, BORDER_SUBTLE, 0.8f, 12f, ctx));
        int ph = dp(ctx, 14);
        int pv = dp(ctx, 10);
        et.setPadding(ph, pv, ph, pv);
        et.setMinHeight(dp(ctx, 48));
        return et;
    }

    /** HIG-54: Masked password-style input for secrets (Cloud cookies / Tokens / Bridge PIN). */
    public static EditText makeSecretInput(Context ctx, String hint) {
        EditText et = makeInput(ctx, hint);
        et.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD);
        et.setTypeface(Typeface.DEFAULT);
        return et;
    }

    public static TextView makeTitle(Context ctx, String text, float sp) {
        TextView tv = new TextView(ctx);
        tv.setText(text);
        tv.setTextColor(TEXT_PRIMARY);
        tv.setTextSize(sp);
        tv.setTypeface(Typeface.DEFAULT_BOLD);
        if (sp >= 17f) {
            tv.setLetterSpacing(-0.02f);
        }
        return tv;
    }

    public static TextView makeMuted(Context ctx, String text, float sp) {
        TextView tv = new TextView(ctx);
        tv.setText(text);
        tv.setTextColor(TEXT_MUTED);
        tv.setTextSize(sp);
        return tv;
    }

    /** Prevents horizontal layout jitter on timers, clocks, ratings, and live counters. */
    public static void applyTabularNums(TextView tv) {
        tv.setFontFeatureSettings("tnum");
    }

    public static void applyFocusScale(View v, float scale) {
        v.setOnFocusChangeListener((view, hasFocus) -> {
            view.animate().cancel();
            view.animate()
                    .scaleX(hasFocus ? scale : 1.0f)
                    .scaleY(hasFocus ? scale : 1.0f)
                    .setDuration(110)
                    .setInterpolator(easeOut())
                    .start();
        });
    }

    /** LinearLayout that caps its height dynamically so BottomSheets never overflow landscape or IME. */
    private static final class MaxHeightLinearLayout extends LinearLayout {
        private int maxHeightPx;

        MaxHeightLinearLayout(Context ctx, int initialMaxHeightPx) {
            super(ctx);
            this.maxHeightPx = initialMaxHeightPx;
        }

        void setMaxHeightPx(int px) {
            if (px > 0 && px != maxHeightPx) {
                maxHeightPx = px;
                requestLayout();
            }
        }

        @Override
        protected void onMeasure(int widthMeasureSpec, int heightMeasureSpec) {
            int spec = MeasureSpec.makeMeasureSpec(maxHeightPx, MeasureSpec.AT_MOST);
            super.onMeasure(widthMeasureSpec, spec);
        }
    }

    /**
     * Builds a sleek dark OLED Mobile BottomSheetDialog with drag handle, 40dp close target,
     * dynamic viewport + IME max-height clamping, and landscape/tablet width bounds.
     */
    public static BottomSheetDialog makeDarkSheet(Context ctx, String title, View content) {
        return makeDarkSheet(ctx, title, null, content, null);
    }

    /**
     * Structured Apple HIG Sheet: pinned top (e.g. search bar) + flexible scrollable middle +
     * pinned footer (e.g. Reset/Apply or Save) that NEVER get clipped on landscape phones or with IME open.
     */
    public static BottomSheetDialog makeDarkSheet(
            Context ctx,
            String title,
            View pinnedTop,
            View flexScrollBody,
            View pinnedFooter) {
        BottomSheetDialog dialog = new BottomSheetDialog(ctx, dev.dragonfly.android.R.style.Theme_Dragonfly_BottomSheet);
        if (dialog.getWindow() != null) {
            dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING);
        }
        boolean wide = isTablet(ctx) || screenWidthDp(ctx) >= 540;
        int screenH = ctx.getResources().getDisplayMetrics().heightPixels;
        MaxHeightLinearLayout sheet = new MaxHeightLinearLayout(ctx, Math.round(screenH * 0.86f));
        sheet.setOrientation(LinearLayout.VERTICAL);
        sheet.setBackground(topRoundedSheetBg(ctx, BG_SURFACE, 20f));

        int padL = dp(ctx, 16);
        int padT = dp(ctx, wide ? 8 : 10);
        int padR = dp(ctx, 16);
        int padB = dp(ctx, wide ? 12 : 16);
        sheet.setPadding(padL, padT, padR, padB);
        ViewCompat.setOnApplyWindowInsetsListener(sheet, (v, insets) -> {
            Insets sys = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsetsCompat.Type.ime());
            int bottomInset = Math.max(sys.bottom, ime.bottom);
            v.setPadding(padL + sys.left, padT, padR + sys.right, padB + bottomInset);
            int curScreenH = ctx.getResources().getDisplayMetrics().heightPixels;
            int avail = Math.max(dp(ctx, 220), Math.round((curScreenH - sys.top) * 0.90f));
            sheet.setMaxHeightPx(avail);
            return insets;
        });
        requestApplyInsetsWhenAttached(sheet);

        // Drag handle pill
        View handle = new View(ctx);
        handle.setBackground(roundedRect(0x38FFFFFF, 0, 0f, 3f, ctx));
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(dp(ctx, 36), dp(ctx, 4));
        hlp.gravity = Gravity.CENTER_HORIZONTAL;
        hlp.bottomMargin = dp(ctx, wide ? 6 : 10);
        sheet.addView(handle, hlp);

        // Title + 40dp Close target row
        LinearLayout header = new LinearLayout(ctx);
        header.setOrientation(LinearLayout.HORIZONTAL);
        header.setGravity(Gravity.CENTER_VERTICAL);
        TextView tv = makeTitle(ctx, title, wide ? 15.5f : 16.5f);
        tv.setSingleLine(true);
        tv.setEllipsize(TextUtils.TruncateAt.END);
        header.addView(tv, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        ImageView closeBtn = makeIconButton(ctx, Icons.Name.CLOSE, TEXT_MUTED, BG_PILL_SUBTLE, "关闭");
        closeBtn.setOnClickListener(v -> dialog.dismiss());
        int closePx = dp(ctx, 40);
        header.addView(closeBtn, new LinearLayout.LayoutParams(closePx, closePx));
        LinearLayout.LayoutParams hdrLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        hdrLp.bottomMargin = dp(ctx, wide ? 6 : 8);
        sheet.addView(header, hdrLp);

        if (pinnedTop != null) {
            LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            tlp.bottomMargin = dp(ctx, 8);
            sheet.addView(pinnedTop, tlp);
        }

        if (flexScrollBody != null) {
            LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
            sheet.addView(flexScrollBody, blp);
        }

        if (pinnedFooter != null) {
            LinearLayout.LayoutParams flp = new LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            flp.topMargin = dp(ctx, 10);
            sheet.addView(pinnedFooter, flp);
        }

        dialog.setContentView(sheet);
        dialog.getBehavior().setState(BottomSheetBehavior.STATE_EXPANDED);
        dialog.getBehavior().setSkipCollapsed(true);
        if (wide) {
            dialog.getBehavior().setMaxWidth(dp(ctx, isTablet(ctx) ? 540 : 480));
        }
        return dialog;
    }

    /** Dark OLED-themed AlertDialog builder (safe for TV D-Pad and confirmations). */
    public static AlertDialog.Builder makeDarkAlert(Context ctx) {
        return new AlertDialog.Builder(ctx, dev.dragonfly.android.R.style.Theme_Dragonfly_Dialog);
    }

    /**
     * Strips leading/decorative emojis & excessive delimiters from noisy TVBox site names
     * (e.g. "👽玩偶哥哥┃4K弹幕" -> "玩偶哥哥") for compact, calm poster pill badges.
     */
    public static String cleanCompactSiteLabel(String raw) {
        if (raw == null) return "";
        StringBuilder sb = new StringBuilder();
        int i = 0;
        while (i < raw.length()) {
            int cp = raw.codePointAt(i);
            int charCount = Character.charCount(cp);
            int type = Character.getType(cp);
            boolean isDelimiter = (cp == '|' || cp == '┃' || cp == '│' || cp == '｜' || cp == '/' || cp == '·');
            boolean isEmojiLike = !isDelimiter && ((cp >= 0x1F000)
                    || (cp >= 0x2600 && cp <= 0x27BF)
                    || (cp >= 0xFE00 && cp <= 0xFE0F)
                    || type == Character.OTHER_SYMBOL
                    || type == Character.SURROGATE);
            if (!isEmojiLike) {
                sb.appendCodePoint(cp);
            }
            i += charCount;
        }
        String s = sb.toString().trim();
        // If site name has separator like "玩偶哥哥 | 4K 弹幕" or "玩偶哥哥┃4K", keep the clean primary name
        String[] parts = s.split("[|┃│｜/·]");
        if (parts.length > 0 && !parts[0].trim().isEmpty()) {
            s = parts[0].trim();
        }
        if (s.isEmpty()) return raw.trim();
        return s.length() > 8 ? s.substring(0, 8) : s;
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
