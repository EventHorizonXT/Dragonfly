package com.github.catvod;

import java.util.Map;

import dev.dragonfly.javahost.LocalProxyHost;

/**
 * Standard CatVod / FongMi / YingshiCang static Proxy entrypoint invoked by JAR spiders
 * to discover the local loopback proxy port/URL and route `proxy://` requests.
 */
public class Proxy {
    private static int port = -1;

    public static void init() {
        port = LocalProxyHost.ensureStarted();
    }

    public static int getPort() {
        if (port <= 0) {
            port = LocalProxyHost.ensureStarted();
        }
        return port;
    }

    public static void set(int p) {
        if (p > 0) port = p;
    }

    public static String getHostPort() {
        return "127.0.0.1:" + getPort();
    }

    public static String getUrl() {
        return "http://127.0.0.1:" + getPort() + "/proxy";
    }

    public static String getUrl(boolean local) {
        return getUrl();
    }

    public static String getProxyUrl() {
        return getUrl();
    }

    public static Object[] proxy(Map<String, String> params) throws Exception {
        return LocalProxyHost.dispatchSpiderProxy(params);
    }
}
