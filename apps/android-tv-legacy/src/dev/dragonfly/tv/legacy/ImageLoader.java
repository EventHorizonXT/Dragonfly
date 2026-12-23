package dev.dragonfly.tv.legacy;

import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.os.Handler;
import android.os.Looper;
import android.util.LruCache;
import android.widget.ImageView;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Lightweight, OOM-safe poster loader for low-RAM Android 4.4 TV boxes.
 */
public final class ImageLoader {
    private static final ExecutorService POOL = Executors.newFixedThreadPool(4);
    private static final Handler MAIN = new Handler(Looper.getMainLooper());
    private static final LruCache<String, Bitmap> CACHE;

    static {
        int maxKb = (int) (Runtime.getRuntime().maxMemory() / 1024L);
        int cacheKb = Math.max(4096, Math.min(24576, maxKb / 8));
        CACHE = new LruCache<String, Bitmap>(cacheKb) {
            @Override
            protected int sizeOf(String key, Bitmap value) {
                return value.getByteCount() / 1024;
            }
        };
    }

    public static void load(final ImageView view, final String rawUrl) {
        final String url = normalizeUrl(rawUrl);
        view.setTag(url);
        if (url.length() == 0) {
            view.setImageBitmap(null);
            return;
        }
        Bitmap cached = CACHE.get(url);
        if (cached != null && !cached.isRecycled()) {
            view.setImageBitmap(cached);
            return;
        }
        view.setImageBitmap(null);
        POOL.execute(new Runnable() {
            @Override
            public void run() {
                final Bitmap bmp = fetchDownsampled(url, 260, 390);
                if (bmp == null) {
                    return;
                }
                CACHE.put(url, bmp);
                MAIN.post(new Runnable() {
                    @Override
                    public void run() {
                        if (url.equals(view.getTag())) {
                            view.setImageBitmap(bmp);
                        }
                    }
                });
            }
        });
    }

    private static String normalizeUrl(String raw) {
        if (raw == null) return "";
        String t = raw.trim();
        if (t.startsWith("//")) return "https:" + t;
        if (t.startsWith("http://") || t.startsWith("https://")) return t;
        return "";
    }

    private static Bitmap fetchDownsampled(String urlStr, int reqW, int reqH) {
        HttpURLConnection conn = null;
        InputStream in = null;
        try {
            // Always route through Rust LocalMediaProxy over local HTTP so Android 4.4 (API 19)
            // bypasses obsolete TLS 1.0/1.1 & expired root CAs and gains Douban/Referer handling.
            String target = CoreBridge.proxyImageSync(urlStr);
            if (target == null || target.length() == 0) {
                target = urlStr;
            }
            URL u = new URL(target);
            conn = (HttpURLConnection) u.openConnection();
            conn.setConnectTimeout(6000);
            conn.setReadTimeout(8000);
            conn.setRequestProperty("User-Agent", "DragonflyTV/26.12.23 (Android)");
            if (conn.getResponseCode() >= 400) {
                return null;
            }
            in = conn.getInputStream();
            ByteArrayOutputStream bos = new ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            int n;
            int total = 0;
            while ((n = in.read(buf)) > 0) {
                total += n;
                if (total > 2 * 1024 * 1024) {
                    return null;
                }
                bos.write(buf, 0, n);
            }
            byte[] data = bos.toByteArray();

            BitmapFactory.Options opts = new BitmapFactory.Options();
            opts.inJustDecodeBounds = true;
            BitmapFactory.decodeByteArray(data, 0, data.length, opts);

            int sample = 1;
            while (opts.outWidth / sample > reqW * 2 && opts.outHeight / sample > reqH * 2) {
                sample *= 2;
            }
            opts.inJustDecodeBounds = false;
            opts.inSampleSize = sample;
            opts.inPreferredConfig = Bitmap.Config.RGB_565;
            return BitmapFactory.decodeByteArray(data, 0, data.length, opts);
        } catch (Throwable ignored) {
            return null;
        } finally {
            try { if (in != null) in.close(); } catch (Throwable ignored) {}
            if (conn != null) conn.disconnect();
        }
    }
}
