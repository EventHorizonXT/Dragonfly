package com.github.catvod;

import java.util.Map;

import dev.dragonfly.tv.legacy.LegacyJarLoader;
import dev.dragonfly.tv.legacy.LegacyProxyServer;

/**
 * Host-side CatVod Proxy facade for Android 4.4 Legacy TV DEX spiders.
 */
@SuppressWarnings("unused")
public class Proxy {
    public static int getPort() {
        return LegacyProxyServer.getPort();
    }

    public static String getUrl() {
        return LegacyProxyServer.getProxyUrl();
    }

    public static String getUrl(boolean local) {
        return LegacyProxyServer.getProxyUrl();
    }

    public static Object[] proxy(Map<String, String> params) {
        return LegacyJarLoader.get().proxyInvoke(params);
    }
}
