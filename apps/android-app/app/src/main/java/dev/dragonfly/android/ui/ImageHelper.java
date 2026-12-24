package dev.dragonfly.android.ui;

import android.graphics.drawable.Drawable;
import android.util.Base64;
import android.widget.ImageView;

import com.bumptech.glide.Glide;
import com.bumptech.glide.RequestBuilder;
import com.bumptech.glide.load.engine.DiskCacheStrategy;
import com.bumptech.glide.load.model.GlideUrl;
import com.bumptech.glide.load.model.LazyHeaders;
import com.bumptech.glide.load.resource.drawable.DrawableTransitionOptions;

import org.json.JSONObject;

import java.util.HashMap;
import java.util.Iterator;
import java.util.Locale;
import java.util.Map;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;

/**
 * Loads real remote movie posters with Glide + OkHttp integration:
 * - Parses TVBox `@Referer=...`, `@User-Agent=...`, `@Cookie=...`, `@Headers={...}` suffixes
 * - Normalizes protocol-relative `//img...` URLs and `proxy://...` URLs
 * - Supports inline `data:image/...;base64,...` thumbnails
 * - Automatic Douban anti-hotlink Referer + automatic mirror / local `/img` proxy fallback on 403/418!
 */
public final class ImageHelper {
    private ImageHelper() {
    }

    public static final class ParsedPoster {
        public String url = "";
        public final Map<String, String> headers = new HashMap<>();
        public boolean isDataUri = false;
    }

    /**
     * Parses a TVBox `vod_pic` string into a clean fetchable URL plus extracted HTTP headers.
     */
    public static ParsedPoster parsePosterSpec(String raw) {
        ParsedPoster out = new ParsedPoster();
        if (raw == null) return out;
        String s = raw.trim();
        if (s.isEmpty() || "null".equalsIgnoreCase(s)) return out;
        if ((s.startsWith("\"") && s.endsWith("\"")) || (s.startsWith("'") && s.endsWith("'"))) {
            s = s.substring(1, s.length() - 1).trim();
        }
        if (s.startsWith("data:image/")) {
            out.url = s;
            out.isDataUri = true;
            return out;
        }

        // Split TVBox header directives appended after `@` (e.g. `https://img9.doubanio.com/a.jpg@Referer=https://movie.douban.com/@User-Agent=...`)
        String[] segments = s.split("@");
        String baseUrl = segments[0].trim();
        for (int i = 1; i < segments.length; i++) {
            String seg = segments[i].trim();
            int eq = seg.indexOf('=');
            if (eq <= 0 || eq + 1 >= seg.length()) continue;
            String key = seg.substring(0, eq).trim();
            String val = seg.substring(eq + 1).trim();
            if ("headers".equalsIgnoreCase(key) && val.startsWith("{")) {
                try {
                    JSONObject obj = new JSONObject(val);
                    Iterator<String> it = obj.keys();
                    while (it.hasNext()) {
                        String hk = it.next();
                        String hv = obj.optString(hk, "").trim();
                        if (!hk.isEmpty() && !hv.isEmpty()) out.headers.put(hk, hv);
                    }
                } catch (Throwable ignored) {
                }
            } else if (!key.isEmpty() && !val.isEmpty()) {
                out.headers.put(key, val);
            }
        }

        if (baseUrl.startsWith("//")) {
            baseUrl = "https:" + baseUrl;
        } else if (baseUrl.startsWith("proxy://")) {
            baseUrl = LocalProxyServer.normalizeProxyScheme(baseUrl);
        }
        out.url = baseUrl;
        return out;
    }

    private static GlideUrl buildGlideUrl(String url, Map<String, String> explicitHeaders) {
        LazyHeaders.Builder hb = new LazyHeaders.Builder();
        boolean hasUa = false;
        boolean hasRef = false;
        boolean hasAccept = false;
        if (explicitHeaders != null) {
            for (Map.Entry<String, String> e : explicitHeaders.entrySet()) {
                String k = e.getKey().trim();
                String v = e.getValue().trim();
                if (k.isEmpty() || v.isEmpty()) continue;
                if ("user-agent".equalsIgnoreCase(k)) hasUa = true;
                if ("referer".equalsIgnoreCase(k)) hasRef = true;
                if ("accept".equalsIgnoreCase(k)) hasAccept = true;
                hb.addHeader(k, v);
            }
        }
        if (!hasUa) {
            hb.addHeader("User-Agent", HttpClients.BROWSER_UA);
        }
        if (!hasAccept) {
            hb.addHeader("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8");
        }
        if (!hasRef) {
            String ref = LocalProxyServer.inferImageReferer(url);
            if (ref != null && !ref.isEmpty()) {
                hb.addHeader("Referer", ref);
            }
        }
        return new GlideUrl(url, hb.build());
    }

    public static void loadPoster(ImageView target, String rawUrl, String title) {
        Drawable placeholder = Icons.posterFallback(target.getContext(), title);
        ParsedPoster parsed = parsePosterSpec(rawUrl);
        if (parsed.url.isEmpty()) {
            try {
                Glide.with(target.getContext()).clear(target);
            } catch (Throwable ignored) {
            }
            target.setImageDrawable(placeholder);
            return;
        }

        try {
            if (parsed.isDataUri) {
                int comma = parsed.url.indexOf(',');
                if (comma > 0) {
                    byte[] bytes = Base64.decode(parsed.url.substring(comma + 1), Base64.DEFAULT);
                    Glide.with(target.getContext())
                            .load(bytes)
                            .placeholder(placeholder)
                            .error(placeholder)
                            .centerCrop()
                            .into(target);
                    return;
                }
                target.setImageDrawable(placeholder);
                return;
            }

            String cleanUrl = parsed.url;
            if (!(cleanUrl.startsWith("http://") || cleanUrl.startsWith("https://"))) {
                target.setImageDrawable(placeholder);
                return;
            }

            GlideUrl primary = buildGlideUrl(cleanUrl, parsed.headers);
            RequestBuilder<Drawable> req = Glide.with(target.getContext())
                    .load(primary)
                    .placeholder(placeholder)
                    .error(placeholder)
                    .transition(DrawableTransitionOptions.withCrossFade(180))
                    .centerCrop();

            // Automatic fallback through LocalProxyServer `/img` (preserving extracted @Referer/@UA/@Cookie headers!)
            if (!cleanUrl.startsWith(LocalProxyServer.getBaseUrl())) {
                String proxyUrl = LocalProxyServer.imageProxyUrl(cleanUrl, parsed.headers);
                if (!proxyUrl.isEmpty() && !proxyUrl.equals(cleanUrl)) {
                    RequestBuilder<Drawable> fallback = Glide.with(target.getContext())
                            .load(proxyUrl)
                            .placeholder(placeholder)
                            .error(placeholder)
                            .centerCrop();
                    req = req.error(fallback);
                }
            }
            req.into(target);
        } catch (Throwable ignored) {
            target.setImageDrawable(placeholder);
        }
    }

    /**
     * Detects whether a resolved spider playback URL is actually a netdisk (Quark/UC/Aliyun/115)
     * QR login image rather than a media stream:
     * - Accepts inline `data:image/...` URIs
     * - Strips `@Headers` and query/fragment when checking video extensions (rejects `.m3u8/.mp4/.mkv/.ts/.flv/.mpd`)
     * - Matches real CatVod proxy QR endpoints (`proxy?do=quark&type=qrcode`), query-suffixed PNGs
     *   (`qrcode.png?t=...`), and QR generator URLs (`create-qr-code/?data=...`).
     */
    public static boolean looksLikeQrImageUrl(String rawUrl) {
        if (rawUrl == null) return false;
        String trimmed = rawUrl.trim();
        if (trimmed.isEmpty()) return false;
        String lowerFull = trimmed.toLowerCase(Locale.ROOT);
        if (lowerFull.startsWith("data:image/")) {
            return true;
        }
        String base = trimmed.split("@", 2)[0].trim();
        String low = base.toLowerCase(Locale.ROOT);
        String pathOnly = low.split("[?#]", 2)[0];
        if (pathOnly.endsWith(".m3u8") || pathOnly.endsWith(".mp4") || pathOnly.endsWith(".mkv")
                || pathOnly.endsWith(".ts") || pathOnly.endsWith(".flv") || pathOnly.endsWith(".mpd")
                || pathOnly.endsWith(".avi") || pathOnly.endsWith(".mov") || pathOnly.endsWith(".webm")
                || pathOnly.endsWith(".m4v")) {
            return false;
        }
        return low.contains("qrcode")
                || low.contains("qr_code")
                || low.contains("type=qr")
                || low.contains("do=qr")
                || low.contains("create-qr-code")
                || low.contains("qrserver")
                || low.contains("loginqr")
                || low.contains("login_qr")
                || low.contains("getqr");
    }

    /**
     * Loads a netdisk authorization QR image uncropped (`fitCenter`) with ALL disk/memory caching
     * disabled so retries ALWAYS fetch a fresh QR code, preserving resolved spider HTTP headers.
     */
    public static void loadQrImage(ImageView target, String rawUrl, Map<String, String> extraHeaders) {
        ParsedPoster parsed = parsePosterSpec(rawUrl);
        if (parsed.url.isEmpty()) {
            try {
                Glide.with(target.getContext()).clear(target);
            } catch (Throwable ignored) {
            }
            target.setImageDrawable(null);
            return;
        }
        Map<String, String> mergedHeaders = new HashMap<>();
        if (extraHeaders != null) {
            mergedHeaders.putAll(extraHeaders);
        }
        mergedHeaders.putAll(parsed.headers);

        try {
            if (parsed.isDataUri) {
                int comma = parsed.url.indexOf(',');
                if (comma > 0) {
                    byte[] bytes = Base64.decode(parsed.url.substring(comma + 1), Base64.DEFAULT);
                    Glide.with(target.getContext())
                            .load(bytes)
                            .diskCacheStrategy(DiskCacheStrategy.NONE)
                            .skipMemoryCache(true)
                            .fitCenter()
                            .into(target);
                }
                return;
            }
            String cleanUrl = parsed.url;
            if (!(cleanUrl.startsWith("http://") || cleanUrl.startsWith("https://"))) {
                return;
            }
            GlideUrl primary = buildGlideUrl(cleanUrl, mergedHeaders);
            RequestBuilder<Drawable> req = Glide.with(target.getContext())
                    .load(primary)
                    .diskCacheStrategy(DiskCacheStrategy.NONE)
                    .skipMemoryCache(true)
                    .fitCenter();
            if (!cleanUrl.startsWith(LocalProxyServer.getBaseUrl())) {
                String proxyUrl = LocalProxyServer.imageProxyUrl(cleanUrl, mergedHeaders);
                if (!proxyUrl.isEmpty() && !proxyUrl.equals(cleanUrl)) {
                    RequestBuilder<Drawable> fallback = Glide.with(target.getContext())
                            .load(proxyUrl)
                            .diskCacheStrategy(DiskCacheStrategy.NONE)
                            .skipMemoryCache(true)
                            .fitCenter();
                    req = req.error(fallback);
                }
            }
            req.into(target);
        } catch (Throwable ignored) {
        }
    }
}
