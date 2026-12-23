package dev.dragonfly.android.player;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.widget.Toast;

import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.okhttp.OkHttpDataSource;
import androidx.media3.exoplayer.DefaultLoadControl;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;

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
 * Factory and helper for Jetpack Media3 (ExoPlayer) configured specifically for
 * Chinese TVBox VOD & IPTV Live streams:
 * - OkHttpDataSource with relaxed TLS & HTTPS->HTTP cross-protocol redirects
 * - Per-stream custom HTTP headers (User-Agent / Referer / Cookie / Origin)
 * - Software decoder fallback enabled for broad codec support (H.264 / HEVC / AC3 / AAC)
 * - Automatic HLS / DASH / SmoothStreaming / RTSP / Progressive detection
 */
public final class ExoPlayerHolder {
    /** Default: Hardware MediaCodec first + automatic FFmpeg audio/video fallback (AC3/EAC3/DTS/TrueHD/FLAC/HEVC). */
    public static final int DECODER_AUTO = 0;
    /** Force FFmpeg software decoders first (fallback for broken hardware codecs or exotic profiles). */
    public static final int DECODER_FFMPEG_PREFER = 1;

    private ExoPlayerHolder() {
    }

    public static String decoderLabel(int mode) {
        return mode == DECODER_FFMPEG_PREFER ? "FFmpeg软解" : "智能硬解";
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

        OkHttpDataSource.Factory dsFactory = new OkHttpDataSource.Factory(HttpClients.media())
                .setDefaultRequestProperties(effective);

        int extMode = decoderMode == DECODER_FFMPEG_PREFER
                ? DefaultRenderersFactory.EXTENSION_RENDERER_MODE_PREFER
                : DefaultRenderersFactory.EXTENSION_RENDERER_MODE_ON;
        DefaultRenderersFactory renderers;
        try {
            renderers = new NextRenderersFactory(context)
                    .setExtensionRendererMode(extMode)
                    .setEnableDecoderFallback(true);
        } catch (Throwable ignored) {
            renderers = new DefaultRenderersFactory(context)
                    .setExtensionRendererMode(extMode)
                    .setEnableDecoderFallback(true);
        }

        DefaultLoadControl loadControl = new DefaultLoadControl.Builder()
                .setBufferDurationsMs(10_000, 45_000, 1_500, 3_000)
                .build();

        return new ExoPlayer.Builder(context, renderers)
                .setMediaSourceFactory(new DefaultMediaSourceFactory(dsFactory))
                .setLoadControl(loadControl)
                .build();
    }

    public static MediaItem buildMediaItem(String rawUrl, Map<String, String> headers, boolean forceLocalProxy) {
        return buildMediaItem(rawUrl, headers, forceLocalProxy, null);
    }

    public static MediaItem buildMediaItem(
            String rawUrl,
            Map<String, String> headers,
            boolean forceLocalProxy,
            List<Models.SubtitleItem> subtitles) {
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
        if (subtitles != null && !subtitles.isEmpty()) {
            List<MediaItem.SubtitleConfiguration> configs = new ArrayList<>();
            for (int i = 0; i < subtitles.size(); i++) {
                Models.SubtitleItem sub = subtitles.get(i);
                if (sub == null || sub.url == null || sub.url.trim().isEmpty()) continue;
                String subUrl = LocalProxyServer.normalizeProxyScheme(sub.url.trim());
                String mime = detectSubtitleMime(subUrl, sub.format);
                MediaItem.SubtitleConfiguration.Builder sb =
                        new MediaItem.SubtitleConfiguration.Builder(Uri.parse(subUrl))
                                .setMimeType(mime)
                                .setLabel(sub.name != null && !sub.name.isEmpty() ? sub.name : ("字幕 " + (i + 1)));
                if (i == 0) {
                    sb.setSelectionFlags(C.SELECTION_FLAG_DEFAULT);
                }
                configs.add(sb.build());
            }
            if (!configs.isEmpty()) {
                mb.setSubtitleConfigurations(configs);
            }
        }
        return mb.build();
    }

    private static String detectSubtitleMime(String url, String format) {
        String fmt = (format != null ? format : "").toLowerCase(Locale.ROOT);
        String low = url.toLowerCase(Locale.ROOT).split("[?#]", 2)[0];
        if (fmt.contains("vtt") || low.endsWith(".vtt")) return MimeTypes.TEXT_VTT;
        if (fmt.contains("ass") || fmt.contains("ssa") || low.endsWith(".ass") || low.endsWith(".ssa")) {
            return MimeTypes.TEXT_SSA;
        }
        return MimeTypes.APPLICATION_SUBRIP;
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
