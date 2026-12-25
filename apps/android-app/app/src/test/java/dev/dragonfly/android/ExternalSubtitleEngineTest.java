package dev.dragonfly.android;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;

import dev.dragonfly.android.player.ExternalSubtitleEngine;

public class ExternalSubtitleEngineTest {

    @Test
    public void parsesSrtAndStripsOnlyKnownMarkupWhileDecodingEntities() {
        String srt = "\uFEFF1\r\n"
                + "00:00:01,500 --> 00:00:04,250\r\n"
                + "<i>第一行字幕</i><br/>第二行 &amp; &lt;旁白&gt;\r\n"
                + "<非标签旁白> a < b &nbsp;保留\r\n\r\n"
                + "2\r\n"
                + "00:01:00,000 --> 00:01:02,000\r\n"
                + "下一句\r\n";

        ExternalSubtitleEngine.CueTrack track = ExternalSubtitleEngine.parse(srt);
        assertEquals(2, track.size());
        assertEquals("", track.activeTextAt(1_000L));
        assertEquals("第一行字幕\n第二行 & <旁白>\n<非标签旁白> a < b  保留", track.activeTextAt(2_000L));
        assertEquals("", track.activeTextAt(4_250L)); // half-open [start, end)
        assertEquals("下一句", track.activeTextAt(61_000L));
    }

    @Test
    public void halfOpenIntervalsNeverDoubleFlashAtExactBoundary() {
        String srt = "1\n00:00:01,000 --> 00:00:02,000\n第一句\n\n"
                + "2\n00:00:02,000 --> 00:00:03,000\n第二句\n";
        ExternalSubtitleEngine.CueTrack track = ExternalSubtitleEngine.parse(srt);
        assertEquals("第一句", track.activeTextAt(1_999L));
        assertEquals("第二句", track.activeTextAt(2_000L));
        assertEquals("", track.activeTextAt(3_000L));
    }

    @Test
    public void parsesWebVttAndAssWithCustomFormatAndDropsVectorDrawings() {
        String vtt = "WEBVTT\n\n"
                + "NOTE header comment\n\n"
                + "00:02.000 --> 00:05.500 align:center\n"
                + "<c.yellow>Hello VTT</c>\n";
        ExternalSubtitleEngine.CueTrack vttTrack = ExternalSubtitleEngine.parse(vtt);
        assertEquals(1, vttTrack.size());
        assertEquals("Hello VTT", vttTrack.activeTextAt(3_000L));

        // Custom Format column ordering + vector drawing line (`{\p1}`) that must be dropped
        String ass = "[Script Info]\nTitle: Demo\n\n"
                + "[Events]\n"
                + "Format: Start, End, Style, Text\n"
                + "Dialogue: 0:00:05.00,0:00:09.00,Drawing,{\\p1}m 0 0 l 100 0 100 100 0 100\n"
                + "Dialogue: 0:00:10.50,0:00:14.00,Default,{\\an8\\b1}中文对白\\NEnglish, with comma\n";
        ExternalSubtitleEngine.CueTrack assTrack = ExternalSubtitleEngine.parse(ass);
        assertEquals(1, assTrack.size());
        assertEquals("", assTrack.activeTextAt(6_000L));
        assertEquals("中文对白\nEnglish, with comma", assTrack.activeTextAt(12_000L));
        assertEquals("", assTrack.activeTextAt(14_000L));
    }

    @Test
    public void findsLongSpanningCueEvenWhenShortLaterCueExists() {
        String srt = "1\n00:00:01,000 --> 00:00:20,000\n屏幕上方注释\n\n"
                + "2\n00:00:02,000 --> 00:00:03,000\n短暂对白\n\n"
                + "3\n00:00:14,000 --> 00:00:16,000\n同期对白\n";
        ExternalSubtitleEngine.CueTrack track = ExternalSubtitleEngine.parse(srt);
        assertEquals("屏幕上方注释\n短暂对白", track.activeTextAt(2_500L));
        assertEquals("屏幕上方注释", track.activeTextAt(10_000L));
        assertEquals("屏幕上方注释\n同期对白", track.activeTextAt(15_000L));
        assertEquals("", track.activeTextAt(20_000L));
    }

    @Test
    public void emptyOrHtmlErrorPayloadParsesToZeroCues() {
        ExternalSubtitleEngine.CueTrack html = ExternalSubtitleEngine.parse(
                "<html><body>403 Forbidden</body></html>");
        assertTrue(html.isEmpty());
    }

    @Test
    public void filtersCrossOriginCredentialsAndHopHeadersWhilePreservingSameOriginAndLoopback() {
        Map<String, String> videoHeaders = new HashMap<>();
        videoHeaders.put("Cookie", "secret=abc");
        videoHeaders.put("Authorization", "Bearer tok123");
        videoHeaders.put("Referer", "https://drive.example.com/file/1");
        videoHeaders.put("Host", "drive.example.com");
        videoHeaders.put("Range", "bytes=0-1023");
        videoHeaders.put("User-Agent", "CustomUA/1.0");

        // Cross-origin third-party subtitle: MUST NOT leak Cookie/Authorization/Referer or Host/Range!
        Map<String, String> cross = ExternalSubtitleEngine.filterHeadersForSubtitle(
                "https://subs.thirdparty.org/movie.srt",
                "https://drive.example.com/video.mkv",
                videoHeaders);
        assertFalse(cross.containsKey("Cookie"));
        assertFalse(cross.containsKey("Authorization"));
        assertFalse(cross.containsKey("Referer"));
        assertFalse(cross.containsKey("Host"));
        assertFalse(cross.containsKey("Range"));
        assertEquals("CustomUA/1.0", cross.get("User-Agent"));

        // Same-origin subtitle: forwards Cookie/Authorization/Referer, still strips Host/Range!
        Map<String, String> same = ExternalSubtitleEngine.filterHeadersForSubtitle(
                "https://drive.example.com/subs/movie.ass",
                "https://drive.example.com/video.mkv",
                videoHeaders);
        assertEquals("secret=abc", same.get("Cookie"));
        assertEquals("Bearer tok123", same.get("Authorization"));
        assertEquals("https://drive.example.com/file/1", same.get("Referer"));
        assertFalse(same.containsKey("Host"));
        assertFalse(same.containsKey("Range"));

        // Local proxy subtitle (both http://127.0.0.1, proxy://, and IPv6 [::1]): forwards auth headers safely
        Map<String, String> local = ExternalSubtitleEngine.filterHeadersForSubtitle(
                "http://127.0.0.1:9978/proxy?do=sub&id=1",
                "https://drive.example.com/video.mkv",
                videoHeaders);
        assertEquals("secret=abc", local.get("Cookie"));
        assertFalse(local.containsKey("Range"));

        Map<String, String> proxyScheme = ExternalSubtitleEngine.filterHeadersForSubtitle(
                "proxy://do=sub&id=1",
                "https://drive.example.com/video.mkv",
                videoHeaders);
        assertEquals("secret=abc", proxyScheme.get("Cookie"));

        Map<String, String> ipv6Loopback = ExternalSubtitleEngine.filterHeadersForSubtitle(
                "http://[::1]:9978/proxy?do=sub&id=1",
                "https://drive.example.com/video.mkv",
                videoHeaders);
        assertEquals("secret=abc", ipv6Loopback.get("Cookie"));

        // Stable auth fingerprint regardless of header map insertion order
        java.util.LinkedHashMap<String, String> h1 = new java.util.LinkedHashMap<>();
        h1.put("Cookie", "a=1");
        h1.put("Authorization", "Bearer xyz");
        java.util.LinkedHashMap<String, String> h2 = new java.util.LinkedHashMap<>();
        h2.put("Authorization", "Bearer xyz");
        h2.put("Cookie", "a=1");
        assertEquals(
                ExternalSubtitleEngine.cacheKeyFor("https://drive.example.com/sub.srt", "https://drive.example.com/v.mp4", h1),
                ExternalSubtitleEngine.cacheKeyFor("https://drive.example.com/sub.srt", "https://drive.example.com/v.mp4", h2));
    }

    @Test
    public void proxySchemeCacheKeyMatchesNormalizedHttpUrl() {
        String keyFromProxy = ExternalSubtitleEngine.cacheKeyFor(
                "proxy://do=sub&id=42", null, null);
        String keyFromHttp = ExternalSubtitleEngine.cacheKeyFor(
                "http://127.0.0.1:9978/proxy?do=sub&id=42", null, null);
        assertEquals(keyFromHttp, keyFromProxy);
        assertNotNull(keyFromProxy);
        assertNull(ExternalSubtitleEngine.getCached("proxy://do=nonexistent", null, null));
    }

    @Test
    public void decodesUtf8BomUtf16AndGbkCleanly() {
        byte[] utf8Bom = ("\uFEFF你好世界").getBytes(StandardCharsets.UTF_8);
        assertEquals("你好世界", ExternalSubtitleEngine.decodeBytes(utf8Bom));

        byte[] utf16LeRaw = "双语字幕".getBytes(StandardCharsets.UTF_16LE);
        byte[] utf16Le = new byte[utf16LeRaw.length + 2];
        utf16Le[0] = (byte) 0xFF;
        utf16Le[1] = (byte) 0xFE;
        System.arraycopy(utf16LeRaw, 0, utf16Le, 2, utf16LeRaw.length);
        assertEquals("双语字幕", ExternalSubtitleEngine.decodeBytes(utf16Le));

        if (Charset.isSupported("GB18030")) {
            byte[] gbk = "中文字幕测试".getBytes(Charset.forName("GB18030"));
            assertTrue(ExternalSubtitleEngine.decodeBytes(gbk).contains("中文字幕测试"));
        }
    }
}
