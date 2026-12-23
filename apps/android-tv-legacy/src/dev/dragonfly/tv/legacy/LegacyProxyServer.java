package dev.dragonfly.tv.legacy;

import android.util.Log;

import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URLDecoder;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Pure-JDK loopback-only HTTP server on 127.0.0.1:9978..9999 for Android 4.4 Legacy TV,
 * serving `/proxy?...` directly into `LegacyJarLoader.proxyInvoke(params)`.
 */
public final class LegacyProxyServer {
    private static final String TAG = "LegacyProxyServer";
    private static volatile int sPort = 9978;
    private static volatile boolean sRunning = false;
    private static final ExecutorService WORKERS = Executors.newCachedThreadPool();

    private LegacyProxyServer() {
    }

    public static int getPort() {
        return sPort;
    }

    public static String getProxyUrl() {
        return "http://127.0.0.1:" + sPort + "/proxy";
    }

    public static String normalizeProxyScheme(String rawUrl) {
        if (rawUrl == null) return "";
        String t = rawUrl.trim();
        if (t.startsWith("proxy://")) {
            return getProxyUrl() + "?" + t.substring("proxy://".length());
        }
        return t;
    }

    public static synchronized void startIfNeeded() {
        if (sRunning) return;
        for (int p = 9978; p <= 9999; p++) {
            try {
                final ServerSocket server = new ServerSocket(p, 32, InetAddress.getByName("127.0.0.1"));
                sPort = p;
                sRunning = true;
                Thread acceptThread = new Thread(new Runnable() {
                    @Override
                    public void run() {
                        while (sRunning) {
                            try {
                                final Socket client = server.accept();
                                WORKERS.execute(new Runnable() {
                                    @Override
                                    public void run() {
                                        handleClient(client);
                                    }
                                });
                            } catch (Throwable ignored) {
                            }
                        }
                    }
                }, "legacy-proxy-accept");
                acceptThread.setDaemon(true);
                acceptThread.start();
                Log.i(TAG, "LegacyProxyServer bound to 127.0.0.1:" + p);
                return;
            } catch (Throwable ignored) {
            }
        }
    }

    @SuppressWarnings("unchecked")
    private static void handleClient(Socket socket) {
        try {
            socket.setSoTimeout(10000);
            BufferedReader reader = new BufferedReader(new InputStreamReader(socket.getInputStream(), "UTF-8"));
            String reqLine = reader.readLine();
            if (reqLine == null || reqLine.isEmpty()) return;
            String[] parts = reqLine.split(" ");
            if (parts.length < 2) return;
            String target = parts[1];

            Map<String, String> params = new HashMap<String, String>();
            String headerLine;
            while ((headerLine = reader.readLine()) != null && !headerLine.isEmpty()) {
                int colon = headerLine.indexOf(':');
                if (colon > 0) {
                    params.put(headerLine.substring(0, colon).trim().toLowerCase(), headerLine.substring(colon + 1).trim());
                }
            }

            OutputStream out = socket.getOutputStream();
            if (!target.startsWith("/proxy")) {
                writeSimple(out, 404, "text/plain", "not found".getBytes("UTF-8"), null);
                return;
            }
            int qIdx = target.indexOf('?');
            if (qIdx >= 0 && qIdx + 1 < target.length()) {
                String query = target.substring(qIdx + 1);
                for (String pair : query.split("&")) {
                    int eq = pair.indexOf('=');
                    if (eq > 0) {
                        String k = URLDecoder.decode(pair.substring(0, eq), "UTF-8");
                        String v = URLDecoder.decode(pair.substring(eq + 1), "UTF-8");
                        params.put(k, v);
                    }
                }
            }

            Object[] rs = LegacyJarLoader.get().proxyInvoke(params);
            if (rs == null || rs.length < 3) {
                writeSimple(out, 404, "text/plain", "proxy empty".getBytes("UTF-8"), null);
                return;
            }
            int code = (rs[0] instanceof Number) ? ((Number) rs[0]).intValue() : 200;
            String mime = rs[1] != null ? rs[1].toString() : "application/octet-stream";
            Map<Object, Object> extraHdrs = (rs.length >= 4 && rs[3] instanceof Map)
                    ? (Map<Object, Object>) rs[3] : null;
            byte[] body;
            if (rs[2] instanceof InputStream) {
                InputStream in = (InputStream) rs[2];
                try {
                    ByteArrayOutputStream bos = new ByteArrayOutputStream();
                    byte[] buf = new byte[8192];
                    int n;
                    while ((n = in.read(buf)) > 0) {
                        bos.write(buf, 0, n);
                    }
                    body = bos.toByteArray();
                } finally {
                    in.close();
                }
            } else if (rs[2] instanceof byte[]) {
                body = (byte[]) rs[2];
            } else {
                body = (rs[2] != null ? rs[2].toString() : "").getBytes("UTF-8");
            }
            writeSimple(out, code, mime, body, extraHdrs);
        } catch (Throwable ignored) {
        } finally {
            try {
                socket.close();
            } catch (Throwable ignored) {
            }
        }
    }

    private static void writeSimple(OutputStream out, int code, String mime, byte[] body, Map<Object, Object> extra) throws Exception {
        StringBuilder sb = new StringBuilder();
        sb.append("HTTP/1.1 ").append(code).append(" OK\r\n");
        sb.append("Content-Type: ").append(mime).append("\r\n");
        sb.append("Content-Length: ").append(body.length).append("\r\n");
        sb.append("Connection: close\r\n");
        if (extra != null) {
            for (Map.Entry<Object, Object> e : extra.entrySet()) {
                if (e.getKey() != null && e.getValue() != null) {
                    String k = e.getKey().toString();
                    if (!"content-length".equalsIgnoreCase(k) && !"connection".equalsIgnoreCase(k)) {
                        sb.append(k).append(": ").append(e.getValue().toString()).append("\r\n");
                    }
                }
            }
        }
        sb.append("\r\n");
        out.write(sb.toString().getBytes("UTF-8"));
        out.write(body);
        out.flush();
    }
}
