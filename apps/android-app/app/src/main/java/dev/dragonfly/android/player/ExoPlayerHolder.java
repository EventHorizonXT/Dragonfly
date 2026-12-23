package dev.dragonfly.android.player;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.widget.Toast;

import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.okhttp.OkHttpDataSource;
import androidx.media3.exoplayer.DefaultLoadControl;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;

import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;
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
    private ExoPlayerHolder() {
    }

    @OptIn(markerClass = UnstableApi.class)
    public static ExoPlayer create(Context context, Map<String, String> headers) {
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

        DefaultRenderersFactory renderers = new DefaultRenderersFactory(context)
                .setExtensionRendererMode(DefaultRenderersFactory.EXTENSION_RENDERER_MODE_PREFER)
                .setEnableDecoderFallback(true);

        DefaultLoadControl loadControl = new DefaultLoadControl.Builder()
                .setBufferDurationsMs(10_000, 45_000, 1_500, 3_000)
                .build();

        return new ExoPlayer.Builder(context, renderers)
                .setMediaSourceFactory(new DefaultMediaSourceFactory(dsFactory))
                .setLoadControl(loadControl)
                .build();
    }

    public static MediaItem buildMediaItem(String rawUrl, Map<String, String> headers, boolean forceLocalProxy) {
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
