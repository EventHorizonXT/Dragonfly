package dev.dragonfly.javahost;

import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

import javax.net.ssl.SSLContext;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.file.Files;
import java.security.MessageDigest;
import java.security.SecureRandom;
import java.security.cert.X509Certificate;
import java.time.Duration;
import java.util.Locale;

/**
 * Downloads, unwraps (fake JPG/PNG disguised spider JARs!), verifies MD5, and SHA-256 caches
 * TVBox / FongMi / YingshiCang spider `.jar` archives.
 */
public final class JarSpecDownloader {
    public static final class DownloadedJar {
        public final File file;
        public final String sha256;
        public final String sourceUrl;

        public DownloadedJar(File file, String sha256, String sourceUrl) {
            this.file = file;
            this.sha256 = sha256;
            this.sourceUrl = sourceUrl;
        }
    }

    private static volatile OkHttpClient client;

    private JarSpecDownloader() {}

    public static OkHttpClient httpClient() {
        if (client != null) return client;
        synchronized (JarSpecDownloader.class) {
            if (client != null) return client;
            OkHttpClient.Builder b = new OkHttpClient.Builder()
                    .connectTimeout(Duration.ofSeconds(15))
                    .readTimeout(Duration.ofSeconds(45))
                    .followRedirects(true)
                    .followSslRedirects(true);
            try {
                X509TrustManager tm = new X509TrustManager() {
                    @Override public void checkClientTrusted(X509Certificate[] c, String a) {}
                    @Override public void checkServerTrusted(X509Certificate[] c, String a) {}
                    @Override public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; }
                };
                SSLContext sc = SSLContext.getInstance("TLS");
                sc.init(null, new TrustManager[]{tm}, new SecureRandom());
                b.sslSocketFactory(sc.getSocketFactory(), tm);
                b.hostnameVerifier((h, s) -> true);
            } catch (Throwable ignored) {
            }
            client = b.build();
            return client;
        }
    }

    /** Parses `"https://example.com/fan.jpg;md5;ABCD1234"` into `[url, expectedMd5LowerHexOrEmpty]`. */
    public static String[] parseSpiderSpec(String spec) {
        if (spec == null) return new String[]{"", ""};
        String trimmed = spec.trim();
        String[] parts = trimmed.split(";");
        String url = parts.length > 0 ? parts[0].trim() : "";
        String md5 = "";
        for (int i = 1; i + 1 < parts.length; i++) {
            if ("md5".equalsIgnoreCase(parts[i].trim())) {
                String candidate = parts[i + 1].trim().toLowerCase(Locale.ROOT);
                // Strictly require 32-char hex MD5 to prevent path traversal or invalid filename chars
                if (isValidMd5Hex(candidate)) {
                    md5 = candidate;
                }
                break;
            }
        }
        return new String[]{url, md5};
    }

    private static boolean isValidMd5Hex(String s) {
        if (s == null || s.length() != 32) return false;
        for (int i = 0; i < 32; i++) {
            char c = s.charAt(i);
            boolean hex = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
            if (!hex) return false;
        }
        return true;
    }

    /** Strips fake JPEG/PNG/GIF/text header prefixes before ZIP magic `PK\x03\x04`. */
    public static byte[] stripDisguisedJarPrefix(byte[] raw) {
        if (raw == null || raw.length < 4) return raw;
        if (raw[0] == 'P' && raw[1] == 'K' && raw[2] == 0x03 && raw[3] == 0x04) {
            return raw;
        }
        int limit = Math.min(raw.length - 4, 2 * 1024 * 1024);
        for (int i = 1; i <= limit; i++) {
            if (raw[i] == 'P' && raw[i + 1] == 'K' && raw[i + 2] == 0x03 && raw[i + 3] == 0x04) {
                byte[] out = new byte[raw.length - i];
                System.arraycopy(raw, i, out, 0, out.length);
                return out;
            }
        }
        return raw;
    }

    public static DownloadedJar resolve(String spiderSpec) throws Exception {
        String[] parsed = parseSpiderSpec(spiderSpec);
        String url = parsed[0];
        String expectedMd5 = parsed[1];
        if (url.isEmpty()) {
            throw new IllegalArgumentException("Empty spider jar URL");
        }

        File jarsDir = new File(HostRuntimeState.getCacheDir(), "jars");
        jarsDir.mkdirs();

        // Support local file paths directly (offline repos & tests)
        if (url.startsWith("file://") || url.startsWith("/")) {
            File local = new File(url.startsWith("file://") ? url.substring("file://".length()) : url);
            byte[] cleaned = stripDisguisedJarPrefix(Files.readAllBytes(local.toPath()));
            String sha = sha256Hex(cleaned);
            File cached = new File(jarsDir, sha + ".jar");
            if (!cached.isFile()) {
                atomicWrite(cached, cleaned);
            }
            return new DownloadedJar(cached, sha, url);
        }

        // Fast-path: if MD5 is provided and we already cached `<md5>.jar`, reuse immediately!
        if (!expectedMd5.isEmpty()) {
            File md5Cached = new File(jarsDir, "md5_" + expectedMd5 + ".jar");
            if (md5Cached.isFile() && md5Cached.length() > 100) {
                byte[] existing = Files.readAllBytes(md5Cached.toPath());
                return new DownloadedJar(md5Cached, sha256Hex(existing), url);
            }
        }

        // URL-keyed cache fallback when no MD5 (refresh if > 6 hours old)
        String urlKey = sha256Hex(url.getBytes(java.nio.charset.StandardCharsets.UTF_8)).substring(0, 24);
        File urlCached = new File(jarsDir, "url_" + urlKey + ".jar");
        if (expectedMd5.isEmpty() && urlCached.isFile() && urlCached.length() > 100
                && (System.currentTimeMillis() - urlCached.lastModified()) < 6 * 3600_000L) {
            byte[] existing = Files.readAllBytes(urlCached.toPath());
            return new DownloadedJar(urlCached, sha256Hex(existing), url);
        }

        Request req = new Request.Builder()
                .url(url)
                .header("User-Agent", "okhttp/3.15")
                .build();
        byte[] raw;
        try (Response resp = httpClient().newCall(req).execute()) {
            if (!resp.isSuccessful()) {
                throw new IllegalStateException("HTTP " + resp.code() + " downloading spider jar: " + url);
            }
            ResponseBody body = resp.body();
            if (body == null) throw new IllegalStateException("Empty spider jar body");
            raw = body.bytes();
        }

        byte[] cleaned = stripDisguisedJarPrefix(raw);
        if (cleaned.length < 22 || cleaned[0] != 'P' || cleaned[1] != 'K') {
            throw new IllegalStateException("Spider jar is not a valid ZIP/DEX archive (" + cleaned.length + " bytes): " + url);
        }
        String sha = sha256Hex(cleaned);
        boolean md5Verified = false;
        if (!expectedMd5.isEmpty()) {
            String rawMd5 = md5Hex(raw);
            String cleanedMd5 = md5Hex(cleaned);
            md5Verified = expectedMd5.equals(rawMd5) || expectedMd5.equals(cleanedMd5);
        }
        File target;
        if (md5Verified) {
            target = new File(jarsDir, "md5_" + expectedMd5 + ".jar");
        } else if (!expectedMd5.isEmpty()) {
            // Do not poison `md5_<expected>.jar` with unverified/mismatched bytes; cache by content SHA-256 instead
            target = new File(jarsDir, sha + ".jar");
        } else {
            target = urlCached;
        }
        atomicWrite(target, cleaned);
        return new DownloadedJar(target, sha, url);
    }

    private static void atomicWrite(File target, byte[] data) throws Exception {
        File tmp = new File(target.getParentFile(), target.getName() + ".tmp." + Thread.currentThread().getId());
        try (FileOutputStream fos = new FileOutputStream(tmp)) {
            fos.write(data);
            fos.flush();
        }
        if (!tmp.renameTo(target)) {
            Files.write(target.toPath(), data);
            tmp.delete();
        }
    }

    public static String md5Hex(byte[] data) {
        try {
            MessageDigest md = MessageDigest.getInstance("MD5");
            byte[] d = md.digest(data);
            StringBuilder sb = new StringBuilder(d.length * 2);
            for (byte b : d) sb.append(String.format("%02x", b & 0xFF));
            return sb.toString();
        } catch (Throwable t) {
            return "";
        }
    }

    public static String sha256Hex(byte[] data) {
        try {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] d = md.digest(data);
            StringBuilder sb = new StringBuilder(d.length * 2);
            for (byte b : d) sb.append(String.format("%02x", b & 0xFF));
            return sb.toString();
        } catch (Throwable t) {
            return Integer.toHexString(java.util.Arrays.hashCode(data));
        }
    }
}
