package dev.dragonfly.android.player;

import android.app.ActivityManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.Typeface;
import android.net.Uri;
import android.util.TypedValue;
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

/**
 * Factory and helper for Dragonfly Android playback engines:
 * - Engine selector: Media3 (ExoPlayer + NextLib FFmpeg), Android System MediaPlayer, External Player
 * - Decoder selector: Auto (HW + FFmpeg fallback), HW-Only (MediaCodec), FFmpeg SW-Prefer
 * - Full Embedded + External Subtitle management (SRT / ASS / SSA / WebVTT / TTML / PGS / local SAF)
 * - DefaultDataSource wrapping OkHttpDataSource so both custom-header HTTP streams and local `content://`
 *   / `file://` external subtitle files work seamlessly.
 */
public final class ExoPlayerHolder {
    private static final String PREFS_NAME = "dragonfly_player_prefs";
    private static final String KEY_ENGINE = "player_engine";
    private static final String KEY_DECODER = "decoder_mode";
    private static final String KEY_SUB_SIZE = "subtitle_size_preset";

    /** Playback engine choices. */
    public static final int ENGINE_EXO = 0;
    public static final int ENGINE_SYSTEM = 1;
    public static final int ENGINE_EXTERNAL = 2;

    /** Media3 decoder choices. */
    public static final int DECODER_AUTO = 0;
    public static final int DECODER_HW_ONLY = 1;
    public static final int DECODER_FFMPEG_PREFER = 2;

    /** Subtitle size presets: 0=Small, 1=Normal, 2=Large, 3=XL. */
    public static final int SUB_SIZE_SMALL = 0;
    public static final int SUB_SIZE_NORMAL = 1;
    public static final int SUB_SIZE_LARGE = 2;
    public static final int SUB_SIZE_XL = 3;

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

    private ExoPlayerHolder() {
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
        String playUrl = (forceLocalProxy && !WebViewSniffer.isLocalProxyUrl(rawUrl))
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
        if (subtitleView == null) return;
        subtitleView.setApplyEmbeddedStyles(false);
        subtitleView.setApplyEmbeddedFontSizes(false);
        CaptionStyleCompat style = new CaptionStyleCompat(
                0xFFF8FAFC,
                0x9A080B12,
                Color.TRANSPARENT,
                CaptionStyleCompat.EDGE_TYPE_DROP_SHADOW,
                0xDD000000,
                Typeface.create(Typeface.SANS_SERIF, Typeface.BOLD));
        subtitleView.setStyle(style);
        float sp;
        if (sizePreset == SUB_SIZE_SMALL) {
            sp = isTv ? 20f : 14.5f;
        } else if (sizePreset == SUB_SIZE_LARGE) {
            sp = isTv ? 30f : 22f;
        } else if (sizePreset == SUB_SIZE_XL) {
            sp = isTv ? 36f : 26f;
        } else {
            sp = isTv ? 25f : 18f;
        }
        subtitleView.setFixedTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
        subtitleView.setBottomPaddingFraction(0.08f);
    }

    /** Applies matching Cinema typography sizing to the decoupled external subtitle overlay. */
    public static void applyExternalSubtitleTextSize(TextView textView, int sizePreset, boolean isTv) {
        if (textView == null) return;
        float sp;
        if (sizePreset == SUB_SIZE_SMALL) {
            sp = isTv ? 20f : 14.5f;
        } else if (sizePreset == SUB_SIZE_LARGE) {
            sp = isTv ? 30f : 22f;
        } else if (sizePreset == SUB_SIZE_XL) {
            sp = isTv ? 36f : 26f;
        } else {
            sp = isTv ? 25f : 18f;
        }
        textView.setTextSize(TypedValue.COMPLEX_UNIT_SP, sp);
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
