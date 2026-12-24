package android.webkit;

import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public class CookieManager {
    private static final CookieManager INSTANCE = new CookieManager();
    private final Map<String, String> cookies = new ConcurrentHashMap<>();

    public static CookieManager getInstance() {
        return INSTANCE;
    }

    public void setCookie(String url, String value) {
        if (url != null && value != null) {
            cookies.put(hostKey(url), value);
        }
    }

    public String getCookie(String url) {
        return url != null ? cookies.get(hostKey(url)) : null;
    }

    public void removeAllCookies(Object callback) {
        cookies.clear();
    }

    public void flush() {}

    private static String hostKey(String url) {
        try {
            java.net.URI u = java.net.URI.create(url);
            return u.getHost() != null ? u.getHost().toLowerCase() : url;
        } catch (Throwable ignored) {
            return url;
        }
    }
}
