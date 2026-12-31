package dev.dragonfly.android.player;

import android.app.ActivityManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.util.TypedValue;
import android.view.ViewGroup;
import android.widget.FrameLayout;
import android.widget.TextView;
import android.widget.Toast;

import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.Format;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.TrackSelectionOverride;
import androidx.media3.common.TrackSelectionParameters;
import androidx.media3.common.Tracks;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.DefaultDataSource;
import androidx.media3.datasource.okhttp.OkHttpDataSource;
import androidx.media3.exoplayer.DefaultLoadControl;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;
import androidx.media3.ui.CaptionStyleCompat;
import androidx.media3.ui.SubtitleView;

import io.github.anilbeesetti.nextlib.media3ext.ffdecoder.NextRenderersFactory;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.ui.Theme;

/**
 * Factory and helper for Dragonfly Android playback engines:
 * - Engine selector: Media3 (ExoPlayer + NextLib FFmpeg), Android System MediaPlayer, External Player
 * - Decoder selector: Auto (HW + FFmpeg fallback), HW-Only (MediaCodec), FFmpeg SW-Prefer
 * - Full Embedded + External Subtitle management (SRT / ASS / SSA / WebVTT / TTML / PGS / local SAF)
 * - DefaultDataSource wrapping OkHttpDataSource so both custom-header HTTP streams and local `content://`
 *   / `file://` external subtitle files work seamlessly.
 */
public final class ExoPlayerHolder {
    public static final float MIN_PIP_ASPECT_RATIO = 100f / 239f;
    public static final float MAX_PIP_ASPECT_RATIO = 239f / 100f;
    private static final String PREFS_NAME = "dragonfly_player_prefs";
    private static final String KEY_ENGINE = "player_engine";
    private static final String KEY_DECODER = "decoder_mode";
    private static final String KEY_SUB_SIZE = "subtitle_size_preset";
    private static final String KEY_SUB_FONT = "subtitle_font_family";
    private static final String KEY_SUB_BOLD = "subtitle_font_bold";
    private static final String KEY_SUB_COLOR = "subtitle_color_preset";
    private static final String KEY_SUB_EDGE = "subtitle_edge_style";
    private static final String KEY_SUB_BG = "subtitle_bg_style";
    private static final String KEY_SUB_POS = "subtitle_pos_preset";
    private static final String KEY_AUTO_PIP = "auto_pip_enabled";
    private static final String KEY_BACKGROUND_PLAYBACK = "background_playback_enabled";
    private static final String KEY_LEAVE_BEHAVIOR = "leave_behavior";
    private static final String KEY_LIVE_AUTO_PLAY = "live_auto_play";

    /** Playback engine choices. */
    public static final int ENGINE_EXO = 0;
    public static final int ENGINE_SYSTEM = 1;
    public static final int ENGINE_EXTERNAL = 2;

    /** Media3 decoder choices. */
    public static final int DECODER_AUTO = 0;
    public static final int DECODER_HW_ONLY = 1;
    public static final int DECODER_FFMPEG_PREFER = 2;

    public static final int LEAVE_AUTO_PIP = 0;
    public static final int LEAVE_BACKGROUND_AUDIO = 1;
    public static final int LEAVE_PAUSE = 2;

    /** Subtitle size presets: 0=Small, 1=Normal, 2=Large, 3=XL. */
    public static final int SUB_SIZE_SMALL = 0;
    public static final int SUB_SIZE_NORMAL = 1;
    public static final int SUB_SIZE_LARGE = 2;
    public static final int SUB_SIZE_XL = 3;

    /** Rich persisted subtitle typography, color, edge, background & placement configuration. */
    public static final class SubtitleStyle {
        public static final int[] COLOR_PALETTE = new int[]{
                0xFFF8FAFC, // 象牙白
                0xFFFFE066, // 暖黄
                0xFF7DD3FC, // 天青
                0xFF86EFAC, // 淡绿
                0xFFFBCFE8  // 浅粉
        };
        public static final String[] COLOR_LABELS = new String[]{"白", "暖黄", "天青", "淡绿", "浅粉"};
        public static final String[] FONT_LABELS = new String[]{"无衬线", "宋体", "等宽"};
        public static final String[] EDGE_LABELS = new String[]{"阴影", "描边", "无"};
        public static final String[] BG_LABELS = new String[]{"透明", "半透", "深底"};
        public static final String[] POS_LABELS = new String[]{"偏低", "标准", "偏高"};

        public int sizePreset = SUB_SIZE_NORMAL;
        public int fontFamily = 0;      // 0=SANS_SERIF, 1=SERIF, 2=MONOSPACE
        public boolean bold = true;
        public int colorPreset = 0;     // index into COLOR_PALETTE
        public int edgeStyle = 0;       // 0=DROP_SHADOW, 1=OUTLINE, 2=NONE
        public int bgStyle = 1;         // 0=transparent, 1=translucent, 2=dark
        public int positionPreset = 1;  // 0=low, 1=standard, 2=high

        public int textColor() {
            return COLOR_PALETTE[Math.max(0, Math.min(COLOR_PALETTE.length - 1, colorPreset))];
        }

        public int backgroundColor() {
            if (bgStyle == 0) return Color.TRANSPARENT;
            if (bgStyle == 2) return 0xD905070D;
            return 0x9A080B12;
        }

        public Typeface typeface() {
            Typeface base;
            if (fontFamily == 1) base = Typeface.SERIF;
            else if (fontFamily == 2) base = Typeface.MONOSPACE;
            else base = Typeface.SANS_SERIF;
            return Typeface.create(base, bold ? Typeface.BOLD : Typeface.NORMAL);
        }

        public float textSizeSp(boolean isTv) {
            if (sizePreset == SUB_SIZE_SMALL) return isTv ? 20f : 14.5f;
            if (sizePreset == SUB_SIZE_LARGE) return isTv ? 30f : 22f;
            if (sizePreset == SUB_SIZE_XL) return isTv ? 36f : 26f;
            return isTv ? 25f : 18f;
        }

        public float bottomFraction() {
            if (positionPreset == 0) return 0.04f;
            if (positionPreset == 2) return 0.16f;
            return 0.08f;
        }

        public int bottomMarginDp(boolean isTv) {
            if (positionPreset == 0) return isTv ? 22 : 16;
            if (positionPreset == 2) return isTv ? 84 : 68;
            return isTv ? 48 : 36;
        }

        public int captionEdgeType() {
            if (edgeStyle == 1) return CaptionStyleCompat.EDGE_TYPE_OUTLINE;
            if (edgeStyle == 2) return CaptionStyleCompat.EDGE_TYPE_NONE;
            return CaptionStyleCompat.EDGE_TYPE_DROP_SHADOW;
        }

        public SubtitleStyle copy() {
            SubtitleStyle c = new SubtitleStyle();
            c.sizePreset = sizePreset;
            c.fontFamily = fontFamily;
            c.bold = bold;
            c.colorPreset = colorPreset;
            c.edgeStyle = edgeStyle;
            c.bgStyle = bgStyle;
            c.positionPreset = positionPreset;
            return c;
        }
    }

    /** Represents one selectable embedded or external subtitle track inside Media3. */
    public static final class SubtitleTrackOption {
        public final int groupIndex;
        public final int trackIndex;
        public final String label;
        public final String detail;
        public final String codecTag;
        public final boolean external;
        public final boolean selected;
        public final boolean chinesePreferred;

        public SubtitleTrackOption(
                int groupIndex,
                int trackIndex,
                String label,
                String detail,
                String codecTag,
                boolean external,
                boolean selected,
                boolean chinesePreferred) {
            this.groupIndex = groupIndex;
            this.trackIndex = trackIndex;
            this.label = label;
            this.detail = detail;
            this.codecTag = codecTag;
            this.external = external;
            this.selected = selected;
            this.chinesePreferred = chinesePreferred;
        }
    }

    public static final class AudioTrackOption {
        public final int groupIndex;
        public final int trackIndex;
        public final String label;
        public final String detail;
        public final boolean selected;
        public final boolean chinesePreferred;

        AudioTrackOption(int groupIndex, int trackIndex, String label, String detail,
                         boolean selected, boolean chinesePreferred) {
            this.groupIndex = groupIndex;
            this.trackIndex = trackIndex;
            this.label = label;
            this.detail = detail;
            this.selected = selected;
            this.chinesePreferred = chinesePreferred;
        }
    }

    private ExoPlayerHolder() {
    }

    /** Clamps a video aspect ratio to the Android PiP contract shared by VOD and Live. */
    public static float clampPipAspectRatio(float ratio) {
        if (Float.isNaN(ratio) || Float.isInfinite(ratio) || ratio <= 0f) {
            return 16f / 9f;
        }
        return Math.max(MIN_PIP_ASPECT_RATIO, Math.min(MAX_PIP_ASPECT_RATIO, ratio));
    }

    public static boolean isValidPipAspectRatio(float ratio) {
        return !Float.isNaN(ratio) && !Float.isInfinite(ratio)
                && ratio >= MIN_PIP_ASPECT_RATIO && ratio <= MAX_PIP_ASPECT_RATIO;
    }

    public static int loadPreferredEngine(Context ctx) {
        if (ctx == null) return ENGINE_EXO;
        int v = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getInt(KEY_ENGINE, ENGINE_EXO);
        return (v == ENGINE_SYSTEM) ? ENGINE_SYSTEM : ENGINE_EXO;
    }

    public static void savePreferredEngine(Context ctx, int engine) {
        if (ctx == null || engine == ENGINE_EXTERNAL) return;
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit().putInt(KEY_ENGINE, engine == ENGINE_SYSTEM ? ENGINE_SYSTEM : ENGINE_EXO).apply();
    }

    public static int loadPreferredDecoder(Context ctx) {
        if (ctx == null) return DECODER_AUTO;
        int v = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getInt(KEY_DECODER, DECODER_AUTO);
        if (v == DECODER_HW_ONLY || v == DECODER_FFMPEG_PREFER) return v;
        return DECODER_AUTO;
    }

    public static void savePreferredDecoder(Context ctx, int decoder) {
        if (ctx == null) return;
        int safe = (decoder == DECODER_HW_ONLY || decoder == DECODER_FFMPEG_PREFER) ? decoder : DECODER_AUTO;
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit().putInt(KEY_DECODER, safe).apply();
    }

    public static int loadSubtitleSizePreset(Context ctx) {
        if (ctx == null) return SUB_SIZE_NORMAL;
        int v = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).getInt(KEY_SUB_SIZE, SUB_SIZE_NORMAL);
        return Math.max(SUB_SIZE_SMALL, Math.min(SUB_SIZE_XL, v));
    }

    public static void saveSubtitleSizePreset(Context ctx, int preset) {
        if (ctx == null) return;
        int safe = Math.max(SUB_SIZE_SMALL, Math.min(SUB_SIZE_XL, preset));
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit().putInt(KEY_SUB_SIZE, safe).apply();
    }

    public static SubtitleStyle loadSubtitleStyle(Context ctx) {
        SubtitleStyle s = new SubtitleStyle();
        if (ctx == null) return s;
        SharedPreferences sp = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        s.sizePreset = Math.max(SUB_SIZE_SMALL, Math.min(SUB_SIZE_XL, sp.getInt(KEY_SUB_SIZE, SUB_SIZE_NORMAL)));
        s.fontFamily = Math.max(0, Math.min(2, sp.getInt(KEY_SUB_FONT, 0)));
        s.bold = sp.getBoolean(KEY_SUB_BOLD, true);
        s.colorPreset = Math.max(0, Math.min(SubtitleStyle.COLOR_PALETTE.length - 1, sp.getInt(KEY_SUB_COLOR, 0)));
        s.edgeStyle = Math.max(0, Math.min(2, sp.getInt(KEY_SUB_EDGE, 0)));
        s.bgStyle = Math.max(0, Math.min(2, sp.getInt(KEY_SUB_BG, 1)));
        s.positionPreset = Math.max(0, Math.min(2, sp.getInt(KEY_SUB_POS, 1)));
        return s;
    }

    public static void saveSubtitleStyle(Context ctx, SubtitleStyle style) {
        if (ctx == null || style == null) return;
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
                .putInt(KEY_SUB_SIZE, Math.max(SUB_SIZE_SMALL, Math.min(SUB_SIZE_XL, style.sizePreset)))
                .putInt(KEY_SUB_FONT, Math.max(0, Math.min(2, style.fontFamily)))
                .putBoolean(KEY_SUB_BOLD, style.bold)
                .putInt(KEY_SUB_COLOR, Math.max(0, Math.min(SubtitleStyle.COLOR_PALETTE.length - 1, style.colorPreset)))
                .putInt(KEY_SUB_EDGE, Math.max(0, Math.min(2, style.edgeStyle)))
                .putInt(KEY_SUB_BG, Math.max(0, Math.min(2, style.bgStyle)))
                .putInt(KEY_SUB_POS, Math.max(0, Math.min(2, style.positionPreset)))
                .apply();
    }

    public static boolean loadAutoPipEnabled(Context ctx) {
        if (ctx == null) return true;
        return loadLeaveBehavior(ctx) == LEAVE_AUTO_PIP;
    }

    public static void saveAutoPipEnabled(Context ctx, boolean enabled) {
        if (ctx == null) return;
        if (enabled) {
            saveLeaveBehavior(ctx, LEAVE_AUTO_PIP);
        } else {
            SharedPreferences sp = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
            saveLeaveBehavior(ctx, sp.getBoolean(KEY_BACKGROUND_PLAYBACK, false)
                    ? LEAVE_BACKGROUND_AUDIO : LEAVE_PAUSE);
        }
    }

    public static boolean loadBackgroundPlaybackEnabled(Context ctx) {
        if (ctx == null) return false;
        return loadLeaveBehavior(ctx) == LEAVE_BACKGROUND_AUDIO;
    }

    public static void saveBackgroundPlaybackEnabled(Context ctx, boolean enabled) {
        if (ctx == null) return;
        saveLeaveBehavior(ctx, enabled ? LEAVE_BACKGROUND_AUDIO : LEAVE_PAUSE);
    }

    public static int loadLeaveBehavior(Context ctx) {
        if (ctx == null) return LEAVE_AUTO_PIP;
        SharedPreferences sp = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE);
        java.util.Map<String, ?> prefs = sp.getAll();
        Object current = prefs.get(KEY_LEAVE_BEHAVIOR);
        if (current instanceof Integer && (int) current == PlaybackUiPolicy.normalizeLeaveBehavior((int) current)) {
            return (int) current;
        }
        int migrated = PlaybackUiPolicy.migrateLeave(prefs.get(KEY_AUTO_PIP), prefs.get(KEY_BACKGROUND_PLAYBACK));
        saveLeaveBehavior(ctx, migrated);
        return migrated;
    }

    public static void saveLeaveBehavior(Context ctx, int behavior) {
        if (ctx == null) return;
        int safe = behavior == LEAVE_BACKGROUND_AUDIO || behavior == LEAVE_PAUSE
                ? behavior : LEAVE_AUTO_PIP;
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
                .putInt(KEY_LEAVE_BEHAVIOR, safe)
                .putBoolean(KEY_AUTO_PIP, safe == LEAVE_AUTO_PIP)
                .putBoolean(KEY_BACKGROUND_PLAYBACK, safe == LEAVE_BACKGROUND_AUDIO)
                .apply();
    }

    public static boolean loadLiveAutoPlay(Context ctx) {
        if (ctx == null) return true;
        return ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(KEY_LIVE_AUTO_PLAY, true);
    }

    public static void saveLiveAutoPlay(Context ctx, boolean enabled) {
        if (ctx == null) return;
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit().putBoolean(KEY_LIVE_AUTO_PLAY, enabled).apply();
    }

    public static String engineLabel(int engine) {
        if (engine == ENGINE_SYSTEM) return "系统原生";
        if (engine == ENGINE_EXTERNAL) return "外部播放";
        return "Media3";
    }

    public static String decoderLabel(int mode) {
        if (mode == DECODER_FFMPEG_PREFER) return "FFmpeg软解";
        if (mode == DECODER_HW_ONLY) return "纯硬解";
        return "智能硬解";
    }

    public static String engineAndDecoderBadge(int engine, int decoderMode) {
        if (engine == ENGINE_SYSTEM) return "系统原生";
        return "Media3 · " + decoderLabel(decoderMode);
    }

    public static String subtitleSizeLabel(int preset) {
        if (preset == SUB_SIZE_SMALL) return "小";
        if (preset == SUB_SIZE_LARGE) return "大";
        if (preset == SUB_SIZE_XL) return "超大";
        return "标准";
    }

    public static boolean isDecoderError(PlaybackException error) {
        if (error == null) return false;
        int c = error.errorCode;
        return (c >= PlaybackException.ERROR_CODE_DECODER_INIT_FAILED
                && c <= PlaybackException.ERROR_CODE_DECODING_FORMAT_UNSUPPORTED)
                || (c >= PlaybackException.ERROR_CODE_AUDIO_TRACK_INIT_FAILED
                && c <= PlaybackException.ERROR_CODE_AUDIO_TRACK_OFFLOAD_INIT_FAILED)
                || (c >= PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED
                && c <= PlaybackException.ERROR_CODE_PARSING_MANIFEST_UNSUPPORTED);
    }

    @OptIn(markerClass = UnstableApi.class)
    public static ExoPlayer create(Context context, Map<String, String> headers) {
        return create(context, headers, DECODER_AUTO);
    }

    @OptIn(markerClass = UnstableApi.class)
    public static ExoPlayer create(Context context, Map<String, String> headers, int decoderMode) {
        Context appCtx = context != null ? context.getApplicationContext() : null;
        Context safeCtx = appCtx != null ? appCtx : context;

        Map<String, String> effective = new HashMap<>();
        boolean hasUa = false;
        if (headers != null) {
            for (Map.Entry<String, String> e : headers.entrySet()) {
                if (e.getKey() == null || e.getValue() == null) continue;
                String k = e.getKey().trim();
                String v = e.getValue().trim();
                if (k.isEmpty() || v.isEmpty()) continue;
                if ("user-agent".equalsIgnoreCase(k)) hasUa = true;
                effective.put(k, v);
            }
        }
        if (!hasUa) {
            effective.put("User-Agent", HttpClients.TVBOX_UA);
        }

        OkHttpDataSource.Factory okFactory = new OkHttpDataSource.Factory(HttpClients.media())
                .setDefaultRequestProperties(effective);
        // Wrap with DefaultDataSource.Factory so HTTP/HTTPS use OkHttp with TVBox headers
        // while `content://` and `file://` local media URIs also play seamlessly.
        DefaultDataSource.Factory dsFactory = new DefaultDataSource.Factory(safeCtx, okFactory);

        int extMode;
        if (decoderMode == DECODER_FFMPEG_PREFER) {
            extMode = DefaultRenderersFactory.EXTENSION_RENDERER_MODE_PREFER;
        } else if (decoderMode == DECODER_HW_ONLY) {
            extMode = DefaultRenderersFactory.EXTENSION_RENDERER_MODE_OFF;
        } else {
            extMode = DefaultRenderersFactory.EXTENSION_RENDERER_MODE_ON;
        }

        DefaultRenderersFactory renderers;
        try {
            renderers = new NextRenderersFactory(safeCtx)
                    .setExtensionRendererMode(extMode)
                    .setEnableDecoderFallback(true);
        } catch (Throwable ignored) {
            renderers = new DefaultRenderersFactory(safeCtx)
                    .setExtensionRendererMode(extMode)
                    .setEnableDecoderFallback(true);
        }

        // Apple TV / Infuse-grade buffering profile (adaptive for low-RAM TV boxes):
        // - Fast start (800ms) & quick rebuffer recovery (1200ms)
        // - Generous forward buffer & keyframe-aligned back buffer so embedded subtitle switches
        //   and -10s skips hit RAM without cancelling the HTTP stream, while scaling safely on low-RAM TVs.
        boolean lowRam = false;
        try {
            if (safeCtx != null) {
                ActivityManager am = (ActivityManager) safeCtx.getSystemService(Context.ACTIVITY_SERVICE);
                lowRam = am != null && am.isLowRamDevice();
            }
        } catch (Throwable ignored) {
        }
        int minBufMs = lowRam ? 10_000 : 15_000;
        int maxBufMs = lowRam ? 25_000 : 60_000;
        int backBufMs = lowRam ? 8_000 : 20_000;
        DefaultLoadControl loadControl = new DefaultLoadControl.Builder()
                .setBufferDurationsMs(minBufMs, maxBufMs, 800, 1_200)
                .setBackBuffer(backBufMs, true)
                .build();

        ExoPlayer exo = new ExoPlayer.Builder(safeCtx, renderers)
                .setMediaSourceFactory(new DefaultMediaSourceFactory(dsFactory))
                .setLoadControl(loadControl)
                .build();

        // Prefer Chinese subtitles automatically when multiple embedded tracks exist
        TrackSelectionParameters tsp = exo.getTrackSelectionParameters()
                .buildUpon()
                .setPreferredTextLanguages("zh-Hans", "zh-CN", "zh", "chi", "zho", "zh-Hant", "zh-TW")
                .build();
        exo.setTrackSelectionParameters(tsp);
        return exo;
    }

    public static MediaItem buildMediaItem(String rawUrl, Map<String, String> headers, boolean forceLocalProxy) {
        return buildMediaItem(rawUrl, headers, forceLocalProxy, null);
    }

    /**
     * Builds a pure video {@link MediaItem}. External subtitles are intentionally NOT merged into
     * Media3's {@code MergingMediaSource} here — they are rendered asynchronously by
     * {@link ExternalSubtitleEngine} so adding/switching external subtitles never interrupts or
     * rebuffers video playback.
     */
    public static MediaItem buildMediaItem(
            String rawUrl,
            Map<String, String> headers,
            boolean forceLocalProxy,
            List<Models.SubtitleItem> ignoredExternalSubtitles) {
        // Automatically route direct cloud-drive / NetDisk CDN URLs (Quark, UC, Aliyun, 115, etc.)
        // through LocalProxyServer's multi-threaded Range accelerator so 玩偶哥哥 & 网盘 sources play smoothly!
        boolean autoAccelerateNetDisk = !WebViewSniffer.isLocalProxyUrl(rawUrl)
                && LocalProxyServer.isNetDiskAcceleratableUrl(rawUrl);
        String playUrl = ((forceLocalProxy || autoAccelerateNetDisk) && !WebViewSniffer.isLocalProxyUrl(rawUrl))
                ? LocalProxyServer.registerMedia(rawUrl, headers)
                : rawUrl;
        MediaItem.Builder mb = new MediaItem.Builder().setUri(Uri.parse(playUrl));
        String low = playUrl.toLowerCase(Locale.ROOT);
        if (low.contains(".m3u8") || low.contains("m3u8") || low.contains("/hls/")) {
            mb.setMimeType(MimeTypes.APPLICATION_M3U8);
        } else if (low.contains(".mpd")) {
            mb.setMimeType(MimeTypes.APPLICATION_MPD);
        } else if (low.endsWith(".ism") || low.contains(".ism/")) {
            mb.setMimeType(MimeTypes.APPLICATION_SS);
        } else if (low.startsWith("rtsp://")) {
            mb.setMimeType(MimeTypes.APPLICATION_RTSP);
        }
        return mb.build();
    }

    public static String detectSubtitleMime(String url, String format) {
        return detectSubtitleMime(url, format, null);
    }

    public static String detectSubtitleMime(String url, String format, String displayName) {
        String fmt = (format != null ? format : "").toLowerCase(Locale.ROOT);
        String name = (displayName != null ? displayName : "").toLowerCase(Locale.ROOT);
        String low = (url != null ? url : "").toLowerCase(Locale.ROOT).split("[?#]", 2)[0];
        if (fmt.contains("vtt") || low.endsWith(".vtt") || name.endsWith(".vtt")) {
            return MimeTypes.TEXT_VTT;
        }
        if (fmt.contains("ass") || fmt.contains("ssa")
                || low.endsWith(".ass") || low.endsWith(".ssa")
                || name.endsWith(".ass") || name.endsWith(".ssa")) {
            return MimeTypes.TEXT_SSA;
        }
        if (fmt.contains("ttml") || fmt.contains("xml") || fmt.contains("dfxp")
                || low.endsWith(".ttml") || low.endsWith(".xml") || low.endsWith(".dfxp")
                || name.endsWith(".ttml") || name.endsWith(".xml")) {
            return MimeTypes.APPLICATION_TTML;
        }
        return MimeTypes.APPLICATION_SUBRIP;
    }

    /** Checks if a subtitle track represents Chinese (Simplified/Traditional/Bilingual) for top ordering. */
    public static boolean isChineseSubtitle(String rawLang, String label) {
        String l = rawLang != null ? rawLang.trim().toLowerCase(Locale.ROOT) : "";
        if (l.startsWith("zh") || l.equals("chi") || l.equals("zho") || l.equals("chs") || l.equals("cht")) {
            return true;
        }
        String t = label != null ? label.toLowerCase(Locale.ROOT) : "";
        return t.contains("中文") || t.contains("简体") || t.contains("繁体") || t.contains("繁體")
                || t.contains("国语") || t.contains("國語") || t.contains("双语") || t.contains("雙語")
                || t.contains("中英") || t.contains("中字") || t.contains("chinese")
                || t.contains("chs") || t.contains("cht") || t.contains("sc") && t.contains("tc");
    }

    /** Extracts all embedded and external Media3 text tracks for the Subtitle Picker UI (Chinese prioritized). */
    @OptIn(markerClass = UnstableApi.class)
    public static List<SubtitleTrackOption> extractSubtitleTracks(ExoPlayer player) {
        List<SubtitleTrackOption> extOut = new ArrayList<>();
        List<SubtitleTrackOption> zhEmbedded = new ArrayList<>();
        List<SubtitleTrackOption> otherEmbedded = new ArrayList<>();
        if (player == null) return extOut;
        Tracks tracks = player.getCurrentTracks();
        if (tracks == null) return extOut;
        List<Tracks.Group> groups = tracks.getGroups();
        int embeddedNum = 0;
        int externalNum = 0;
        for (int gIdx = 0; gIdx < groups.size(); gIdx++) {
            Tracks.Group group = groups.get(gIdx);
            if (group.getType() != C.TRACK_TYPE_TEXT) continue;
            for (int tIdx = 0; tIdx < group.length; tIdx++) {
                if (!group.isTrackSupported(tIdx)) continue;
                Format fmt = group.getTrackFormat(tIdx);
                if (fmt == null) continue;
                boolean isExt = fmt.id != null && fmt.id.startsWith("ext_sub_");
                String langName = friendlyLanguage(fmt.language);
                String codecMime = MimeTypes.APPLICATION_MEDIA3_CUES.equals(fmt.sampleMimeType)
                        ? fmt.codecs
                        : fmt.sampleMimeType;
                String codecTag = friendlySubtitleCodec(codecMime);
                String rawLabel = fmt.label != null ? fmt.label.trim() : "";
                String title;
                if (!rawLabel.isEmpty()) {
                    title = rawLabel;
                } else if (!langName.isEmpty()) {
                    title = langName;
                } else {
                    title = isExt ? ("外挂字幕 #" + (++externalNum)) : ("内嵌字幕 #" + (++embeddedNum));
                }
                StringBuilder detail = new StringBuilder();
                if (!langName.isEmpty() && !title.contains(langName)) {
                    detail.append(langName);
                }
                if (!codecTag.isEmpty()) {
                    if (detail.length() > 0) detail.append(" · ");
                    detail.append(codecTag);
                }
                boolean zh = isChineseSubtitle(fmt.language, title);
                SubtitleTrackOption opt = new SubtitleTrackOption(
                        gIdx,
                        tIdx,
                        title,
                        detail.toString(),
                        codecTag,
                        isExt,
                        group.isTrackSelected(tIdx),
                        zh);
                if (isExt) {
                    extOut.add(opt);
                } else if (zh) {
                    zhEmbedded.add(opt);
                } else {
                    otherEmbedded.add(opt);
                }
            }
        }
        List<SubtitleTrackOption> out = new ArrayList<>(extOut.size() + zhEmbedded.size() + otherEmbedded.size());
        out.addAll(extOut);
        out.addAll(zhEmbedded);
        out.addAll(otherEmbedded);
        return out;
    }

    @OptIn(markerClass = UnstableApi.class)
    public static List<AudioTrackOption> extractAudioTracks(ExoPlayer player) {
        List<AudioTrackOption> chinese = new ArrayList<>();
        List<AudioTrackOption> other = new ArrayList<>();
        if (player == null || player.getCurrentTracks() == null) return new ArrayList<>();
        List<Tracks.Group> groups = player.getCurrentTracks().getGroups();
        for (int gIdx = 0; gIdx < groups.size(); gIdx++) {
            Tracks.Group group = groups.get(gIdx);
            if (group.getType() != C.TRACK_TYPE_AUDIO) continue;
            for (int tIdx = 0; tIdx < group.length; tIdx++) {
                if (!group.isTrackSupported(tIdx)) continue;
                Format fmt = group.getTrackFormat(tIdx);
                if (fmt == null) continue;
                String lang = friendlyLanguage(fmt.language);
                String label = fmt.label != null && !fmt.label.trim().isEmpty()
                        ? fmt.label.trim() : (lang.isEmpty() ? "音轨 #" + (tIdx + 1) : lang);
                StringBuilder detail = new StringBuilder();
                if (!lang.isEmpty() && !label.contains(lang)) detail.append(lang);
                if (fmt.channelCount > 0) {
                    if (detail.length() > 0) detail.append(" · ");
                    detail.append(fmt.channelCount).append(" 声道");
                }
                if (fmt.codecs != null && !fmt.codecs.isEmpty()) {
                    if (detail.length() > 0) detail.append(" · ");
                    detail.append(fmt.codecs);
                }
                boolean zh = isChineseSubtitle(fmt.language, label);
                AudioTrackOption option = new AudioTrackOption(
                        gIdx, tIdx, label, detail.toString(), group.isTrackSelected(tIdx), zh);
                (zh ? chinese : other).add(option);
            }
        }
        List<AudioTrackOption> result = new ArrayList<>(chinese.size() + other.size());
        result.addAll(chinese);
        result.addAll(other);
        return result;
    }

    @OptIn(markerClass = UnstableApi.class)
    public static boolean selectAudioTrack(ExoPlayer player, int groupIndex, int trackIndex) {
        if (player == null || player.getCurrentTracks() == null) return false;
        List<Tracks.Group> groups = player.getCurrentTracks().getGroups();
        if (groupIndex < 0 || groupIndex >= groups.size()) return false;
        Tracks.Group group = groups.get(groupIndex);
        if (group.getType() != C.TRACK_TYPE_AUDIO
                || trackIndex < 0 || trackIndex >= group.length) return false;
        TrackSelectionParameters params = player.getTrackSelectionParameters().buildUpon()
                .setTrackTypeDisabled(C.TRACK_TYPE_AUDIO, false)
                .clearOverridesOfType(C.TRACK_TYPE_AUDIO)
                .addOverride(new TrackSelectionOverride(group.getMediaTrackGroup(), trackIndex))
                .build();
        player.setTrackSelectionParameters(params);
        return true;
    }

    @OptIn(markerClass = UnstableApi.class)
    public static boolean areSubtitlesDisabled(ExoPlayer player) {
        if (player == null) return false;
        return player.getTrackSelectionParameters().disabledTrackTypes.contains(C.TRACK_TYPE_TEXT);
    }

    @OptIn(markerClass = UnstableApi.class)
    public static void disableSubtitles(ExoPlayer player) {
        if (player == null) return;
        // Idempotent guard: avoid redundant reselectTracksInternal() when text track is already disabled.
        if (areSubtitlesDisabled(player)) return;
        TrackSelectionParameters params = player.getTrackSelectionParameters()
                .buildUpon()
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                .clearOverridesOfType(C.TRACK_TYPE_TEXT)
                .build();
        player.setTrackSelectionParameters(params);
    }

    @OptIn(markerClass = UnstableApi.class)
    public static boolean selectSubtitleTrack(ExoPlayer player, int groupIndex, int trackIndex) {
        if (player == null) return false;
        Tracks tracks = player.getCurrentTracks();
        if (tracks == null) return false;
        List<Tracks.Group> groups = tracks.getGroups();
        if (groupIndex < 0 || groupIndex >= groups.size()) return false;
        Tracks.Group group = groups.get(groupIndex);
        if (group.getType() != C.TRACK_TYPE_TEXT || trackIndex < 0 || trackIndex >= group.length) {
            return false;
        }
        // Idempotent guard: skip unnecessary track reselection if this track is already active.
        if (!areSubtitlesDisabled(player) && group.isTrackSelected(trackIndex)) {
            return true;
        }
        TrackSelectionParameters params = player.getTrackSelectionParameters()
                .buildUpon()
                .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, false)
                .clearOverridesOfType(C.TRACK_TYPE_TEXT)
                .addOverride(new TrackSelectionOverride(group.getMediaTrackGroup(), trackIndex))
                .build();
        player.setTrackSelectionParameters(params);
        return true;
    }

    /** Selects a newly added external subtitle by its `"ext_sub_<idx>"` track id. */
    @OptIn(markerClass = UnstableApi.class)
    public static boolean selectExternalSubtitleByIndex(ExoPlayer player, int externalIdx) {
        if (player == null || externalIdx < 0) return false;
        String targetId = "ext_sub_" + externalIdx;
        Tracks tracks = player.getCurrentTracks();
        if (tracks == null) return false;
        List<Tracks.Group> groups = tracks.getGroups();
        for (int gIdx = 0; gIdx < groups.size(); gIdx++) {
            Tracks.Group g = groups.get(gIdx);
            if (g.getType() != C.TRACK_TYPE_TEXT) continue;
            for (int tIdx = 0; tIdx < g.length; tIdx++) {
                Format f = g.getTrackFormat(tIdx);
                if (targetId.equals(f.id)) {
                    return selectSubtitleTrack(player, gIdx, tIdx);
                }
            }
        }
        return false;
    }

    /** Applies clean high-contrast Cinema subtitle styling to Media3 `SubtitleView`. */
    @OptIn(markerClass = UnstableApi.class)
    public static void applySubtitleStyle(SubtitleView subtitleView, int sizePreset, boolean isTv) {
        SubtitleStyle st = new SubtitleStyle();
        st.sizePreset = sizePreset;
        applySubtitleStyle(subtitleView, st, isTv);
    }

    /** Applies full user-customized typography, color, edge, background & position to Media3 `SubtitleView`. */
    @OptIn(markerClass = UnstableApi.class)
    public static void applySubtitleStyle(SubtitleView subtitleView, SubtitleStyle style, boolean isTv) {
        if (subtitleView == null) return;
        SubtitleStyle st = style != null ? style : new SubtitleStyle();
        subtitleView.setApplyEmbeddedStyles(false);
        subtitleView.setApplyEmbeddedFontSizes(false);
        CaptionStyleCompat compat = new CaptionStyleCompat(
                st.textColor(),
                st.backgroundColor(),
                Color.TRANSPARENT,
                st.captionEdgeType(),
                0xEE000000,
                st.typeface());
        subtitleView.setStyle(compat);
        subtitleView.setFixedTextSize(TypedValue.COMPLEX_UNIT_SP, st.textSizeSp(isTv));
        subtitleView.setBottomPaddingFraction(st.bottomFraction());
    }

    /** Applies matching Cinema typography sizing to the decoupled external subtitle overlay. */
    public static void applyExternalSubtitleTextSize(TextView textView, int sizePreset, boolean isTv) {
        if (textView == null) return;
        SubtitleStyle st = new SubtitleStyle();
        st.sizePreset = sizePreset;
        textView.setTextSize(TypedValue.COMPLEX_UNIT_SP, st.textSizeSp(isTv));
    }

    /** Applies full user-customized subtitle styling to external / system `TextView` subtitle overlays. */
    public static void applyExternalSubtitleStyle(TextView textView, SubtitleStyle style, boolean isTv) {
        applyExternalSubtitleStyle(textView, style, isTv, false);
    }

    /**
     * M08: Shared external subtitle renderer styling across fullscreen ({@code PlayerActivity})
     * and inline preview ({@code DetailActivity}), applying text size scaling, color, typeface,
     * background opacity, edge shadow/outline, and vertical position consistently across handoff.
     */
    public static void applyExternalSubtitleStyle(
            TextView textView,
            SubtitleStyle style,
            boolean isTv,
            boolean isInlinePreview) {
        if (textView == null) return;
        SubtitleStyle st = style != null ? style : new SubtitleStyle();
        float sizeSp = isInlinePreview
                ? Math.max(10.5f, Math.min(18f, st.textSizeSp(isTv) * 0.68f))
                : st.textSizeSp(isTv);
        textView.setTextSize(TypedValue.COMPLEX_UNIT_SP, sizeSp);
        textView.setTextColor(st.textColor());
        textView.setTypeface(st.typeface());
        if (st.bgStyle == 0) {
            textView.setBackground(null);
        } else {
            float radius = isInlinePreview ? 6f : 8f;
            textView.setBackground(Theme.roundedRect(st.backgroundColor(), 0, 0f, radius, textView.getContext()));
        }
        if (st.edgeStyle == 2) {
            textView.setShadowLayer(0f, 0f, 0f, Color.TRANSPARENT);
        } else if (st.edgeStyle == 1) {
            textView.setShadowLayer(isInlinePreview ? 4.0f : 5.5f, 0f, 0f, 0xFF000000);
        } else {
            textView.setShadowLayer(isInlinePreview ? 3.0f : 4f, 0f, isInlinePreview ? 1.5f : 2f, 0xDD000000);
        }
        ViewGroup.LayoutParams rawLp = textView.getLayoutParams();
        if (rawLp instanceof FrameLayout.LayoutParams) {
            FrameLayout.LayoutParams lp = (FrameLayout.LayoutParams) rawLp;
            int targetMarginDp = isInlinePreview
                    ? (st.positionPreset == 0 ? 38 : (st.positionPreset == 2 ? 58 : 46))
                    : st.bottomMarginDp(isTv);
            int targetMargin = Theme.dp(textView.getContext(), targetMarginDp);
            if (lp.bottomMargin != targetMargin) {
                lp.bottomMargin = targetMargin;
                textView.setLayoutParams(lp);
            }
        }
    }

    public static String friendlyLanguage(String lang) {
        if (lang == null) return "";
        String trimmed = lang.trim();
        if (trimmed.isEmpty() || "und".equalsIgnoreCase(trimmed) || "null".equalsIgnoreCase(trimmed)) {
            return "";
        }
        String l = trimmed.toLowerCase(Locale.ROOT);
        if (l.startsWith("zh-hant") || l.startsWith("zh-tw") || l.startsWith("zh-hk") || l.equals("cht")) {
            return "繁体中文";
        }
        if (l.startsWith("zh") || l.equals("chi") || l.equals("zho") || l.equals("chs")) {
            return "简体中文";
        }
        if (l.startsWith("en")) return "English";
        if (l.startsWith("ja") || l.equals("jpn")) return "日本語";
        if (l.startsWith("ko") || l.equals("kor")) return "한국어";
        if (l.startsWith("fr") || l.equals("fra") || l.equals("fre")) return "Français";
        if (l.startsWith("de") || l.equals("deu") || l.equals("ger")) return "Deutsch";
        if (l.startsWith("es") || l.equals("spa")) return "Español";
        return lang.trim();
    }

    public static String friendlySubtitleCodec(String mime) {
        if (mime == null) return "";
        String m = mime.toLowerCase(Locale.ROOT);
        if (m.contains("ssa") || m.contains("ass")) return "ASS";
        if (m.contains("subrip") || m.contains("srt")) return "SRT";
        if (m.contains("vtt")) return "VTT";
        if (m.contains("ttml")) return "TTML";
        if (m.contains("pgs")) return "PGS";
        if (m.contains("dvb")) return "DVB";
        if (m.contains("tx3g")) return "TX3G";
        if (m.contains("cea")) return "CC";
        return "";
    }

    public static int videoScalingToResizeMode(int index) {
        // 0: 适应(FIT), 1: 铺满(FILL), 2: 裁剪(ZOOM)
        if (index == 1) return androidx.media3.ui.AspectRatioFrameLayout.RESIZE_MODE_FILL;
        if (index == 2) return androidx.media3.ui.AspectRatioFrameLayout.RESIZE_MODE_ZOOM;
        return androidx.media3.ui.AspectRatioFrameLayout.RESIZE_MODE_FIT;
    }

    public static String scalingLabel(int index) {
        if (index == 1) return "铺满";
        if (index == 2) return "裁剪";
        return "适应";
    }

    public static void openExternalPlayer(Context context, String url, String title) {
        if (url == null || url.trim().isEmpty()) {
            Toast.makeText(context, "暂无可外部打开的播放地址", Toast.LENGTH_SHORT).show();
            return;
        }
        try {
            Intent intent = new Intent(Intent.ACTION_VIEW);
            intent.setDataAndType(Uri.parse(url), "video/*");
            if (title != null && !title.isEmpty()) {
                intent.putExtra("title", title);
            }
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            context.startActivity(Intent.createChooser(intent, "选择外部播放器（如 MX / VLC / Kodi）"));
        } catch (Throwable t) {
            Toast.makeText(context, "未找到可用的外部播放器: " + t.getMessage(), Toast.LENGTH_SHORT).show();
        }
    }

    public static long safeDuration(ExoPlayer player) {
        if (player == null) return 0L;
        long d = player.getDuration();
        return (d == C.TIME_UNSET || d < 0) ? 0L : d;
    }
}
