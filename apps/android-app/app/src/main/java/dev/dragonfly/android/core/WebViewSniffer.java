package dev.dragonfly.android.core;

import android.annotation.SuppressLint;
import android.content.Context;
import android.net.http.SslError;
import android.os.Handler;
import android.os.Looper;
import android.webkit.SslErrorHandler;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;

import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Hidden Android WebView media sniffer (matching FongMi TV / TVBox sniffing behavior)
 * for `parse=1` / `jx=1` web player URLs. Intercepts `.m3u8`, `.mp4`, `.flv`, `.mpd`,
 * and video MIME streams along with their exact captured HTTP request headers.
 */
public final class WebViewSniffer {
    public interface Callback {
        void onFound(String streamUrl, HashMap<String, String> headers);
        void onFailed(String reason);
    }

    private WebViewSniffer() {
    }

    public static boolean isLocalProxyUrl(String url) {
        if (url == null) return false;
        String low = url.trim().toLowerCase(Locale.ROOT);
        return low.startsWith("http://127.0.0.1:")
                || low.startsWith("http://localhost:")
                || low.startsWith("proxy://");
    }

    public static boolean looksLikeDirectVideo(String url) {
        if (url == null) return false;
        if (isLocalProxyUrl(url)) return true;
        String low = url.toLowerCase(Locale.ROOT);
        if (!(low.startsWith("http://") || low.startsWith("https://"))) return false;
        if (low.contains(".js") || low.contains(".css") || low.contains(".png")
                || low.contains(".jpg") || low.contains(".jpeg") || low.contains(".gif")
                || low.contains(".ico") || low.contains(".woff") || low.contains(".svg")) {
            return false;
        }
        String path = low.split("[?#]", 2)[0];
        return path.endsWith(".m3u8")
                || path.endsWith(".mp4")
                || path.endsWith(".flv")
                || path.endsWith(".mpd")
                || path.endsWith(".mkv")
                || path.endsWith(".ts")
                || low.contains(".m3u8?")
                || low.contains(".mp4?")
                || low.contains("m3u8")
                || low.contains("/playm3u8")
                || low.contains("/hls/")
                || low.contains("mime=video");
    }

    @SuppressLint("SetJavaScriptEnabled")
    public static void sniff(Context context, String pageUrl, Map<String, String> extraHeaders, long timeoutMs, Callback cb) {
        Handler main = new Handler(Looper.getMainLooper());
        main.post(() -> {
            AtomicBoolean done = new AtomicBoolean(false);
            WebView wv;
            try {
                wv = new WebView(context.getApplicationContext());
            } catch (Throwable t) {
                cb.onFailed("WebView 不可用: " + t.getMessage());
                return;
            }
            WebSettings ws = wv.getSettings();
            ws.setJavaScriptEnabled(true);
            ws.setDomStorageEnabled(true);
            ws.setMediaPlaybackRequiresUserGesture(false);
            ws.setMixedContentMode(WebSettings.MIXED_CONTENT_ALWAYS_ALLOW);
            ws.setUserAgentString(HttpClients.BROWSER_UA);

            Runnable cleanup = () -> {
                try {
                    wv.stopLoading();
                    wv.destroy();
                } catch (Throwable ignored) {
                }
            };

            Runnable timeoutTask = () -> {
                if (done.compareAndSet(false, true)) {
                    cleanup.run();
                    cb.onFailed("网页嗅探超时，未捕获到可播放视频流");
                }
            };
            main.postDelayed(timeoutTask, timeoutMs);

            wv.setWebViewClient(new WebViewClient() {
                @Override
                public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                    if (done.get() || request == null || request.getUrl() == null) {
                        return super.shouldInterceptRequest(view, request);
                    }
                    String reqUrl = request.getUrl().toString();
                    if (looksLikeDirectVideo(reqUrl)) {
                        if (done.compareAndSet(false, true)) {
                            HashMap<String, String> hdrs = new HashMap<>();
                            Map<String, String> rh = request.getRequestHeaders();
                            if (rh != null) hdrs.putAll(rh);
                            if (!hdrs.containsKey("Referer")) hdrs.put("Referer", pageUrl);
                            main.removeCallbacks(timeoutTask);
                            main.post(() -> {
                                cleanup.run();
                                cb.onFound(reqUrl, hdrs);
                            });
                        }
                    }
                    return super.shouldInterceptRequest(view, request);
                }

                @SuppressLint("WebViewClientOnReceivedSslError")
                @Override
                public void onReceivedSslError(WebView view, SslErrorHandler handler, SslError error) {
                    handler.proceed();
                }
            });

            if (extraHeaders != null && !extraHeaders.isEmpty()) {
                wv.loadUrl(pageUrl, extraHeaders);
            } else {
                wv.loadUrl(pageUrl);
            }
        });
    }
}
