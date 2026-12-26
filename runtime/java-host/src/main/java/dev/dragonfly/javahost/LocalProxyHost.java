package dev.dragonfly.javahost;

import com.sun.net.httpserver.Headers;
import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetSocketAddress;
import java.net.URLDecoder;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.concurrent.Executors;

/**
 * Embedded loopback HTTP server (`127.0.0.1:<port>`) matching Android TVBox / FongMi / YingshiCang
 * LocalProxy semantics:
 * - `/proxy?...` -> invokes active spider `proxyLocal` or archive `com.github.catvod.spider.Proxy.proxy`
 * - `/file/<path>` -> serves configured Quark / UC / Aliyun / 115 / Baidu credential virtual files
 * - `/qr/<id>.png` -> serves intercepted netdisk QR login Bitmaps with `Cache-Control: no-store`
 */
public final class LocalProxyHost {
    public interface ProxyDispatcher {
        Object[] dispatch(Map<String, String> params) throws Exception;
    }

    private static volatile HttpServer server;
    private static volatile int boundPort = -1;
    private static volatile ProxyDispatcher activeDispatcher;

    private LocalProxyHost() {}

    public static synchronized int ensureStarted() {
        if (server != null && boundPort > 0) return boundPort;
        // Scan 9978..9999 (TVBox/FongMi/YingshiCang standard adjustPort range), fallback to ephemeral
        HttpServer srv = null;
        for (int port = 9978; port <= 9999; port++) {
            try {
                srv = HttpServer.create(new InetSocketAddress("127.0.0.1", port), 32);
                break;
            } catch (Throwable ignored) {
            }
        }
        if (srv == null) {
            try {
                srv = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 32);
            } catch (Throwable t) {
                throw new RuntimeException("Failed to start LocalProxyHost: " + t.getMessage(), t);
            }
        }
        srv.createContext("/proxy", LocalProxyHost::handleProxy);
        srv.createContext("/file", LocalProxyHost::handleVirtualFile);
        srv.createContext("/qr", LocalProxyHost::handleQrImage);
        srv.setExecutor(Executors.newCachedThreadPool(r -> {
            Thread t = new Thread(r, "dragonfly-javahost-proxy");
            t.setDaemon(true);
            return t;
        }));
        srv.start();
        server = srv;
        boundPort = srv.getAddress().getPort();
        com.github.catvod.Proxy.set(boundPort);
        return boundPort;
    }

    public static synchronized void stop() {
        HttpServer srv = server;
        server = null;
        boundPort = -1;
        if (srv != null) {
            try {
                srv.stop(0);
            } catch (Throwable ignored) {
            }
        }
    }

    public static int getPort() {
        return ensureStarted();
    }

    public static String getBaseUrl() {
        return "http://127.0.0.1:" + ensureStarted();
    }

    public static void setActiveDispatcher(ProxyDispatcher dispatcher) {
        activeDispatcher = dispatcher;
    }

    public static Object[] dispatchSpiderProxy(Map<String, String> params) throws Exception {
        ProxyDispatcher d = activeDispatcher;
        if (d == null) return null;
        return d.dispatch(params);
    }

    public static String normalizeProxyScheme(String rawUrl) {
        if (rawUrl == null) return "";
        String trimmed = rawUrl.trim();
        if (trimmed.startsWith("proxy://")) {
            String query = trimmed.substring("proxy://".length());
            if (query.startsWith("?")) query = query.substring(1);
            return getBaseUrl() + "/proxy?" + query;
        }
        if (trimmed.startsWith("http://127.0.0.1:9978/") && getPort() != 9978) {
            return getBaseUrl() + trimmed.substring("http://127.0.0.1:9978".length());
        }
        return trimmed;
    }

    private static void handleProxy(HttpExchange ex) throws IOException {
        try {
            Map<String, String> params = parseQuery(ex.getRequestURI().getRawQuery());
            // Standard TVBox / FongMi / YingshiCang port-discovery heartbeat: GET /proxy?do=ck -> 200 "ok"
            if ("ck".equals(params.get("do"))) {
                sendText(ex, 200, "text/plain", "ok");
                return;
            }
            // Forward incoming HTTP Range / Cookie / User-Agent headers in TVBox convention
            Headers reqHeaders = ex.getRequestHeaders();
            if (reqHeaders.containsKey("Range")) {
                params.put("range", reqHeaders.getFirst("Range"));
                params.put("Range", reqHeaders.getFirst("Range"));
            }
            if (reqHeaders.containsKey("User-Agent")) {
                params.put("user-agent", reqHeaders.getFirst("User-Agent"));
            }

            Object[] res = dispatchSpiderProxy(params);
            if (res == null || res.length < 3) {
                sendText(ex, 404, "text/plain", "Proxy handler returned empty response");
                return;
            }
            int status = (res[0] instanceof Number n) ? n.intValue() : 200;
            String mime = (res[1] != null && !String.valueOf(res[1]).isEmpty())
                    ? String.valueOf(res[1]) : "application/octet-stream";
            Object bodyObj = res[2];

            Headers respHeaders = ex.getResponseHeaders();
            respHeaders.set("Content-Type", mime);
            respHeaders.set("Access-Control-Allow-Origin", "*");
            long explicitContentLen = -1L;
            if (res.length >= 4 && res[3] instanceof Map<?, ?> hdrMap) {
                for (Map.Entry<?, ?> e : hdrMap.entrySet()) {
                    if (e.getKey() != null && e.getValue() != null) {
                        String k = String.valueOf(e.getKey());
                        String v = String.valueOf(e.getValue());
                        if ("content-length".equalsIgnoreCase(k)) {
                            try {
                                explicitContentLen = Long.parseLong(v.trim());
                            } catch (NumberFormatException ignored) {
                            }
                            continue;
                        }
                        respHeaders.set(k, v);
                    }
                }
            }

            if (bodyObj == null) {
                ex.sendResponseHeaders(status, -1);
                ex.close();
                return;
            }
            if (bodyObj instanceof byte[] bytes) {
                maybeNormalizeHlsContentType(respHeaders, mime, bytes);
                ex.sendResponseHeaders(status, bytes.length);
                try (OutputStream os = ex.getResponseBody()) {
                    os.write(bytes);
                }
            } else if (bodyObj instanceof String str) {
                byte[] bytes = str.getBytes(StandardCharsets.UTF_8);
                maybeNormalizeHlsContentType(respHeaders, mime, bytes);
                ex.sendResponseHeaders(status, bytes.length);
                try (OutputStream os = ex.getResponseBody()) {
                    os.write(bytes);
                }
            } else if (bodyObj instanceof InputStream is) {
                if (is instanceof ByteArrayInputStream bais) {
                    byte[] bytes = bais.readAllBytes();
                    maybeNormalizeHlsContentType(respHeaders, mime, bytes);
                    ex.sendResponseHeaders(status, bytes.length);
                    try (OutputStream os = ex.getResponseBody()) {
                        os.write(bytes);
                    }
                } else {
                    if ("m3u8".equalsIgnoreCase(params.get("do")) && isGenericMime(mime)) {
                        respHeaders.set("Content-Type", "application/vnd.apple.mpegurl");
                    }
                    ex.sendResponseHeaders(status, explicitContentLen > 0 ? explicitContentLen : 0);
                    try (InputStream in = is; OutputStream os = ex.getResponseBody()) {
                        byte[] buf = new byte[128 * 1024];
                        int n;
                        while ((n = in.read(buf)) > 0) {
                            os.write(buf, 0, n);
                        }
                    }
                }
            } else {
                byte[] bytes = String.valueOf(bodyObj).getBytes(StandardCharsets.UTF_8);
                maybeNormalizeHlsContentType(respHeaders, mime, bytes);
                ex.sendResponseHeaders(status, bytes.length);
                try (OutputStream os = ex.getResponseBody()) {
                    os.write(bytes);
                }
            }
        } catch (Throwable t) {
            sendText(ex, 500, "text/plain", "Proxy error: " + t.getMessage());
        }
    }

    private static void handleVirtualFile(HttpExchange ex) throws IOException {
        String path = ex.getRequestURI().getPath();
        String rel = path.startsWith("/file/") ? path.substring("/file/".length()) : "";
        byte[] data = HostRuntimeState.resolveVirtualFile(rel);
        if (data == null) {
            sendText(ex, 404, "text/plain", "Not found");
            return;
        }
        String ct = rel.endsWith(".json") ? "application/json; charset=utf-8" : "text/plain; charset=utf-8";
        ex.getResponseHeaders().set("Content-Type", ct);
        ex.sendResponseHeaders(200, data.length);
        try (OutputStream os = ex.getResponseBody()) {
            os.write(data);
        }
    }

    private static void handleQrImage(HttpExchange ex) throws IOException {
        String path = ex.getRequestURI().getPath();
        String reqId = "";
        if (path != null && path.startsWith("/qr/")) {
            reqId = path.substring("/qr/".length());
            if (reqId.endsWith(".png")) {
                reqId = reqId.substring(0, reqId.length() - 4);
            }
        }
        HostRuntimeState.QrPrompt qr = HostRuntimeState.findQrByIdOrPending(reqId);
        if (qr == null || qr.pngBytes == null || qr.pngBytes.length == 0) {
            sendText(ex, 404, "text/plain", "No QR");
            return;
        }
        ex.getResponseHeaders().set("Content-Type", "image/png");
        ex.getResponseHeaders().set("Cache-Control", "no-store");
        ex.sendResponseHeaders(200, qr.pngBytes.length);
        try (OutputStream os = ex.getResponseBody()) {
            os.write(qr.pngBytes);
        }
    }

    private static boolean isGenericMime(String mime) {
        if (mime == null || mime.isEmpty()) return true;
        String low = mime.toLowerCase(java.util.Locale.ROOT);
        return low.startsWith("application/octet-stream")
                || low.startsWith("text/plain")
                || low.startsWith("text/html");
    }

    private static void maybeNormalizeHlsContentType(Headers respHeaders, String mime, byte[] bytes) {
        if (!isGenericMime(mime) || bytes == null || bytes.length < 7) return;
        int off = 0;
        if (bytes.length >= 3 && (bytes[0] & 0xFF) == 0xEF && (bytes[1] & 0xFF) == 0xBB && (bytes[2] & 0xFF) == 0xBF) {
            off = 3;
        }
        while (off < bytes.length && (bytes[off] == ' ' || bytes[off] == '\t' || bytes[off] == '\r' || bytes[off] == '\n')) {
            off++;
        }
        if (off + 7 <= bytes.length
                && bytes[off] == '#'
                && bytes[off + 1] == 'E'
                && bytes[off + 2] == 'X'
                && bytes[off + 3] == 'T'
                && bytes[off + 4] == 'M'
                && bytes[off + 5] == '3'
                && bytes[off + 6] == 'U') {
            respHeaders.set("Content-Type", "application/vnd.apple.mpegurl");
        }
    }

    private static void sendText(HttpExchange ex, int status, String ct, String msg) throws IOException {
        byte[] b = msg.getBytes(StandardCharsets.UTF_8);
        ex.getResponseHeaders().set("Content-Type", ct + "; charset=utf-8");
        ex.sendResponseHeaders(status, b.length);
        try (OutputStream os = ex.getResponseBody()) {
            os.write(b);
        }
    }

    private static Map<String, String> parseQuery(String rawQuery) {
        Map<String, String> out = new LinkedHashMap<>();
        if (rawQuery == null || rawQuery.isEmpty()) return out;
        for (String pair : rawQuery.split("&")) {
            if (pair.isEmpty()) continue;
            int eq = pair.indexOf('=');
            try {
                String k = eq >= 0 ? URLDecoder.decode(pair.substring(0, eq), StandardCharsets.UTF_8)
                        : URLDecoder.decode(pair, StandardCharsets.UTF_8);
                String v = eq >= 0 ? URLDecoder.decode(pair.substring(eq + 1), StandardCharsets.UTF_8) : "";
                out.put(k, v);
            } catch (Throwable ignored) {
            }
        }
        return out;
    }
}
