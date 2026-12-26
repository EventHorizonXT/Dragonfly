package dev.dragonfly.android.player;

import android.os.Handler;
import android.os.Looper;

import androidx.annotation.Nullable;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.GZIPInputStream;
import java.util.zip.Inflater;
import java.util.zip.InflaterInputStream;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;
import okhttp3.Call;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Decoupled Danmaku (bullet-comment) loader, decompressor, parser, and LRU cache for Android.
 *
 * Supports:
 * - Bilibili / TVBox XML (`<i><d p="time,mode,size,color,...">text</d></i>`), including raw deflate & gzip
 * - DandanPlay JSON (`{"comments":[{"p":"time,mode,color,uid","m":"text"}]}`)
 * - DPlayer / Artplayer JSON (`{"code":0,"data":[[time,mode,color,author,text], ...]}`)
 */
public final class DanmakuEngine {
    private static final int MAX_DANMAKU_BYTES = 8 * 1024 * 1024;
    private static final int CACHE_CAPACITY = 10;

    public static final int MODE_SCROLL = 0;
    public static final int MODE_TOP = 1;
    public static final int MODE_BOTTOM = 2;

    private static final Pattern XML_D_TAG = Pattern.compile(
            "<d\\b[^>]*\\bp\\s*=\\s*[\"']([^\"']+)[\"'][^>]*>(.*?)</d>",
            Pattern.CASE_INSENSITIVE | Pattern.DOTALL);

    public static final class Comment {
        public final long timeMs;
        public final int mode;
        public final int colorRgb;
        public final String text;

        public Comment(long timeMs, int mode, int colorRgb, String text) {
            this.timeMs = timeMs;
            this.mode = mode;
            this.colorRgb = colorRgb & 0x00FFFFFF;
            this.text = text;
        }
    }

    public static final class DanmakuTrack {
        public final List<Comment> comments;

        public DanmakuTrack(List<Comment> sortedComments) {
            this.comments = Collections.unmodifiableList(sortedComments);
        }

        public int size() {
            return comments.size();
        }

        public boolean isEmpty() {
            return comments.isEmpty();
        }

        /** Finds the first comment index with {@code timeMs >= targetMs}. */
        public int lowerBound(long targetMs) {
            int lo = 0;
            int hi = comments.size();
            while (lo < hi) {
                int mid = (lo + hi) >>> 1;
                if (comments.get(mid).timeMs < targetMs) lo = mid + 1;
                else hi = mid;
            }
            return lo;
        }
    }

    public interface Callback {
        void onLoaded(DanmakuTrack track);
        void onError(String message);
    }

    public interface CancelToken {
        void cancel();
    }

    private static final ExecutorService IO_EXEC = Executors.newFixedThreadPool(2);
    private static volatile Handler sMainHandler;
    private static final LinkedHashMap<String, DanmakuTrack> CACHE =
            new LinkedHashMap<String, DanmakuTrack>(CACHE_CAPACITY + 2, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, DanmakuTrack> eldest) {
                    return size() > CACHE_CAPACITY;
                }
            };

    private DanmakuEngine() {
    }

    private static void postMain(Runnable r) {
        if (sMainHandler == null) {
            synchronized (DanmakuEngine.class) {
                if (sMainHandler == null) {
                    sMainHandler = new Handler(Looper.getMainLooper());
                }
            }
        }
        sMainHandler.post(r);
    }

    @Nullable
    public static DanmakuTrack getCached(@Nullable String rawUrl) {
        String norm = LocalProxyServer.normalizeProxyScheme(rawUrl);
        if (norm.isEmpty()) return null;
        synchronized (CACHE) {
            return CACHE.get(norm);
        }
    }

    public static CancelToken loadAsync(
            String rawUrl,
            @Nullable String videoUrl,
            @Nullable Map<String, String> videoHeaders,
            Callback callback) {
        final String url = LocalProxyServer.normalizeProxyScheme(rawUrl);
        if (url.isEmpty()) {
            postMain(() -> {
                if (callback != null) callback.onError("弹幕地址为空");
            });
            return () -> {};
        }
        DanmakuTrack cached = getCached(url);
        if (cached != null) {
            postMain(() -> {
                if (callback != null) callback.onLoaded(cached);
            });
            return () -> {};
        }

        final Map<String, String> safeHeaders =
                ExternalSubtitleEngine.filterHeadersForSubtitle(url, videoUrl, videoHeaders);
        final AtomicBoolean cancelled = new AtomicBoolean(false);
        final AtomicReference<Call> callSlot = new AtomicReference<>(null);

        IO_EXEC.execute(() -> {
            if (cancelled.get()) return;
            try {
                Request.Builder rb = new Request.Builder().url(url);
                for (Map.Entry<String, String> e : safeHeaders.entrySet()) {
                    rb.header(e.getKey(), e.getValue());
                }
                Call call = HttpClients.get().newCall(rb.build());
                callSlot.set(call);
                if (cancelled.get()) {
                    call.cancel();
                    return;
                }
                byte[] raw;
                try (Response resp = call.execute()) {
                    if (!resp.isSuccessful()) throw new IOException("HTTP " + resp.code());
                    ResponseBody body = resp.body();
                    if (body == null) throw new IOException("空响应");
                    try (InputStream is = body.byteStream()) {
                        raw = readBounded(is, cancelled);
                    }
                } finally {
                    callSlot.compareAndSet(call, null);
                }
                if (cancelled.get()) return;
                DanmakuTrack track = parseBytesChecked(raw);
                if (track.isEmpty()) {
                    postMain(() -> {
                        if (!cancelled.get() && callback != null) callback.onError("未解析到有效弹幕");
                    });
                    return;
                }
                synchronized (CACHE) {
                    CACHE.put(url, track);
                }
                postMain(() -> {
                    if (!cancelled.get() && callback != null) callback.onLoaded(track);
                });
            } catch (Throwable t) {
                if (!cancelled.get()) {
                    String msg = t.getMessage() != null && !t.getMessage().trim().isEmpty()
                            ? t.getMessage().trim()
                            : t.getClass().getSimpleName();
                    postMain(() -> {
                        if (!cancelled.get() && callback != null) callback.onError(msg);
                    });
                }
            }
        });

        return () -> {
            cancelled.set(true);
            Call c = callSlot.getAndSet(null);
            if (c != null) {
                try {
                    c.cancel();
                } catch (Throwable ignored) {
                }
            }
        };
    }

    public static final class PayloadTooLargeException extends IOException {
        public PayloadTooLargeException(String message) {
            super(message);
        }
    }

    public static DanmakuTrack parseBytes(byte[] raw) {
        try {
            return parseBytesChecked(raw);
        } catch (IOException e) {
            throw new IllegalArgumentException(e.getMessage(), e);
        }
    }

    /** H13: Strict bounded decompression & decoding rejecting cap+1 overflow explicitly. */
    public static DanmakuTrack parseBytesChecked(byte[] raw) throws IOException {
        if (raw == null || raw.length == 0) {
            return new DanmakuTrack(Collections.emptyList());
        }
        if (raw.length > MAX_DANMAKU_BYTES) {
            throw new PayloadTooLargeException("弹幕文件超过安全大小上限");
        }
        byte[] inflated = decompressIfNeeded(raw);
        String text = ExternalSubtitleEngine.decodeBytesChecked(inflated);
        return parseText(text);
    }

    public static DanmakuTrack parseText(String raw) {
        if (raw == null) return new DanmakuTrack(Collections.emptyList());
        String trimmed = raw.trim();
        if (!trimmed.isEmpty() && trimmed.charAt(0) == '\uFEFF') {
            trimmed = trimmed.substring(1).trim();
        }
        if (trimmed.isEmpty()) return new DanmakuTrack(Collections.emptyList());
        List<Comment> list = (trimmed.startsWith("{") || trimmed.startsWith("["))
                ? parseJson(trimmed)
                : parseXml(trimmed);
        list.sort(Comparator.comparingLong(c -> c.timeMs));
        return new DanmakuTrack(list);
    }

    private static byte[] decompressIfNeeded(byte[] raw) throws IOException {
        if (raw.length >= 2 && (raw[0] & 0xFF) == 0x1F && (raw[1] & 0xFF) == 0x8B) {
            try (GZIPInputStream gis = new GZIPInputStream(new ByteArrayInputStream(raw))) {
                byte[] out = readBounded(gis, null);
                if (out.length > 0) return out;
            } catch (PayloadTooLargeException overflow) {
                throw overflow;
            } catch (Throwable ignored) {
            }
        }
        if (raw.length >= 2 && (raw[0] & 0xFF) == 0x78) {
            try (InflaterInputStream iis = new InflaterInputStream(new ByteArrayInputStream(raw))) {
                byte[] out = readBounded(iis, null);
                if (out.length > 0) return out;
            } catch (PayloadTooLargeException overflow) {
                throw overflow;
            } catch (Throwable ignored) {
            }
        }
        if (!looksLikeTextStart(raw)) {
            Inflater rawInf = new Inflater(true);
            try (InflaterInputStream iis = new InflaterInputStream(new ByteArrayInputStream(raw), rawInf)) {
                byte[] out = readBounded(iis, null);
                if (out.length > 0 && looksLikeTextStart(out)) return out;
            } catch (PayloadTooLargeException overflow) {
                throw overflow;
            } catch (Throwable ignored) {
            } finally {
                rawInf.end();
            }
        }
        return raw;
    }

    private static boolean looksLikeTextStart(byte[] b) {
        for (int i = 0; i < Math.min(b.length, 32); i++) {
            int c = b[i] & 0xFF;
            if (c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == 0xEF || c == 0xBB || c == 0xBF) {
                continue;
            }
            return c == '<' || c == '{' || c == '[';
        }
        return false;
    }

    private static List<Comment> parseXml(String xml) {
        List<Comment> out = new ArrayList<>();
        Matcher m = XML_D_TAG.matcher(xml);
        while (m.find()) {
            String p = m.group(1);
            String body = m.group(2);
            if (p == null || body == null) continue;
            if (body.startsWith("<![CDATA[") && body.endsWith("]]>")) {
                body = body.substring(9, body.length() - 3);
            }
            String text = cleanText(unescapeXml(body));
            if (text.isEmpty()) continue;
            Comment c = parseBiliP(p, text);
            if (c != null) out.add(c);
        }
        return out;
    }

    private static Comment parseBiliP(String p, String text) {
        String[] parts = p.split(",");
        if (parts.length == 0) return null;
        double secs;
        try {
            secs = Double.parseDouble(parts[0].trim());
        } catch (NumberFormatException ignored) {
            return null;
        }
        if (Double.isNaN(secs) || Double.isInfinite(secs) || secs < 0.0) return null;
        long timeMs = Math.round(secs * 1000.0);
        int modeNum = 1;
        if (parts.length > 1) {
            try {
                modeNum = Integer.parseInt(parts[1].trim());
            } catch (NumberFormatException ignored) {
            }
        }
        int mode = (modeNum == 4) ? MODE_BOTTOM : ((modeNum == 5) ? MODE_TOP : MODE_SCROLL);
        int color = 0xFFFFFF;
        if (parts.length >= 4 && isLikelyFontSize(parts[2])) {
            color = parseColor(parts[3]);
        } else if (parts.length >= 3) {
            color = parseColor(parts[2]);
        }
        return new Comment(timeMs, mode, color, text);
    }

    private static boolean isLikelyFontSize(String token) {
        try {
            int v = Integer.parseInt(token.trim());
            return v > 0 && v <= 100;
        } catch (NumberFormatException ignored) {
            return false;
        }
    }

    private static List<Comment> parseJson(String json) {
        List<Comment> out = new ArrayList<>();
        try {
            if (json.startsWith("{")) {
                JSONObject root = new JSONObject(json);
                JSONArray comments = root.optJSONArray("comments");
                if (comments != null) {
                    for (int i = 0; i < comments.length(); i++) {
                        JSONObject item = comments.optJSONObject(i);
                        if (item == null) continue;
                        String p = item.optString("p", "");
                        String m = cleanText(item.optString("m", ""));
                        if (!p.isEmpty() && !m.isEmpty()) {
                            Comment c = parseBiliP(p, m);
                            if (c != null) out.add(c);
                        }
                    }
                    return out;
                }
                JSONArray arr = root.optJSONArray("data");
                if (arr == null) arr = root.optJSONArray("danmuku");
                if (arr == null) arr = root.optJSONArray("danmaku");
                if (arr != null) parseJsonArray(arr, out);
            } else if (json.startsWith("[")) {
                parseJsonArray(new JSONArray(json), out);
            }
        } catch (Throwable ignored) {
        }
        return out;
    }

    private static void parseJsonArray(JSONArray arr, List<Comment> out) {
        for (int i = 0; i < arr.length(); i++) {
            Object entry = arr.opt(i);
            if (entry instanceof JSONArray) {
                JSONArray row = (JSONArray) entry;
                if (row.length() < 5) continue;
                double secs = parseDoubleSafe(row.opt(0));
                if (secs < 0.0) continue;
                int mode = parseDPlayerMode(row.opt(1));
                int color = parseColor(String.valueOf(row.opt(2)));
                String text = cleanText(row.optString(4, ""));
                if (!text.isEmpty()) {
                    out.add(new Comment(Math.round(secs * 1000.0), mode, color, text));
                }
            } else if (entry instanceof JSONObject) {
                JSONObject o = (JSONObject) entry;
                double secs = parseDoubleSafe(o.has("time") ? o.opt("time") : o.opt("t"));
                if (secs < 0.0) continue;
                String text = o.optString("text", "");
                if (text.isEmpty()) text = o.optString("m", "");
                if (text.isEmpty()) text = o.optString("content", "");
                text = cleanText(text);
                if (text.isEmpty()) continue;
                int mode = parseDPlayerMode(o.has("mode") ? o.opt("mode") : o.opt("type"));
                int color = o.has("color") ? parseColor(String.valueOf(o.opt("color"))) : 0xFFFFFF;
                out.add(new Comment(Math.round(secs * 1000.0), mode, color, text));
            }
        }
    }

    private static double parseDoubleSafe(Object o) {
        if (o instanceof Number) {
            double v = ((Number) o).doubleValue();
            return (Double.isNaN(v) || Double.isInfinite(v)) ? -1.0 : v;
        }
        if (o instanceof String) {
            try {
                double v = Double.parseDouble(((String) o).trim());
                return (Double.isNaN(v) || Double.isInfinite(v)) ? -1.0 : v;
            } catch (NumberFormatException ignored) {
            }
        }
        return -1.0;
    }

    private static int parseDPlayerMode(Object raw) {
        if (raw instanceof Number) {
            int n = ((Number) raw).intValue();
            if (n == 1 || n == 5) return MODE_TOP;
            if (n == 2 || n == 4) return MODE_BOTTOM;
            return MODE_SCROLL;
        }
        String s = raw != null ? raw.toString().trim().toLowerCase(Locale.ROOT) : "";
        if ("top".equals(s) || "1".equals(s) || "5".equals(s)) return MODE_TOP;
        if ("bottom".equals(s) || "2".equals(s) || "4".equals(s)) return MODE_BOTTOM;
        return MODE_SCROLL;
    }

    static int parseColor(String raw) {
        if (raw == null) return 0xFFFFFF;
        String t = raw.trim();
        if (t.isEmpty()) return 0xFFFFFF;
        try {
            if (t.startsWith("#")) {
                String hex = t.substring(1);
                if (hex.length() == 3) {
                    hex = "" + hex.charAt(0) + hex.charAt(0)
                            + hex.charAt(1) + hex.charAt(1)
                            + hex.charAt(2) + hex.charAt(2);
                }
                return Integer.parseInt(hex, 16) & 0x00FFFFFF;
            }
            if (t.startsWith("0x") || t.startsWith("0X")) {
                return Integer.parseInt(t.substring(2), 16) & 0x00FFFFFF;
            }
            return (int) (Long.parseLong(t) & 0x00FFFFFFL);
        } catch (NumberFormatException ignored) {
            return 0xFFFFFF;
        }
    }

    private static String cleanText(String s) {
        if (s == null) return "";
        return s.replace('\r', ' ').replace('\n', ' ').replace('\t', ' ').trim();
    }

    private static String unescapeXml(String s) {
        return s.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&#39;", "'")
                .replace("&amp;", "&");
    }

    private static byte[] readBounded(InputStream is, @Nullable AtomicBoolean cancelled) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(16 * 1024);
        byte[] buf = new byte[8192];
        int total = 0;
        int n;
        while ((n = is.read(buf)) != -1) {
            if (cancelled != null && cancelled.get()) throw new IOException("已取消");
            total += n;
            // H13: Explicitly reject cap+1 overflow instead of silently truncating partial XML/JSON!
            if (total > MAX_DANMAKU_BYTES) {
                throw new PayloadTooLargeException("弹幕数据超过安全大小上限");
            }
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }
}
