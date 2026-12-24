package android.webkit;

import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

public class MimeTypeMap {
    private static final MimeTypeMap INSTANCE = new MimeTypeMap();
    private static final Map<String, String> EXT_TO_MIME = new HashMap<>();

    static {
        EXT_TO_MIME.put("mp4", "video/mp4");
        EXT_TO_MIME.put("mkv", "video/x-matroska");
        EXT_TO_MIME.put("m3u8", "application/vnd.apple.mpegurl");
        EXT_TO_MIME.put("ts", "video/mp2t");
        EXT_TO_MIME.put("flv", "video/x-flv");
        EXT_TO_MIME.put("webm", "video/webm");
        EXT_TO_MIME.put("mp3", "audio/mpeg");
        EXT_TO_MIME.put("m4a", "audio/mp4");
        EXT_TO_MIME.put("flac", "audio/flac");
        EXT_TO_MIME.put("png", "image/png");
        EXT_TO_MIME.put("jpg", "image/jpeg");
        EXT_TO_MIME.put("jpeg", "image/jpeg");
        EXT_TO_MIME.put("webp", "image/webp");
        EXT_TO_MIME.put("srt", "application/x-subrip");
        EXT_TO_MIME.put("ass", "text/x-ssa");
        EXT_TO_MIME.put("vtt", "text/vtt");
        EXT_TO_MIME.put("json", "application/json");
        EXT_TO_MIME.put("txt", "text/plain");
    }

    public static MimeTypeMap getSingleton() {
        return INSTANCE;
    }

    public static String getFileExtensionFromUrl(String url) {
        if (url == null || url.isEmpty()) return "";
        String clean = url.split("[?#]", 2)[0];
        int dot = clean.lastIndexOf('.');
        int slash = clean.lastIndexOf('/');
        if (dot > slash && dot + 1 < clean.length()) {
            return clean.substring(dot + 1).toLowerCase(Locale.ROOT);
        }
        return "";
    }

    public String getMimeTypeFromExtension(String extension) {
        if (extension == null) return null;
        return EXT_TO_MIME.get(extension.toLowerCase(Locale.ROOT));
    }
}
