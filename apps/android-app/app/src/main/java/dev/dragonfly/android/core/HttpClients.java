package dev.dragonfly.android.core;

import android.annotation.SuppressLint;

import java.security.SecureRandom;
import java.security.cert.X509Certificate;
import java.util.concurrent.TimeUnit;

import javax.net.ssl.SSLContext;
import javax.net.ssl.TrustManager;
import javax.net.ssl.X509TrustManager;

import okhttp3.OkHttpClient;

/**
 * Shared OkHttpClient configured for TVBox/FongMi reliability:
 * - Follows HTTP/HTTPS and cross-protocol redirects (HTTPS -> HTTP common on Chinese CDNs)
 * - Relaxed TLS trust for self-signed / expired third-party video CDN certificates
 * - Reasonable connect/read timeouts
 */
public final class HttpClients {
    public static final String TVBOX_UA = "okhttp/3.15";
    public static final String BROWSER_UA =
            "Mozilla/5.0 (Linux; Android 13; Mobile) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36";

    private static volatile OkHttpClient sClient;
    private static volatile OkHttpClient sMediaClient;

    private HttpClients() {
    }

    public static OkHttpClient get() {
        if (sClient == null) {
            synchronized (HttpClients.class) {
                if (sClient == null) {
                    sClient = buildClient(12, 20);
                }
            }
        }
        return sClient;
    }

    public static OkHttpClient media() {
        if (sMediaClient == null) {
            synchronized (HttpClients.class) {
                if (sMediaClient == null) {
                    sMediaClient = buildClient(12, 30);
                }
            }
        }
        return sMediaClient;
    }

    @SuppressLint({"CustomX509TrustManager", "TrustAllX509TrustManager"})
    private static OkHttpClient buildClient(long connectSec, long readSec) {
        OkHttpClient.Builder b = new OkHttpClient.Builder()
                .connectTimeout(connectSec, TimeUnit.SECONDS)
                .readTimeout(readSec, TimeUnit.SECONDS)
                .writeTimeout(15, TimeUnit.SECONDS)
                .followRedirects(true)
                .followSslRedirects(true);
        try {
            X509TrustManager trustAll = new X509TrustManager() {
                @Override
                public void checkClientTrusted(X509Certificate[] chain, String authType) {
                }

                @Override
                public void checkServerTrusted(X509Certificate[] chain, String authType) {
                }

                @Override
                public X509Certificate[] getAcceptedIssuers() {
                    return new X509Certificate[0];
                }
            };
            SSLContext sc = SSLContext.getInstance("TLS");
            sc.init(null, new TrustManager[]{trustAll}, new SecureRandom());
            b.sslSocketFactory(sc.getSocketFactory(), trustAll);
            b.hostnameVerifier((hostname, session) -> true);
        } catch (Throwable ignored) {
        }
        return b.build();
    }
}
