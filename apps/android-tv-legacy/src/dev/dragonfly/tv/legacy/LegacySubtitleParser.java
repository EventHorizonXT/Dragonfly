package dev.dragonfly.tv.legacy;

import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Immutable cue index. Positive offset delays display. End times are exclusive. */
final class LegacySubtitleParser {
    private static final String TIME = "(?:(\\d{1,3}):)?([0-5]?\\d):([0-5]\\d)[.,](\\d{1,3})";
    private static final Pattern RANGE = Pattern.compile("^" + TIME + "\\s*-->\\s*" + TIME + "(?:\\s+.*)?$");
    private static final Pattern TAG = Pattern.compile("<[^>\\n]*>");
    private static final class Cue {
        final long start, end;
        final String text;
        long maxEnd;
        Cue(long start, long end, String text) {
            this.start = start;
            this.end = end;
            this.text = text;
        }
    }
    private final ArrayList<Cue> cues = new ArrayList<Cue>();

    private static long timestamp(Matcher m, int i) {
        long hours = m.group(i) == null ? 0 : Long.parseLong(m.group(i));
        return ((hours * 60 + Long.parseLong(m.group(i + 1))) * 60 + Long.parseLong(m.group(i + 2))) * 1000
                + Integer.parseInt((m.group(i + 3) + "00").substring(0, 3));
    }

    LegacySubtitleParser(String raw) {
        String[] lines = raw.replace("\ufeff", "").replace("\r\n", "\n").replace('\r', '\n').split("\n");
        for (int i = 0; i < lines.length; i++) {
            Matcher match = RANGE.matcher(lines[i].trim());
            if (!match.matches()) continue;
            long start = timestamp(match, 1), end = timestamp(match, 5);
            StringBuilder text = new StringBuilder();
            while (i + 1 < lines.length && !lines[i + 1].trim().isEmpty()) {
                String line = lines[++i].trim();
                if (text.length() > 0) text.append('\n');
                text.append(TAG.matcher(line).replaceAll("").replace("&lt;", "<").replace("&gt;", ">")
                        .replace("&nbsp;", " ").replace("&amp;", "&"));
            }
            if (end > start && text.length() > 0) cues.add(new Cue(start, end, text.toString()));
        }
        Collections.sort(cues, new Comparator<Cue>() {
            @Override public int compare(Cue a, Cue b) { return Long.compare(a.start, b.start); }
        });
        long max = 0;
        for (Cue cue : cues) cue.maxEnd = max = Math.max(max, cue.end);
    }

    boolean isEmpty() { return cues.isEmpty(); }

    String textAt(long position, long offset) {
        long time = position - offset;
        int low = 0, high = cues.size();
        while (low < high) {
            int mid = (low + high) >>> 1;
            if (cues.get(mid).start <= time) low = mid + 1;
            else high = mid;
        }
        for (int i = low - 1; i >= 0 && cues.get(i).maxEnd > time; i--) {
            if (time < cues.get(i).end) return cues.get(i).text;
        }
        return "";
    }
}
