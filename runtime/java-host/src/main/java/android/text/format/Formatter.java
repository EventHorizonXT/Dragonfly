package android.text.format;

import android.content.Context;

public final class Formatter {
    public static String formatIpAddress(int ipv4Address) {
        return (ipv4Address & 0xFF) + "."
                + ((ipv4Address >> 8) & 0xFF) + "."
                + ((ipv4Address >> 16) & 0xFF) + "."
                + ((ipv4Address >> 24) & 0xFF);
    }

    public static String formatFileSize(Context context, long sizeBytes) {
        if (sizeBytes < 1024) return sizeBytes + " B";
        double kb = sizeBytes / 1024.0;
        if (kb < 1024) return String.format("%.1f KB", kb);
        double mb = kb / 1024.0;
        if (mb < 1024) return String.format("%.1f MB", mb);
        return String.format("%.2f GB", mb / 1024.0);
    }

    public static String formatShortFileSize(Context context, long sizeBytes) {
        return formatFileSize(context, sizeBytes);
    }
}
