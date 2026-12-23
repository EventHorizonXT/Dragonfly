package dev.dragonfly.android.core;

import android.content.Context;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.util.Base64;
import android.util.Log;

import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.net.Inet4Address;
import java.net.InetAddress;
import java.net.NetworkInterface;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.Enumeration;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

import fi.iki.elonen.NanoHTTPD;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Embedded local HTTP server on port 9978..9999 (matching FongMi/TV & TVBox standard):
 * 1. `/proxy?...`  -> Dispatches into `JarLoader.proxyInvoke(params)` (MANDATORY for 饭太硬/王二小/肥猫!)
 * 2. `/media?...`  -> Header-injecting, M3U8-rewriting, fake-PNG-TS-unwrapping proxy for ExoPlayer/SystemPlayer
 * 3. `/img?...`    -> Anti-hotlink poster image proxy (Douban Referer!)
 * 4. `/action` + `/` -> LAN Push web page so phone can push config URLs or search keywords to TV!
 */
public final class LocalProxyServer extends NanoHTTPD {
    private static final String TAG = "LocalProxyServer";
    private static volatile LocalProxyServer sInstance;
    private static volatile int sPort = 9978;
    private static volatile PushListener sPushListener;

    private static final AtomicLong TOKEN_SEQ = new AtomicLong(1);
    private static final ConcurrentHashMap<String, MediaEntry> MEDIA_MAP = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Map<String, String>> IMAGE_HEADERS = new ConcurrentHashMap<>();

    public interface PushListener {
        void onPushConfig(String name, String url);
        void onPushSearch(String keyword);
        default void onPushCloudDrive(CloudDriveStore.Config config) {}
    }

    private static final class MediaEntry {
        final String url;
        final Map<String, String> headers;

        MediaEntry(String url, Map<String, String> headers) {
            this.url = url;
            this.headers = headers != null ? new HashMap<>(headers) : new HashMap<>();
        }
    }

    private LocalProxyServer(int port) {
        super(port);
    }

    public static synchronized void startIfNeeded(Context context) {
        if (sInstance != null && sInstance.isAlive()) return;
        for (int p = 9978; p <= 9999; p++) {
            try {
                LocalProxyServer srv = new LocalProxyServer(p);
                srv.start(NanoHTTPD.SOCKET_READ_TIMEOUT, false);
                sInstance = srv;
                sPort = p;
                Log.i(TAG, "Started LocalProxyServer on port " + p);
                return;
            } catch (Throwable ignored) {
            }
        }
    }

    public static void setPushListener(PushListener listener) {
        sPushListener = listener;
    }

    public static int getPort() {
        return sPort;
    }

    public static String getBaseUrl() {
        return "http://127.0.0.1:" + sPort;
    }

    public static String getProxyUrl() {
        return getBaseUrl() + "/proxy";
    }

    public static String normalizeProxyScheme(String rawUrl) {
        if (rawUrl == null) return "";
        String t = rawUrl.trim();
        if (t.startsWith("proxy://")) {
            return getProxyUrl() + "?" + t.substring("proxy://".length());
        }
        return t;
    }

    public static String getLanBaseUrl(Context context) {
        String ip = detectLanIp(context);
        return "http://" + ip + ":" + sPort;
    }

    public static String getLanProxyUrl() {
        return "http://" + detectLanIp(null) + ":" + sPort + "/proxy";
    }

    /**
     * Registers a media URL + custom headers for `/media` proxying (useful for M3U8 with
     * fake PNG-header TS segments or streams needing custom headers in system MediaPlayer).
     */
    public static String registerMedia(String url, Map<String, String> headers) {
        String token = "m" + TOKEN_SEQ.getAndIncrement();
        if (MEDIA_MAP.size() > 128) MEDIA_MAP.clear();
        MEDIA_MAP.put(token, new MediaEntry(url, headers));
        String ext = url.toLowerCase(Locale.ROOT).contains(".m3u8") ? "index.m3u8" : "media.mp4";
        return getBaseUrl() + "/media/" + token + "/" + ext;
    }

    public static String imageProxyUrl(String rawUrl) {
        return imageProxyUrl(rawUrl, null);
    }

    public static String imageProxyUrl(String rawUrl, Map<String, String> extraHeaders) {
        if (rawUrl == null || rawUrl.trim().isEmpty()) return "";
        String t = rawUrl.trim();
        if (!(t.startsWith("http://") || t.startsWith("https://")) || t.startsWith(getBaseUrl())) {
            return t;
        }
        if (extraHeaders != null && !extraHeaders.isEmpty()) {
            if (IMAGE_HEADERS.size() > 256) IMAGE_HEADERS.clear();
            IMAGE_HEADERS.put(t, new HashMap<>(extraHeaders));
        }
        String enc = b64UrlEncode(t);
        return getBaseUrl() + "/img?u=" + enc;
    }

    @Override
    public Response serve(IHTTPSession session) {
        String uri = session.getUri();
        Map<String, String> params = new HashMap<>(session.getParms());
        try {
            if ("/health".equals(uri)) {
                return newFixedLengthResponse(Response.Status.OK, "text/plain", "ok");
            }
            if ("/proxy".equals(uri)) {
                return serveJarProxy(params, session.getHeaders());
            }
            if (uri.startsWith("/file/")) {
                return serveLocalFile(uri.substring("/file/".length()));
            }
            if (uri.startsWith("/media/")) {
                return serveMedia(uri, session.getHeaders());
            }
            if ("/seg".equals(uri)) {
                return serveSegment(params);
            }
            if ("/img".equals(uri)) {
                return serveImage(params);
            }
            if ("/action".equals(uri)) {
                return serveLanAction(session, params);
            }
            if ("/".equals(uri) || "/push".equals(uri)) {
                return serveLanPushHtml();
            }
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "not found");
        } catch (Throwable t) {
            Log.w(TAG, "Proxy error for " + uri + ": " + t.getMessage());
            return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "text/plain", String.valueOf(t.getMessage()));
        }
    }

    @SuppressWarnings("unchecked")
    private Response serveJarProxy(Map<String, String> params, Map<String, String> reqHeaders) {
        if (reqHeaders != null) {
            for (Map.Entry<String, String> h : reqHeaders.entrySet()) {
                if (h.getKey() != null && h.getValue() != null && !params.containsKey(h.getKey())) {
                    params.put(h.getKey(), h.getValue());
                }
            }
        }
        Object[] rs = JarLoader.get().proxyInvoke(params);
        if (rs == null || rs.length < 3) {
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "proxy empty");
        }
        int code = (rs[0] instanceof Number) ? ((Number) rs[0]).intValue() : 200;
        String mime = rs[1] != null ? rs[1].toString() : "application/octet-stream";
        Response.Status status = Response.Status.lookup(code);
        if (status == null) status = Response.Status.OK;

        Response resp;
        if (rs[2] instanceof InputStream) {
            resp = newChunkedResponse(status, mime, (InputStream) rs[2]);
        } else if (rs[2] instanceof byte[]) {
            byte[] b = (byte[]) rs[2];
            resp = newFixedLengthResponse(status, mime, new ByteArrayInputStream(b), b.length);
        } else {
            String body = rs[2] != null ? rs[2].toString() : "";
            resp = newFixedLengthResponse(status, mime, body);
        }
        if (rs.length >= 4 && rs[3] instanceof Map) {
            Map<Object, Object> hdrs = (Map<Object, Object>) rs[3];
            for (Map.Entry<Object, Object> e : hdrs.entrySet()) {
                if (e.getKey() != null && e.getValue() != null) {
                    resp.addHeader(e.getKey().toString(), e.getValue().toString());
                }
            }
        }
        resp.addHeader("Access-Control-Allow-Origin", "*");
        return resp;
    }

    private Response serveMedia(String uri, Map<String, String> reqHeaders) throws Exception {
        String rest = uri.substring("/media/".length());
        String token = rest.contains("/") ? rest.substring(0, rest.indexOf('/')) : rest;
        MediaEntry entry = MEDIA_MAP.get(token);
        if (entry == null) {
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "unknown token");
        }
        Request.Builder rb = new Request.Builder().url(entry.url);
        boolean hasUa = false;
        for (Map.Entry<String, String> e : entry.headers.entrySet()) {
            if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
            rb.header(e.getKey(), e.getValue());
        }
        if (!hasUa) rb.header("User-Agent", HttpClients.TVBOX_UA);
        String range = reqHeaders.get("range");
        if (range != null && !range.isEmpty()) rb.header("Range", range);

        okhttp3.Response up = HttpClients.media().newCall(rb.build()).execute();
        ResponseBody body = up.body();
        if (!up.isSuccessful() || body == null) {
            up.close();
            return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "text/plain", "HTTP " + up.code());
        }
        String ct = up.header("Content-Type", "application/octet-stream");
        String finalUrl = up.request().url().toString();
        if ((ct != null && ct.toLowerCase(Locale.ROOT).contains("mpegurl"))
                || finalUrl.toLowerCase(Locale.ROOT).contains(".m3u8")) {
            String raw = body.string();
            up.close();
            if (raw.startsWith("\uFEFF")) raw = raw.substring(1);
            if (raw.trim().startsWith("#EXTM3U")) {
                String rewritten = rewriteM3u8(raw, finalUrl, token);
                Response r = newFixedLengthResponse(Response.Status.OK, "application/vnd.apple.mpegurl", rewritten);
                r.addHeader("Cache-Control", "no-cache");
                return r;
            }
            byte[] b = stripFakeImageTsPrefix(raw.getBytes(StandardCharsets.ISO_8859_1));
            return newFixedLengthResponse(Response.Status.OK, "video/mp2t", new ByteArrayInputStream(b), b.length);
        }
        Response.Status st = up.code() == 206 ? Response.Status.PARTIAL_CONTENT : Response.Status.OK;
        long len = body.contentLength();
        Response r = len >= 0
                ? newFixedLengthResponse(st, ct, body.byteStream(), len)
                : newChunkedResponse(st, ct, body.byteStream());
        String cr = up.header("Content-Range");
        if (cr != null) r.addHeader("Content-Range", cr);
        r.addHeader("Accept-Ranges", "bytes");
        return r;
    }

    private Response serveSegment(Map<String, String> params) throws Exception {
        String token = params.get("t");
        String encUrl = params.get("u");
        if (encUrl == null) return newFixedLengthResponse(Response.Status.BAD_REQUEST, "text/plain", "missing u");
        String targetUrl = b64UrlDecode(encUrl);
        MediaEntry entry = token != null ? MEDIA_MAP.get(token) : null;
        Request.Builder rb = new Request.Builder().url(targetUrl);
        boolean hasUa = false;
        if (entry != null) {
            for (Map.Entry<String, String> e : entry.headers.entrySet()) {
                if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
                rb.header(e.getKey(), e.getValue());
            }
        }
        if (!hasUa) rb.header("User-Agent", HttpClients.TVBOX_UA);

        try (okhttp3.Response up = HttpClients.media().newCall(rb.build()).execute()) {
            if (!up.isSuccessful() || up.body() == null) {
                return newFixedLengthResponse(Response.Status.INTERNAL_ERROR, "text/plain", "seg HTTP " + up.code());
            }
            byte[] raw = up.body().bytes();
            String sample = new String(raw, 0, Math.min(raw.length, 64), StandardCharsets.UTF_8);
            if (sample.startsWith("\uFEFF")) sample = sample.substring(1);
            if (sample.trim().startsWith("#EXTM3U")) {
                String text = new String(raw, StandardCharsets.UTF_8);
                if (text.startsWith("\uFEFF")) text = text.substring(1);
                String rewritten = rewriteM3u8(text, up.request().url().toString(), token != null ? token : "");
                return newFixedLengthResponse(Response.Status.OK, "application/vnd.apple.mpegurl", rewritten);
            }
            byte[] cleaned = stripFakeImageTsPrefix(raw);
            String mime = cleaned.length != raw.length || targetUrl.toLowerCase(Locale.ROOT).contains(".ts")
                    ? "video/mp2t"
                    : up.header("Content-Type", "application/octet-stream");
            return newFixedLengthResponse(Response.Status.OK, mime, new ByteArrayInputStream(cleaned), cleaned.length);
        }
    }

    private Response serveLocalFile(String relPath) {
        byte[] data = CloudDriveStore.get().resolveFileRequest(relPath);
        if (data == null) {
            return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain; charset=utf-8", "file not found");
        }
        String mime = relPath.toLowerCase(Locale.ROOT).endsWith(".json")
                ? "application/json; charset=utf-8"
                : "text/plain; charset=utf-8";
        Response r = newFixedLengthResponse(Response.Status.OK, mime, new ByteArrayInputStream(data), data.length);
        r.addHeader("Access-Control-Allow-Origin", "*");
        return r;
    }

    private Response serveImage(Map<String, String> params) throws Exception {
        String encUrl = params.get("u");
        if (encUrl == null) return newFixedLengthResponse(Response.Status.BAD_REQUEST, "text/plain", "missing u");
        String targetUrl = b64UrlDecode(encUrl);
        Map<String, String> customHdrs = IMAGE_HEADERS.get(targetUrl);
        String[] candidates = buildImageMirrorCandidates(targetUrl);
        int lastCode = 404;
        for (String candidate : candidates) {
            Request.Builder rb = new Request.Builder().url(candidate);
            boolean hasUa = false;
            boolean hasRef = false;
            if (customHdrs != null) {
                for (Map.Entry<String, String> e : customHdrs.entrySet()) {
                    if ("user-agent".equalsIgnoreCase(e.getKey())) hasUa = true;
                    if ("referer".equalsIgnoreCase(e.getKey())) hasRef = true;
                    rb.header(e.getKey(), e.getValue());
                }
            }
            if (!hasUa) rb.header("User-Agent", HttpClients.BROWSER_UA);
            rb.header("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8");
            if (!hasRef) {
                String referer = inferImageReferer(candidate);
                if (referer != null) rb.header("Referer", referer);
            }

            try (okhttp3.Response up = HttpClients.get().newCall(rb.build()).execute()) {
                lastCode = up.code();
                if (up.isSuccessful() && up.body() != null) {
                    byte[] data = up.body().bytes();
                    if (data.length > 0) {
                        String ct = up.header("Content-Type", "image/jpeg");
                        Response r = newFixedLengthResponse(Response.Status.OK, ct, new ByteArrayInputStream(data), data.length);
                        r.addHeader("Cache-Control", "public, max-age=3600");
                        return r;
                    }
                }
            } catch (Throwable ignored) {
            }
        }
        return newFixedLengthResponse(Response.Status.NOT_FOUND, "text/plain", "img " + lastCode);
    }

    private static String[] buildImageMirrorCandidates(String url) {
        String low = url.toLowerCase(Locale.ROOT);
        if (low.contains("doubanio.com/")) {
            java.util.LinkedHashSet<String> set = new java.util.LinkedHashSet<>();
            set.add(url);
            set.add(url.replaceFirst("(?i)https?://img\\d+\\.doubanio\\.com", "https://img1.doubanio.com"));
            set.add(url.replaceFirst("(?i)https?://img\\d+\\.doubanio\\.com", "https://img3.doubanio.com"));
            set.add(url.replaceFirst("(?i)https?://img\\d+\\.doubanio\\.com", "https://img9.doubanio.com"));
            return set.toArray(new String[0]);
        }
        return new String[]{url};
    }

    private Response serveLanAction(IHTTPSession session, Map<String, String> params) {
        try {
            if (Method.POST.equals(session.getMethod())) {
                Map<String, String> bodyMap = new HashMap<>();
                session.parseBody(bodyMap);
                params.putAll(session.getParms());
            }
        } catch (Throwable ignored) {
        }
        String doAction = params.get("do");
        PushListener listener = sPushListener;
        if ("config".equalsIgnoreCase(doAction) || "api".equalsIgnoreCase(doAction)) {
            String url = params.get("url");
            String name = params.get("name");
            if (url != null && !url.trim().isEmpty() && listener != null) {
                listener.onPushConfig(name != null ? name.trim() : "", url.trim());
                return newFixedLengthResponse(Response.Status.OK, "text/plain; charset=utf-8", "已推送配置到电视");
            }
        } else if ("search".equalsIgnoreCase(doAction)) {
            String kw = params.get("word");
            if (kw == null) kw = params.get("keyword");
            if (kw != null && !kw.trim().isEmpty() && listener != null) {
                listener.onPushSearch(kw.trim());
                return newFixedLengthResponse(Response.Status.OK, "text/plain; charset=utf-8", "已推送搜索词");
            }
        } else if ("cloud".equalsIgnoreCase(doAction)) {
            boolean replaceAll = "1".equals(params.get("replace"));
            CloudDriveStore.Config cfg = new CloudDriveStore.Config();
            CloudDriveStore.Config cur = CloudDriveStore.get().getCached();
            cfg.quarkCookie = replaceAll ? trimOrEmpty(params.get("quark_cookie")) : pickOrKeep(params.get("quark_cookie"), cur.quarkCookie);
            cfg.ucCookie = replaceAll ? trimOrEmpty(params.get("uc_cookie")) : pickOrKeep(params.get("uc_cookie"), cur.ucCookie);
            cfg.aliToken = replaceAll ? trimOrEmpty(params.get("ali_token")) : pickOrKeep(params.get("ali_token"), cur.aliToken);
            cfg.aliOpenToken = replaceAll ? trimOrEmpty(params.get("ali_open_token")) : pickOrKeep(params.get("ali_open_token"), cur.aliOpenToken);
            cfg.cookie115 = replaceAll ? trimOrEmpty(params.get("cookie_115")) : pickOrKeep(params.get("cookie_115"), cur.cookie115);
            cfg.baiduCookie = replaceAll ? trimOrEmpty(params.get("baidu_cookie")) : pickOrKeep(params.get("baidu_cookie"), cur.baiduCookie);
            cfg.tianyiCookie = replaceAll ? trimOrEmpty(params.get("tianyi_cookie")) : pickOrKeep(params.get("tianyi_cookie"), cur.tianyiCookie);
            cfg.cookie123 = replaceAll ? trimOrEmpty(params.get("cookie_123")) : pickOrKeep(params.get("cookie_123"), cur.cookie123);
            cfg.biliCookie = replaceAll ? trimOrEmpty(params.get("bili_cookie")) : pickOrKeep(params.get("bili_cookie"), cur.biliCookie);
            if (listener != null) {
                listener.onPushCloudDrive(cfg);
                return newFixedLengthResponse(Response.Status.OK, "text/html; charset=utf-8",
                        "<html><body style='background:#090b10;color:#34d399;font-family:sans-serif;padding:24px'><h3>已推送并同步网盘凭据</h3><a href='/' style='color:#f5a524'>返回推送中心</a></body></html>");
            }
        }
        return newFixedLengthResponse(Response.Status.OK, "text/plain; charset=utf-8", "ok");
    }

    private static String trimOrEmpty(String s) {
        return s == null ? "" : s.trim();
    }

    private static String pickOrKeep(String incoming, String existing) {
        if (incoming == null) return existing != null ? existing : "";
        String t = incoming.trim();
        return t.isEmpty() ? (existing != null ? existing : "") : t;
    }

    private Response serveLanPushHtml() {
        String html = "<!doctype html><html><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'>"
                + "<title>Dragonfly 局域网推送</title><style>body{background:#090b10;color:#f4f6fa;font-family:-apple-system,sans-serif;padding:20px;max-width:540px;margin:auto}"
                + "h2,h3{margin:16px 0 8px}input,textarea,button{width:100%;box-sizing:border-box;padding:11px 12px;margin:6px 0;border-radius:10px;border:1px solid #253047;background:#141925;color:#fff;font-size:14px}"
                + "button{background:#f5a524;color:#090b10;font-weight:700;border:none;cursor:pointer}hr{border:none;border-top:1px solid #1d2536;margin:20px 0}</style></head><body>"
                + "<h2>Dragonfly（蜻蜓）推送中心</h2>"
                + "<h3>1. 推送点播 / 直播配置</h3>"
                + "<form method='post' action='/action'><input type='hidden' name='do' value='config'>"
                + "<input name='name' placeholder='配置名称（选填，例如：饭太硬）'>"
                + "<input name='url' placeholder='TVBox 配置地址或 M3U 直播地址' required>"
                + "<button type='submit'>推送并导入配置</button></form>"
                + "<hr><h3>2. 远程搜片</h3>"
                + "<form method='post' action='/action'><input type='hidden' name='do' value='search'>"
                + "<input name='word' placeholder='输入片名远程搜片' required>"
                + "<button type='submit'>推送搜片</button></form>"
                + "<hr><h3>3. 预配置网盘凭据（默认留空项保留原值）</h3>"
                + "<form method='post' action='/action'><input type='hidden' name='do' value='cloud'>"
                + "<textarea name='quark_cookie' rows='2' placeholder='夸克网盘 Cookie'></textarea>"
                + "<textarea name='uc_cookie' rows='2' placeholder='UC 网盘 Cookie'></textarea>"
                + "<input name='ali_token' placeholder='阿里云盘 32位 Token'>"
                + "<input name='ali_open_token' placeholder='阿里云盘 Open Token（选填）'>"
                + "<input name='cookie_115' placeholder='115 网盘 Cookie'>"
                + "<input name='baidu_cookie' placeholder='百度网盘 Cookie'>"
                + "<input name='tianyi_cookie' placeholder='天翼云盘 Cookie'>"
                + "<input name='cookie_123' placeholder='123 云盘 Cookie / Token'>"
                + "<input name='bili_cookie' placeholder='哔哩哔哩 Cookie'>"
                + "<label style='display:flex;align-items:center;gap:8px;margin:8px 0;font-size:13px;color:#8d99ae'><input type='checkbox' name='replace' value='1' style='width:auto'>覆盖模式（留空项将被清空）</label>"
                + "<button type='submit'>推送网盘配置到本机</button></form></body></html>";
        return newFixedLengthResponse(Response.Status.OK, "text/html; charset=utf-8", html);
    }

    public static String rewriteM3u8(String manifest, String baseUrl, String token) {
        StringBuilder out = new StringBuilder(manifest.length() + 256);
        URL base = null;
        try {
            base = new URL(baseUrl);
        } catch (Throwable ignored) {
        }
        String[] lines = manifest.split("\\r?\\n");
        for (String line : lines) {
            String trimmed = line.trim();
            if (trimmed.isEmpty()) continue;
            if (trimmed.startsWith("#")) {
                if (trimmed.contains("URI=\"")) {
                    out.append(rewriteUriAttrs(line, base, token)).append('\n');
                } else {
                    out.append(line).append('\n');
                }
            } else {
                String abs = resolveUrl(base, trimmed);
                out.append(getBaseUrl())
                        .append("/seg?t=").append(token)
                        .append("&u=").append(b64UrlEncode(abs))
                        .append('\n');
            }
        }
        return out.toString();
    }

    private static String rewriteUriAttrs(String line, URL base, String token) {
        StringBuilder sb = new StringBuilder();
        int pos = 0;
        while (true) {
            int idx = line.indexOf("URI=\"", pos);
            if (idx < 0) {
                sb.append(line.substring(pos));
                break;
            }
            sb.append(line, pos, idx + 5);
            int end = line.indexOf('"', idx + 5);
            if (end < 0) {
                sb.append(line.substring(idx + 5));
                break;
            }
            String raw = line.substring(idx + 5, end);
            String abs = resolveUrl(base, raw);
            sb.append(getBaseUrl()).append("/seg?t=").append(token).append("&u=").append(b64UrlEncode(abs)).append('"');
            pos = end + 1;
        }
        return sb.toString();
    }

    private static String resolveUrl(URL base, String raw) {
        if (raw.startsWith("http://") || raw.startsWith("https://")) return raw;
        if (base != null) {
            try {
                return new URL(base, raw).toString();
            } catch (Throwable ignored) {
            }
        }
        return raw;
    }

    /**
     * Strips fake PNG/JPEG/GIF/BMP header prefixes from disguised MPEG-TS segments.
     */
    public static byte[] stripFakeImageTsPrefix(byte[] bytes) {
        if (bytes == null || bytes.length < 376) return bytes;
        if (bytes[0] == 0x47 && bytes[188] == 0x47) return bytes;
        boolean disguised = (bytes[0] == (byte) 0x89 && bytes[1] == 'P' && bytes[2] == 'N' && bytes[3] == 'G')
                || (bytes[0] == (byte) 0xFF && bytes[1] == (byte) 0xD8 && bytes[2] == (byte) 0xFF)
                || (bytes[0] == 'G' && bytes[1] == 'I' && bytes[2] == 'F')
                || (bytes[0] == 'B' && bytes[1] == 'M');
        if (!disguised) return bytes;
        int limit = Math.min(bytes.length - 376, 65536);
        for (int i = 1; i <= limit; i++) {
            if (bytes[i] == 0x47 && bytes[i + 188] == 0x47 && bytes[i + 376] == 0x47) {
                byte[] out = new byte[bytes.length - i];
                System.arraycopy(bytes, i, out, 0, out.length);
                return out;
            }
        }
        return bytes;
    }

    public static String inferImageReferer(String url) {
        try {
            URL u = new URL(url);
            String host = u.getHost().toLowerCase(Locale.ROOT);
            if (host.contains("douban")) return "https://movie.douban.com/";
            if (host.contains("hdslb.com") || host.contains("bilibili.com")) return "https://www.bilibili.com/";
            return u.getProtocol() + "://" + host + "/";
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static String b64UrlEncode(String s) {
        try {
            return Base64.encodeToString(s.getBytes(StandardCharsets.UTF_8), Base64.URL_SAFE | Base64.NO_WRAP | Base64.NO_PADDING);
        } catch (Throwable ignored) {
            return java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(s.getBytes(StandardCharsets.UTF_8));
        }
    }

    private static String b64UrlDecode(String s) {
        try {
            return new String(Base64.decode(s, Base64.URL_SAFE | Base64.NO_WRAP | Base64.NO_PADDING), StandardCharsets.UTF_8);
        } catch (Throwable ignored) {
            return new String(java.util.Base64.getUrlDecoder().decode(s), StandardCharsets.UTF_8);
        }
    }

    private static String detectLanIp(Context ctx) {
        String fallback = null;
        try {
            Enumeration<NetworkInterface> ifaces = NetworkInterface.getNetworkInterfaces();
            while (ifaces != null && ifaces.hasMoreElements()) {
                NetworkInterface nif = ifaces.nextElement();
                if (!nif.isUp() || nif.isLoopback()) continue;
                String name = nif.getName() != null ? nif.getName().toLowerCase(Locale.ROOT) : "";
                // Skip VPN tunnels & cellular interfaces so TV/Phone LAN Push picks true Wi-Fi/Ethernet IP!
                if (name.startsWith("tun") || name.startsWith("utun") || name.startsWith("ppp")
                        || name.startsWith("rmnet") || name.startsWith("ccmni") || name.startsWith("dummy")) {
                    continue;
                }
                Enumeration<InetAddress> addrs = nif.getInetAddresses();
                while (addrs.hasMoreElements()) {
                    InetAddress addr = addrs.nextElement();
                    if (addr instanceof Inet4Address && !addr.isLoopbackAddress()) {
                        String ip = addr.getHostAddress();
                        if (name.startsWith("wlan") || name.startsWith("eth") || name.startsWith("en")) {
                            return ip;
                        }
                        if (fallback == null) fallback = ip;
                    }
                }
            }
        } catch (Throwable ignored) {
        }
        if (fallback != null) return fallback;
        if (ctx != null) {
            try {
                WifiManager wm = (WifiManager) ctx.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
                if (wm != null) {
                    WifiInfo info = wm.getConnectionInfo();
                    int ip = info != null ? info.getIpAddress() : 0;
                    if (ip != 0) {
                        return String.format(Locale.US, "%d.%d.%d.%d",
                                ip & 0xff, (ip >> 8) & 0xff, (ip >> 16) & 0xff, (ip >> 24) & 0xff);
                    }
                }
            } catch (Throwable ignored) {
            }
        }
        return "127.0.0.1";
    }
}
