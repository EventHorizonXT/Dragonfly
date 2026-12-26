package dev.dragonfly.android.player;

import android.content.Context;
import android.net.Uri;
import android.os.Handler;
import android.os.Looper;

import androidx.annotation.Nullable;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URI;
import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.Charset;
import java.nio.charset.CharsetDecoder;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
import java.util.regex.Pattern;
import java.util.zip.GZIPInputStream;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

import dev.dragonfly.android.core.HttpClients;
import dev.dragonfly.android.core.LocalProxyServer;
import okhttp3.Call;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Decoupled external subtitle loader, parser, cache, and real-time cue lookup engine for Android.
 *
 * <p>Keeps external SRT / WebVTT / ASS / SSA subtitles completely off Media3's
 * {@code MergingMediaSource} pipeline so selecting, toggling, or importing an external subtitle
 * track NEVER reloads, rebuffers, or interrupts active video playback (0ms instant switching).
 */
public final class ExternalSubtitleEngine {
    private static final int MAX_SUBTITLE_BYTES = 8 * 1024 * 1024; // 8 MiB safety cap
    private static final int CACHE_CAPACITY = 12;

    /** Line-break HTML tags converted to `\n` before stripping remaining formatting tags. */
    private static final Pattern BR_TAG = Pattern.compile("<br\\s*/?>", Pattern.CASE_INSENSITIVE);

    /** Known HTML / WebVTT cue formatting tags safe to strip without eating literal `<...>` text. */
    private static final Pattern KNOWN_MARKUP_TAG = Pattern.compile(
            "</?(?:i|b|u|s|em|strong|font|c|v|ruby|rt|rp|lang|span|p|div)(?:[\\s./][^>]*)?>",
            Pattern.CASE_INSENSITIVE);

    /** ASS vector drawing mode tag (`{\p1}` .. `{\p9}`, excluding `{\p0}` reset). */
    private static final Pattern ASS_DRAWING_TAG = Pattern.compile("\\{[^}]*\\\\p[1-9][^}]*\\}");

    /** Hop-by-hop / media-range headers that must NEVER be forwarded to subtitle endpoints. */
    private static final Set<String> BLOCKED_SUBTITLE_HEADERS;
    static {
        Set<String> s = new HashSet<>();
        s.add("host");
        s.add("range");
        s.add("content-length");
        s.add("content-type");
        s.add("connection");
        s.add("keep-alive");
        s.add("transfer-encoding");
        s.add("accept-encoding");
        s.add("te");
        s.add("upgrade");
        BLOCKED_SUBTITLE_HEADERS = Collections.unmodifiableSet(s);
    }

    /** Immutable parsed subtitle cue (half-open interval `[startMs, endMs)`). */
    public static final class Cue {
        public final long startMs;
        public final long endMs;
        public final String text;

        public Cue(long startMs, long endMs, String text) {
            this.startMs = startMs;
            this.endMs = endMs;
            this.text = text;
        }
    }

    /** Sorted cue index with prefix max-end array for O(log N) exact overlapping cue lookup. */
    public static final class CueTrack {
        public final List<Cue> cues;
        private final long[] prefixMaxEndMs;

        public CueTrack(List<Cue> sortedCues) {
            this.cues = Collections.unmodifiableList(sortedCues);
            this.prefixMaxEndMs = new long[sortedCues.size()];
            long maxEnd = 0L;
            for (int i = 0; i < sortedCues.size(); i++) {
                long e = sortedCues.get(i).endMs;
                if (e > maxEnd) maxEnd = e;
                prefixMaxEndMs[i] = maxEnd;
            }
        }

        public int size() {
            return cues.size();
        }

        public boolean isEmpty() {
            return cues.isEmpty();
        }

        /**
         * Returns active subtitle line(s) at {@code posMs} using half-open `[startMs, endMs)`
         * semantics so adjacent cues sharing an exact timestamp boundary never double-flash.
         */
        public String activeTextAt(long posMs) {
            return activeTextAt(posMs, 0L);
        }

        /**
         * Returns active subtitle line(s) at {@code posMs} shifted by {@code offsetMs}
         * ({@code offsetMs > 0} delays display; {@code offsetMs < 0} shows subtitles earlier).
         */
        public String activeTextAt(long posMs, long offsetMs) {
            int n = cues.size();
            long queryMs = posMs - offsetMs;
            if (n == 0 || queryMs < 0L) return "";
            int lo = 0;
            int hi = n - 1;
            int idx = -1;
            while (lo <= hi) {
                int mid = (lo + hi) >>> 1;
                if (cues.get(mid).startMs <= queryMs) {
                    idx = mid;
                    lo = mid + 1;
                } else {
                    hi = mid - 1;
                }
            }
            if (idx < 0 || prefixMaxEndMs[idx] <= queryMs) {
                return "";
            }
            List<String> matched = null;
            for (int i = idx; i >= 0; i--) {
                if (prefixMaxEndMs[i] <= queryMs) {
                    break;
                }
                Cue c = cues.get(i);
                if (queryMs >= c.startMs && queryMs < c.endMs && !c.text.isEmpty()) {
                    if (matched == null) matched = new ArrayList<>(3);
                    matched.add(c.text);
                    if (matched.size() >= 3) break;
                }
            }
            if (matched == null || matched.isEmpty()) return "";
            if (matched.size() == 1) return matched.get(0);
            StringBuilder sb = new StringBuilder();
            for (int i = matched.size() - 1; i >= 0; i--) {
                if (sb.length() > 0) sb.append('\n');
                sb.append(matched.get(i));
            }
            return sb.toString();
        }
    }

    public interface Callback {
        void onLoaded(CueTrack track);
        void onError(String message);
    }

    public interface CancelToken {
        void cancel();
    }

    private static final ExecutorService IO_EXEC = Executors.newFixedThreadPool(2);
    private static volatile Handler sMainHandler;

    private static void postMain(Runnable r) {
        if (sMainHandler == null) {
            synchronized (ExternalSubtitleEngine.class) {
                if (sMainHandler == null) {
                    sMainHandler = new Handler(Looper.getMainLooper());
                }
            }
        }
        sMainHandler.post(r);
    }

    private static final LinkedHashMap<String, CueTrack> CACHE =
            new LinkedHashMap<String, CueTrack>(CACHE_CAPACITY + 2, 0.75f, true) {
                @Override
                protected boolean removeEldestEntry(Map.Entry<String, CueTrack> eldest) {
                    return size() > CACHE_CAPACITY;
                }
            };

    private ExternalSubtitleEngine() {
    }

    /** Computes the canonical cache key (normalizing `proxy://` and incorporating auth fingerprint if any). */
    public static String cacheKeyFor(
            @Nullable String rawUrl,
            @Nullable String videoUrl,
            @Nullable Map<String, String> videoHeaders) {
        String normalized = normalizeUrl(rawUrl);
        if (normalized.isEmpty()) return "";
        Map<String, String> effective = filterHeadersForSubtitle(normalized, videoUrl, videoHeaders);
        String authFp = authFingerprint(effective);
        return authFp.isEmpty() ? normalized : (normalized + "#auth=" + authFp);
    }

    /** Returns a cached parsed track synchronously if already loaded (0ms instant switch). */
    @Nullable
    public static CueTrack getCached(String rawUrl) {
        return getCached(rawUrl, null, null);
    }

    /** Returns a cached parsed track synchronously using the same normalized & auth-scoped key as {@link #loadAsync}. */
    @Nullable
    public static CueTrack getCached(
            @Nullable String rawUrl,
            @Nullable String videoUrl,
            @Nullable Map<String, String> videoHeaders) {
        String key = cacheKeyFor(rawUrl, videoUrl, videoHeaders);
        if (key.isEmpty()) return null;
        synchronized (CACHE) {
            return CACHE.get(key);
        }
    }

    /** Package-visible test helper to seed/clear cache cleanly in JVM unit tests. */
    static void clearCacheForTests() {
        synchronized (CACHE) {
            CACHE.clear();
        }
    }

    static void putCacheForTests(String key, CueTrack track) {
        synchronized (CACHE) {
            CACHE.put(key, track);
        }
    }

    /**
     * Filters video stream headers before sending them to a subtitle URL:
     * - Always strips hop-by-hop / media-range headers (`Host`, `Range`, `Content-Length`, etc.).
     * - Forwards `Cookie`, `Authorization`, `Referer`, and other custom headers ONLY when the
     *   subtitle URL shares the exact same origin as {@code videoUrl} (or targets the local loopback proxy).
     * - Cross-origin third-party subtitle URLs receive only a safe `User-Agent`.
     */
    public static Map<String, String> filterHeadersForSubtitle(
            @Nullable String subtitleUrl,
            @Nullable String videoUrl,
            @Nullable Map<String, String> videoHeaders) {
        Map<String, String> out = new LinkedHashMap<>();
        boolean allowSensitive = isSameOriginOrLoopback(subtitleUrl, videoUrl);
        String userAgent = null;

        if (videoHeaders != null) {
            for (Map.Entry<String, String> e : videoHeaders.entrySet()) {
                if (e.getKey() == null || e.getValue() == null) continue;
                String k = e.getKey().trim();
                String v = e.getValue().trim();
                if (k.isEmpty() || v.isEmpty()) continue;
                String low = k.toLowerCase(Locale.ROOT);
                if (BLOCKED_SUBTITLE_HEADERS.contains(low)) continue;
                if ("user-agent".equals(low)) {
                    userAgent = v;
                    continue;
                }
                if (allowSensitive) {
                    out.put(k, v);
                }
            }
        }
        String defaultUa = (subtitleUrl != null && subtitleUrl.toLowerCase(Locale.ROOT).contains("opensubtitles.org"))
                ? "VLSub 0.11.1"
                : HttpClients.TVBOX_UA;
        out.put("User-Agent", (userAgent != null && !userAgent.isEmpty()) ? userAgent : defaultUa);
        return out;
    }

    static boolean isSameOriginOrLoopback(@Nullable String subtitleUrl, @Nullable String videoUrl) {
        String normSub = normalizeUrl(subtitleUrl);
        if (normSub.isEmpty()) return false;
        try {
            URI subUri = URI.create(normSub);
            String subScheme = subUri.getScheme();
            String subHost = subUri.getHost();
            if (subScheme == null || subHost == null) return false;
            String subHostLow = subHost.toLowerCase(Locale.ROOT);
            if ("127.0.0.1".equals(subHostLow)
                    || "localhost".equals(subHostLow)
                    || "::1".equals(subHostLow)
                    || "[::1]".equals(subHostLow)) {
                return true;
            }
            String normVid = normalizeUrl(videoUrl);
            if (normVid.isEmpty()) return false;
            URI vidUri = URI.create(normVid);
            String vidScheme = vidUri.getScheme();
            String vidHost = vidUri.getHost();
            if (vidScheme == null || vidHost == null) return false;
            if (!subScheme.equalsIgnoreCase(vidScheme)) return false;
            if (!subHostLow.equals(vidHost.toLowerCase(Locale.ROOT))) return false;
            return effectivePort(subUri) == effectivePort(vidUri);
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static int effectivePort(URI uri) {
        int port = uri.getPort();
        if (port > 0) return port;
        String s = uri.getScheme();
        if ("https".equalsIgnoreCase(s)) return 443;
        if ("http".equalsIgnoreCase(s)) return 80;
        return -1;
    }

    private static String normalizeUrl(@Nullable String rawUrl) {
        if (rawUrl == null) return "";
        String t = rawUrl.trim();
        if (t.isEmpty()) return "";
        return LocalProxyServer.normalizeProxyScheme(t);
    }

    private static String authFingerprint(Map<String, String> headers) {
        String auth = null;
        String cookie = null;
        String proxyAuth = null;
        for (Map.Entry<String, String> e : headers.entrySet()) {
            String low = e.getKey().toLowerCase(Locale.ROOT);
            if ("authorization".equals(low)) auth = e.getValue();
            else if ("cookie".equals(low)) cookie = e.getValue();
            else if ("proxy-authorization".equals(low)) proxyAuth = e.getValue();
        }
        StringBuilder sb = new StringBuilder();
        if (auth != null) sb.append("authorization=").append(auth).append('\n');
        if (cookie != null) sb.append("cookie=").append(cookie).append('\n');
        if (proxyAuth != null) sb.append("proxy-authorization=").append(proxyAuth).append('\n');
        if (sb.length() == 0) return "";
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] dig = md.digest(sb.toString().getBytes(StandardCharsets.UTF_8));
            StringBuilder hex = new StringBuilder(16);
            for (int i = 0; i < 8 && i < dig.length; i++) {
                hex.append(String.format(Locale.ROOT, "%02x", dig[i] & 0xFF));
            }
            return hex.toString();
        } catch (Throwable ignored) {
            return Integer.toHexString(sb.toString().hashCode());
        }
    }

    /** Convenience overload without video origin (cross-origin headers stripped safely). */
    public static CancelToken loadAsync(
            Context context,
            String rawUrl,
            @Nullable Map<String, String> headers,
            Callback callback) {
        return loadAsync(context, rawUrl, null, headers, callback);
    }

    /**
     * Loads and parses an external subtitle asynchronously without touching ExoPlayer.
     * Supports HTTP/HTTPS (with origin-safe header filtering), {@code content://} SAF URIs,
     * and {@code file://} paths.
     */
    public static CancelToken loadAsync(
            Context context,
            String rawUrl,
            @Nullable String videoUrl,
            @Nullable Map<String, String> videoHeaders,
            Callback callback) {
        final String url = normalizeUrl(rawUrl);
        if (url.isEmpty()) {
            postMain(() -> {
                if (callback != null) callback.onError("字幕地址为空");
            });
            return () -> {};
        }

        final String cacheKey = cacheKeyFor(url, videoUrl, videoHeaders);
        CueTrack cached;
        synchronized (CACHE) {
            cached = CACHE.get(cacheKey);
        }
        if (cached != null) {
            postMain(() -> {
                if (callback != null) callback.onLoaded(cached);
            });
            return () -> {};
        }

        final Context appCtx = context != null ? context.getApplicationContext() : null;
        final Map<String, String> safeHeaders = filterHeadersForSubtitle(url, videoUrl, videoHeaders);
        final AtomicBoolean cancelled = new AtomicBoolean(false);
        final AtomicReference<Call> activeCall = new AtomicReference<>(null);

        IO_EXEC.execute(() -> {
            if (cancelled.get()) return;
            try {
                byte[] bytes;
                String low = url.toLowerCase(Locale.ROOT);
                if (low.startsWith("http://") || low.startsWith("https://")) {
                    bytes = fetchHttpBytes(url, safeHeaders, activeCall, cancelled);
                } else {
                    bytes = readLocalBytes(appCtx, url, cancelled);
                }
                if (cancelled.get()) return;
                String decoded = decodeBytesChecked(bytes);
                CueTrack track = parse(decoded);
                if (track.isEmpty()) {
                    // Never poison the cache with empty / HTML error pages
                    if (!cancelled.get()) {
                        postMain(() -> {
                            if (!cancelled.get() && callback != null) {
                                callback.onError("未解析到有效字幕内容");
                            }
                        });
                    }
                    return;
                }
                synchronized (CACHE) {
                    CACHE.put(cacheKey, track);
                }
                if (!cancelled.get()) {
                    postMain(() -> {
                        if (!cancelled.get() && callback != null) {
                            callback.onLoaded(track);
                        }
                    });
                }
            } catch (Throwable t) {
                if (!cancelled.get()) {
                    String msg = t.getMessage() != null && !t.getMessage().trim().isEmpty()
                            ? t.getMessage().trim()
                            : t.getClass().getSimpleName();
                    postMain(() -> {
                        if (!cancelled.get() && callback != null) {
                            callback.onError(msg);
                        }
                    });
                }
            }
        });

        return () -> {
            cancelled.set(true);
            Call c = activeCall.getAndSet(null);
            if (c != null) {
                try {
                    c.cancel();
                } catch (Throwable ignored) {
                }
            }
        };
    }

    private static byte[] fetchHttpBytes(
            String url,
            Map<String, String> headers,
            AtomicReference<Call> callSlot,
            AtomicBoolean cancelled) throws IOException {
        Request.Builder rb = new Request.Builder().url(url);
        for (Map.Entry<String, String> e : headers.entrySet()) {
            rb.header(e.getKey(), e.getValue());
        }
        Call call = HttpClients.media().newCall(rb.build());
        callSlot.set(call);
        // Double-check after publishing call reference to eliminate cancel race
        if (cancelled.get()) {
            call.cancel();
            callSlot.compareAndSet(call, null);
            throw new IOException("已取消");
        }
        try (Response resp = call.execute()) {
            if (!resp.isSuccessful()) {
                throw new IOException("HTTP " + resp.code());
            }
            ResponseBody body = resp.body();
            if (body == null) {
                throw new IOException("空响应");
            }
            try (InputStream is = body.byteStream()) {
                return readBounded(is, cancelled);
            }
        } finally {
            callSlot.compareAndSet(call, null);
        }
    }

    private static byte[] readLocalBytes(
            Context appCtx,
            String uriOrPath,
            AtomicBoolean cancelled) throws IOException {
        if (uriOrPath.startsWith("content://")) {
            if (appCtx == null) {
                throw new IOException("无法访问本地字幕");
            }
            try (InputStream is = appCtx.getContentResolver().openInputStream(Uri.parse(uriOrPath))) {
                if (is == null) throw new IOException("无法打开字幕文件");
                return readBounded(is, cancelled);
            }
        }
        String path = uriOrPath.startsWith("file://")
                ? Uri.parse(uriOrPath).getPath()
                : uriOrPath;
        if (path == null || path.trim().isEmpty()) {
            throw new IOException("无效字幕路径");
        }
        File f = new File(path);
        if (!f.exists() || !f.isFile()) {
            throw new IOException("字幕文件不存在");
        }
        try (InputStream is = new FileInputStream(f)) {
            return readBounded(is, cancelled);
        }
    }

    private static byte[] readBounded(InputStream is, AtomicBoolean cancelled) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(16 * 1024);
        byte[] buf = new byte[8192];
        int total = 0;
        int n;
        while ((n = is.read(buf)) != -1) {
            if (cancelled.get()) throw new IOException("已取消");
            total += n;
            if (total > MAX_SUBTITLE_BYTES) {
                throw new IOException("字幕文件过大（超过 8MB）");
            }
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }

    public static final class PayloadTooLargeException extends IOException {
        public PayloadTooLargeException(String message) {
            super(message);
        }
    }

    /**
     * Transparently unpacks GZIP (`.gz`) or ZIP (`.zip`, choosing the best Chinese/ASS/SRT/VTT entry)
     * and decodes raw subtitle bytes supporting UTF-8 (with/without BOM), UTF-16LE/BE BOM,
     * and Chinese GB18030 / GBK legacy encodings cleanly without mojibake.
     */
    public static String decodeBytes(byte[] rawBytes) {
        try {
            return decodeBytesChecked(rawBytes);
        } catch (IOException e) {
            throw new IllegalArgumentException(e.getMessage(), e);
        }
    }

    /** H13: Strict bounded archive decompression & text decode propagating cap+1 overflow cleanly. */
    public static String decodeBytesChecked(byte[] rawBytes) throws IOException {
        if (rawBytes == null || rawBytes.length == 0) return "";
        if (rawBytes.length > MAX_SUBTITLE_BYTES) {
            throw new PayloadTooLargeException("字幕文件过大（超过 8MB）");
        }
        byte[] bytes = unpackArchiveIfNeeded(rawBytes);
        if (bytes == null || bytes.length == 0) return "";
        if (bytes.length >= 3
                && (bytes[0] & 0xFF) == 0xEF
                && (bytes[1] & 0xFF) == 0xBB
                && (bytes[2] & 0xFF) == 0xBF) {
            return new String(bytes, 3, bytes.length - 3, StandardCharsets.UTF_8);
        }
        if (bytes.length >= 2
                && (bytes[0] & 0xFF) == 0xFF
                && (bytes[1] & 0xFF) == 0xFE) {
            return new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_16LE);
        }
        if (bytes.length >= 2
                && (bytes[0] & 0xFF) == 0xFE
                && (bytes[1] & 0xFF) == 0xFF) {
            return new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_16BE);
        }
        CharsetDecoder utf8 = StandardCharsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT);
        try {
            return utf8.decode(ByteBuffer.wrap(bytes)).toString();
        } catch (CharacterCodingException ignored) {
        }
        for (String csName : new String[]{"GB18030", "GBK", "GB2312"}) {
            try {
                if (Charset.isSupported(csName)) {
                    return new String(bytes, Charset.forName(csName));
                }
            } catch (Throwable ignored) {
            }
        }
        return new String(bytes, StandardCharsets.UTF_8);
    }

    private static byte[] unpackArchiveIfNeeded(byte[] raw) throws IOException {
        if (raw.length >= 2 && (raw[0] & 0xFF) == 0x1F && (raw[1] & 0xFF) == 0x8B) {
            try (GZIPInputStream gis = new GZIPInputStream(new ByteArrayInputStream(raw))) {
                byte[] out = readBoundedNoCancel(gis);
                if (out.length > 0) return out;
            } catch (PayloadTooLargeException overflow) {
                throw overflow;
            } catch (Throwable ignored) {
            }
        }
        if (raw.length >= 4
                && raw[0] == 'P' && raw[1] == 'K'
                && (raw[2] & 0xFF) == 0x03 && (raw[3] & 0xFF) == 0x04) {
            try (ZipInputStream zis = new ZipInputStream(new ByteArrayInputStream(raw))) {
                ZipEntry entry;
                int bestScore = 0;
                byte[] bestBytes = null;
                int entriesSeen = 0;
                while ((entry = zis.getNextEntry()) != null && entriesSeen++ < 128) {
                    if (entry.isDirectory()) continue;
                    int score = scoreZipEntryName(entry.getName());
                    if (score > bestScore) {
                        byte[] candidate = readBoundedNoCancel(zis);
                        if (candidate.length > 0) {
                            bestScore = score;
                            bestBytes = candidate;
                        }
                    }
                }
                if (bestBytes != null) return bestBytes;
            } catch (PayloadTooLargeException overflow) {
                throw overflow;
            } catch (Throwable ignored) {
            }
        }
        return raw;
    }

    private static byte[] readBoundedNoCancel(InputStream is) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream(16 * 1024);
        byte[] buf = new byte[8192];
        int total = 0;
        int n;
        while ((n = is.read(buf)) != -1) {
            total += n;
            // H13: Explicitly reject cap+1 overflow instead of truncating archives into partial cues!
            if (total > MAX_SUBTITLE_BYTES) {
                throw new PayloadTooLargeException("解压后字幕体积超过 8MB 安全上限");
            }
            out.write(buf, 0, n);
        }
        return out.toByteArray();
    }

    private static int scoreZipEntryName(String name) {
        if (name == null) return 0;
        String low = name.toLowerCase(Locale.ROOT);
        if (low.startsWith("__macosx/") || low.endsWith("/")) return 0;
        int base;
        if (low.endsWith(".ass") || low.endsWith(".ssa")) base = 40;
        else if (low.endsWith(".srt")) base = 35;
        else if (low.endsWith(".vtt")) base = 30;
        else return 0;
        if (low.contains("chs") || low.contains("简体") || low.contains("简中") || low.contains("zh-cn")) base += 30;
        else if (low.contains("双语") || low.contains("中英") || low.contains("zh") || low.contains("chi")) base += 22;
        else if (low.contains("cht") || low.contains("繁") || low.contains("zh-tw")) base += 15;
        return base;
    }

    /** Parses SRT, WebVTT, or ASS/SSA subtitle text into a sorted, queryable {@link CueTrack}. */
    public static CueTrack parse(String raw) {
        if (raw == null || raw.isEmpty()) {
            return new CueTrack(Collections.emptyList());
        }
        String cleaned = raw.charAt(0) == '\uFEFF' ? raw.substring(1) : raw;
        String normalized = cleaned.replace("\r\n", "\n").replace('\r', '\n');
        String[] lines = normalized.split("\n", -1);

        boolean isAss = false;
        for (String line : lines) {
            String t = line.trim();
            if (t.equalsIgnoreCase("[Events]") || t.startsWith("Dialogue:")) {
                isAss = true;
                break;
            }
        }

        List<Cue> cues = isAss ? parseAss(lines) : parseSrtOrVtt(lines);
        cues.sort(Comparator.comparingLong((Cue c) -> c.startMs).thenComparingLong(c -> c.endMs));
        return new CueTrack(cues);
    }

    private static List<Cue> parseSrtOrVtt(String[] lines) {
        List<Cue> out = new ArrayList<>();
        List<String> block = new ArrayList<>(6);
        for (int i = 0; i <= lines.length; i++) {
            String trimmed = i < lines.length ? lines[i].trim() : "";
            if (trimmed.isEmpty()) {
                if (!block.isEmpty()) {
                    parseSrtVttBlock(block, out);
                    block.clear();
                }
            } else {
                block.add(trimmed);
            }
        }
        return out;
    }

    private static void parseSrtVttBlock(List<String> block, List<Cue> out) {
        String first = block.get(0);
        if (first.startsWith("WEBVTT") || first.startsWith("NOTE") || first.startsWith("STYLE")) {
            return;
        }
        int timeIdx = first.contains("-->") ? 0 : 1;
        if (timeIdx >= block.size()) return;
        long[] span = parseArrowTimespan(block.get(timeIdx));
        if (span == null || span[1] <= span[0]) return;

        StringBuilder body = new StringBuilder();
        for (int i = timeIdx + 1; i < block.size(); i++) {
            String line = stripMarkup(block.get(i));
            if (!line.isEmpty()) {
                if (body.length() > 0) body.append('\n');
                body.append(line);
            }
        }
        if (body.length() > 0) {
            out.add(new Cue(span[0], span[1], body.toString()));
        }
    }

    private static List<Cue> parseAss(String[] lines) {
        List<Cue> out = new ArrayList<>();
        boolean inEvents = false;
        int startCol = 1;
        int endCol = 2;
        int textCol = 9;
        int colCount = 10;

        for (String line : lines) {
            String t = line.trim();
            if (t.startsWith("[") && t.endsWith("]")) {
                inEvents = t.equalsIgnoreCase("[Events]");
                continue;
            }
            if (inEvents && t.regionMatches(true, 0, "Format:", 0, 7)) {
                String[] cols = t.substring(7).split(",");
                int foundStart = -1;
                int foundEnd = -1;
                int foundText = -1;
                for (int i = 0; i < cols.length; i++) {
                    String name = cols[i].trim().toLowerCase(Locale.ROOT);
                    if ("start".equals(name)) foundStart = i;
                    else if ("end".equals(name)) foundEnd = i;
                    else if ("text".equals(name)) foundText = i;
                }
                if (foundStart >= 0 && foundEnd >= 0 && foundText >= 0) {
                    startCol = foundStart;
                    endCol = foundEnd;
                    textCol = foundText;
                    colCount = cols.length;
                }
                continue;
            }
            if (!t.startsWith("Dialogue:")) continue;
            String rest = t.substring("Dialogue:".length());
            int splitLimit = Math.max(colCount, Math.max(textCol, Math.max(startCol, endCol)) + 1);
            String[] parts = rest.split(",", splitLimit);
            if (parts.length <= Math.max(textCol, Math.max(startCol, endCol))) continue;
            long start = parseTimestampMs(parts[startCol]);
            long end = parseTimestampMs(parts[endCol]);
            if (start < 0L || end <= start) continue;
            String rawText = parts[textCol];
            // Skip ASS vector drawing commands (`{\p1}m 0 0 l 100 ...`) so coordinates aren't rendered as text
            if (ASS_DRAWING_TAG.matcher(rawText).find()) continue;
            String text = stripAssTags(rawText);
            if (!text.isEmpty()) {
                out.add(new Cue(start, end, text));
            }
        }
        return out;
    }

    private static long[] parseArrowTimespan(String line) {
        int arrow = line.indexOf("-->");
        if (arrow < 0) return null;
        String left = line.substring(0, arrow).trim();
        String rightFull = line.substring(arrow + 3).trim();
        int ws = -1;
        for (int i = 0; i < rightFull.length(); i++) {
            if (Character.isWhitespace(rightFull.charAt(i))) {
                ws = i;
                break;
            }
        }
        String right = ws >= 0 ? rightFull.substring(0, ws) : rightFull;
        long start = parseTimestampMs(left);
        long end = parseTimestampMs(right);
        if (start < 0L || end < 0L) return null;
        return new long[]{start, end};
    }

    static long parseTimestampMs(String raw) {
        if (raw == null) return -1L;
        String cleaned = raw.trim().replace(',', '.');
        String[] parts = cleaned.split(":");
        long h;
        long m;
        String secPart;
        try {
            if (parts.length == 3) {
                h = Long.parseLong(parts[0].trim());
                m = Long.parseLong(parts[1].trim());
                secPart = parts[2].trim();
            } else if (parts.length == 2) {
                h = 0L;
                m = Long.parseLong(parts[0].trim());
                secPart = parts[1].trim();
            } else {
                return -1L;
            }
            if (h < 0 || m < 0) return -1L;
            int dot = secPart.indexOf('.');
            long secs;
            long ms;
            if (dot >= 0) {
                secs = Long.parseLong(secPart.substring(0, dot));
                StringBuilder digits = new StringBuilder();
                for (int i = dot + 1; i < secPart.length(); i++) {
                    char ch = secPart.charAt(i);
                    if (ch >= '0' && ch <= '9') {
                        digits.append(ch);
                    } else {
                        break;
                    }
                }
                if (digits.length() == 0) {
                    ms = 0L;
                } else if (digits.length() == 1) {
                    ms = Long.parseLong(digits.toString()) * 100L;
                } else if (digits.length() == 2) {
                    ms = Long.parseLong(digits.toString()) * 10L;
                } else {
                    ms = Long.parseLong(digits.substring(0, 3));
                }
            } else {
                secs = Long.parseLong(secPart);
                ms = 0L;
            }
            if (secs < 0) return -1L;
            return h * 3_600_000L + m * 60_000L + secs * 1_000L + ms;
        } catch (NumberFormatException ignored) {
            return -1L;
        }
    }

    static String stripMarkup(String line) {
        if (line == null || line.isEmpty()) return "";
        // 1. Convert HTML `<br>` line breaks to `\n`, then strip only recognized cue formatting tags
        String withBreaks = BR_TAG.matcher(line).replaceAll("\n");
        String noTags = KNOWN_MARKUP_TAG.matcher(withBreaks).replaceAll("");
        // 2. Strip `{...}` inline ASS/SRT override blocks
        StringBuilder out = new StringBuilder(noTags.length());
        int n = noTags.length();
        int i = 0;
        while (i < n) {
            char ch = noTags.charAt(i);
            if (ch == '{') {
                int end = noTags.indexOf('}', i + 1);
                if (end > i) {
                    i = end + 1;
                    continue;
                }
            }
            out.append(ch);
            i++;
        }
        // 3. Decode basic HTML entities common in WebVTT / SRT
        String s = out.toString()
                .replace("&nbsp;", " ")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&apos;", "'")
                .replace("&amp;", "&");
        return s.trim();
    }

    private static String stripAssTags(String raw) {
        String replaced = raw
                .replace("\\N", "\n")
                .replace("\\n", "\n")
                .replace("\\h", " ");
        String[] subLines = replaced.split("\n", -1);
        StringBuilder out = new StringBuilder();
        for (String sl : subLines) {
            String clean = stripMarkup(sl);
            if (!clean.isEmpty()) {
                if (out.length() > 0) out.append('\n');
                out.append(clean);
            }
        }
        return out.toString();
    }
}
