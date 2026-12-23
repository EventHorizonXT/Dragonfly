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

import java.net.URL;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Hidden Android WebView media sniffer for `parse=1` / `jx=1` web player URLs.
 * - Inspects strictly URL paths (never misclassifies `?url=xxx.m3u8` HTML parse pages!)
 * - Returns a CancelHandle so rapid episode switches or Activity exit immediately destroy WebView.
 */
public final class WebViewSniffer {
    public interface Callback {
        void onFound(String streamUrl, HashMap<String, String> headers);
        void onFailed(String reason);
    }

    public interface CancelHandle {
        void cancel();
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

    /**
     * Returns true ONLY when the URL path itself identifies a playable media stream
     * (never matching `.m3u8` inside a query parameter of an HTML parser page!).
     */
    public static boolean looksLikeDirectVideo(String url) {
        if (url == null) return false;
        if (isLocalProxyUrl(url)) return true;
        String low = url.trim().toLowerCase(Locale.ROOT);
        if (!(low.startsWith("http://") || low.startsWith("https://"))) return false;
        String path = low.split("[?#]", 2)[0];
        if (path.endsWith(".html") || path.endsWith(".htm") || path.endsWith(".shtml")
                || path.endsWith(".js") || path.endsWith(".css") || path.endsWith(".png")
                || path.endsWith(".jpg") || path.endsWith(".jpeg") || path.endsWith(".gif")
                || path.endsWith(".ico") || path.endsWith(".woff") || path.endsWith(".svg")
                || path.endsWith(".json")) {
            return false;
        }
        return path.endsWith(".m3u8")
                || path.endsWith(".mp4")
                || path.endsWith(".flv")
                || path.endsWith(".mpd")
                || path.endsWith(".mkv")
                || path.endsWith(".ts")
                || path.contains("/playm3u8")
                || path.contains("/hls/")
                || low.contains("mime=video");
    }

    /**
     * Returns true ONLY when the URL is clearly a web player/portal page that requires
     * third-party TVBox JSON `parses` or WebView sniffing (never leaking private CDN/cloud URLs).
     */
    public static boolean isKnownWebPlayerPage(String url) {
        if (url == null) return false;
        String low = url.trim().toLowerCase(Locale.ROOT);
        if (!(low.startsWith("http://") || low.startsWith("https://"))) return false;
        if (isLocalProxyUrl(low) || looksLikeDirectVideo(low)) return false;
        String path = low.split("[?#]", 2)[0];
        if (path.endsWith(".html") || path.endsWith(".htm") || path.endsWith(".shtml")) {
            return true;
        }
        try {
            String host = new URL(low).getHost().toLowerCase(Locale.ROOT);
            return host.endsWith("v.qq.com")
                    || host.endsWith("iqiyi.com")
                    || host.endsWith("youku.com")
                    || host.endsWith("mgtv.com")
                    || host.endsWith("bilibili.com")
                    || host.endsWith("le.com")
                    || host.endsWith("sohu.com")
                    || host.endsWith("pptv.com")
                    || host.endsWith("1905.com")
                    || host.endsWith("ixigua.com")
                    || host.endsWith("acfun.cn");
        } catch (Throwable ignored) {
            return false;
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    public static CancelHandle sniff(Context context, String pageUrl, Map<String, String> extraHeaders, long timeoutMs, Callback cb) {
        Handler main = new Handler(Looper.getMainLooper());
        AtomicBoolean done = new AtomicBoolean(false);
        final WebView[] wvHolder = new WebView[1];
        final Runnable[] timeoutHolder = new Runnable[1];

        Runnable cleanup = () -> {
            WebView wv = wvHolder[0];
            wvHolder[0] = null;
            if (wv != null) {
                try {
                    wv.stopLoading();
                    wv.destroy();
                } catch (Throwable ignored) {
                }
            }
        };

        main.post(() -> {
            if (done.get()) return;
            WebView wv;
            try {
                wv = new WebView(context.getApplicationContext());
                wvHolder[0] = wv;
            } catch (Throwable t) {
                if (done.compareAndSet(false, true)) {
                    cb.onFailed("WebView 不可用: " + t.getMessage());
                }
                return;
            }
            WebSettings ws = wv.getSettings();
            ws.setJavaScriptEnabled(true);
            ws.setDomStorageEnabled(true);
            ws.setMediaPlaybackRequiresUserGesture(false);
            ws.setMixedContentMode(WebSettings.MIXED_CONTENT_ALWAYS_ALLOW);
            ws.setUserAgentString(HttpClients.BROWSER_UA);

            Runnable timeoutTask = () -> {
                if (done.compareAndSet(false, true)) {
                    cleanup.run();
                    cb.onFailed("网页嗅探超时，未捕获到可播放视频流");
                }
            };
            timeoutHolder[0] = timeoutTask;
            main.postDelayed(timeoutTask, timeoutMs);

            wv.setWebViewClient(new WebViewClient() {
                @Override
                public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                    if (done.get() || request == null || request.getUrl() == null) {
                        return super.shouldInterceptRequest(view, request);
                    }
                    String reqUrl = request.getUrl().toString();
                    // Never mistake the initial HTML page URL itself for a sniffed video stream!
                    if (reqUrl.equals(pageUrl)) {
                        return super.shouldInterceptRequest(view, request);
                    }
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

        return () -> {
            if (done.compareAndSet(false, true)) {
                main.post(() -> {
                    if (timeoutHolder[0] != null) main.removeCallbacks(timeoutHolder[0]);
                    cleanup.run();
                });
            }
        };
    }
}
