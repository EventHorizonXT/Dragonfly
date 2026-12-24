package android.webkit;

import java.util.Locale;

public class URLUtil {
    public static boolean isNetworkUrl(String url) {
        if (url == null) return false;
        String low = url.toLowerCase(Locale.ROOT);
        return low.startsWith("http://") || low.startsWith("https://");
    }

    public static boolean isHttpUrl(String url) {
        return url != null && url.toLowerCase(Locale.ROOT).startsWith("http://");
    }

    public static boolean isHttpsUrl(String url) {
        return url != null && url.toLowerCase(Locale.ROOT).startsWith("https://");
    }

    public static boolean isFileUrl(String url) {
        return url != null && url.toLowerCase(Locale.ROOT).startsWith("file://");
    }

    public static boolean isValidUrl(String url) {
        return isNetworkUrl(url) || isFileUrl(url);
    }

    public static String guessFileName(String url, String contentDisposition, String mimeType) {
        if (url == null) return "download.bin";
        String clean = url.split("[?#]", 2)[0];
        int slash = clean.lastIndexOf('/');
        return slash >= 0 && slash + 1 < clean.length() ? clean.substring(slash + 1) : "download.bin";
    }
}
