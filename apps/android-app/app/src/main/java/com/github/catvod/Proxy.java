package com.github.catvod;

import java.util.Map;

import dev.dragonfly.android.core.JarLoader;
import dev.dragonfly.android.core.LocalProxyServer;

/**
 * Host-side CatVod Proxy facade expected by FongMi/TVBox JAR spiders when building
 * `http://127.0.0.1:<port>/proxy?...` URLs or invoking local proxy handlers.
 */
@SuppressWarnings("unused")
public class Proxy {
    public static int getPort() {
        return LocalProxyServer.getPort();
    }

    public static String getUrl() {
        return LocalProxyServer.getProxyUrl();
    }

    public static String getUrl(boolean local) {
        return local ? LocalProxyServer.getProxyUrl() : LocalProxyServer.getLanProxyUrl();
    }

    public static Object[] proxy(Map<String, String> params) throws Exception {
        return JarLoader.get().proxyInvoke(params);
    }
}
