package android.text;

import org.jsoup.Jsoup;

public class Html {
    public static final int FROM_HTML_MODE_LEGACY = 0;
    public static final int FROM_HTML_MODE_COMPACT = 63;

    public static CharSequence fromHtml(String source) {
        if (source == null) return "";
        return Jsoup.parse(source).text();
    }

    public static CharSequence fromHtml(String source, int flags) {
        return fromHtml(source);
    }
}
