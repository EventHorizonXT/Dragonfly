package dev.dragonfly.android;

import org.junit.Test;

import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.zip.Deflater;
import java.util.zip.GZIPOutputStream;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.player.DanmakuEngine;
import dev.dragonfly.android.player.ExternalSubtitleEngine;
import dev.dragonfly.android.player.OnlineSubtitleSearcher;

import static org.junit.Assert.*;

/**
 * Unit tests covering online subtitle search, GZIP/ZIP external subtitle unpacking & timing offset,
 * Danmaku multi-format parsing (Bilibili XML / raw deflate / DandanPlay / DPlayer),
 * multi-track spider danmaku extraction, and NetDisk CDN URL detection.
 */
public class PlayerFeaturesUnitTest {

    @Test
    public void onlineSubtitleSearcherCleansQueriesAndParsesProviders() {
        assertEquals("三体 E05", OnlineSubtitleSearcher.cleanQuery("《三体》 4K HDR 国语中字", "第05集"));
        assertEquals("沙丘2", OnlineSubtitleSearcher.cleanQuery("【沙丘2】 2160P REMUX 蓝光", "原画"));

        String osJson = "[{\"IDSubtitleFile\":\"9981\",\"SubFileName\":\"Dune.2024.chs.srt\","
                + "\"SubLanguageID\":\"chi\",\"LanguageName\":\"Chinese (simplified)\","
                + "\"SubFormat\":\"srt\",\"SubDownloadLink\":\"https://dl.opensubtitles.org/file/9981.gz\","
                + "\"SubDownloadsCnt\":\"1420\"}]";
        List<OnlineSubtitleSearcher.OnlineSubItem> osHits = OnlineSubtitleSearcher.parseOpenSubtitlesJson(osJson);
        assertEquals(1, osHits.size());
        assertEquals("简体中文", osHits.get(0).language);
        assertEquals("SRT", osHits.get(0).format);
        assertEquals(1420L, osHits.get(0).downloads);
        assertFalse(osHits.get(0).needsDetailResolve);

        String scHtml = "<td><a href=\"subs/695/%E4%B8%89%E4%BD%93-EP-01.html\">三体-EP-01</a></td>";
        List<OnlineSubtitleSearcher.OnlineSubItem> scHits = OnlineSubtitleSearcher.parseSubtitleCatSearchHtml(scHtml);
        assertEquals(1, scHits.size());
        assertTrue(scHits.get(0).needsDetailResolve);
        assertEquals("SubtitleCat", scHits.get(0).source);

        String scDetail = "<a id=\"download_zh-CN\" href=\"/subs/1412/三体 EP-01-zh-CN.srt\">Download</a>";
        String resolved = OnlineSubtitleSearcher.parseSubtitleCatDetailHref(scDetail);
        assertNotNull(resolved);
        assertTrue(resolved.startsWith("https://www.subtitlecat.com/subs/1412/"));
        assertTrue(resolved.endsWith(".srt"));
        assertFalse(resolved.contains(" "));
    }

    @Test
    public void externalSubtitleDecodesGzipAndZipAndAppliesOffset() throws Exception {
        String srt = "1\n00:00:02,000 --> 00:00:05,000\n第一句字幕\n\n";
        byte[] raw = srt.getBytes(StandardCharsets.UTF_8);

        // GZIP wrapped SRT (OpenSubtitles `.gz`)
        ByteArrayOutputStream gzOut = new ByteArrayOutputStream();
        try (GZIPOutputStream gzos = new GZIPOutputStream(gzOut)) {
            gzos.write(raw);
        }
        ExternalSubtitleEngine.CueTrack gzTrack = ExternalSubtitleEngine.parse(
                ExternalSubtitleEngine.decodeBytes(gzOut.toByteArray()));
        assertEquals(1, gzTrack.size());
        assertEquals("第一句字幕", gzTrack.activeTextAt(3_000L));
        // With +1500ms offset, cue [2000, 5000) shows at [3500, 6500)
        assertEquals("", gzTrack.activeTextAt(3_000L, 1_500L));
        assertEquals("第一句字幕", gzTrack.activeTextAt(5_500L, 1_500L));

        // ZIP archive picking Chinese ASS/SRT over English
        ByteArrayOutputStream zipOut = new ByteArrayOutputStream();
        try (ZipOutputStream zos = new ZipOutputStream(zipOut)) {
            zos.putNextEntry(new ZipEntry("movie.en.srt"));
            zos.write("1\n00:00:01,000 --> 00:00:02,000\nEnglish line\n".getBytes(StandardCharsets.UTF_8));
            zos.closeEntry();
            zos.putNextEntry(new ZipEntry("movie.chs.srt"));
            zos.write(raw);
            zos.closeEntry();
        }
        ExternalSubtitleEngine.CueTrack zipTrack = ExternalSubtitleEngine.parse(
                ExternalSubtitleEngine.decodeBytes(zipOut.toByteArray()));
        assertEquals("第一句字幕", zipTrack.activeTextAt(3_000L));
    }

    @Test
    public void danmakuEngineParsesBiliXmlRawDeflateDandanAndDPlayer() throws Exception {
        String xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><i>"
                + "<d p=\"10.50,1,25,16777215,1700000000,0,a,1\">高能预警 &amp; 来了</d>"
                + "<d p=\"12.00,5,25,16766720,1700000001,0,a,2\">顶部金字</d>"
                + "<d p=\"14.25,4,25,65535,1700000002,0,a,3\">底部青字</d>"
                + "</i>";

        // Raw RFC 1951 deflate (exact format returned by comment.bilibili.com/{cid}.xml!)
        Deflater def = new Deflater(Deflater.DEFAULT_COMPRESSION, true);
        byte[] src = xml.getBytes(StandardCharsets.UTF_8);
        def.setInput(src);
        def.finish();
        byte[] buf = new byte[4096];
        int len = def.deflate(buf);
        def.end();
        byte[] rawDeflated = new byte[len];
        System.arraycopy(buf, 0, rawDeflated, 0, len);

        DanmakuEngine.DanmakuTrack xmlTrack = DanmakuEngine.parseBytes(rawDeflated);
        assertEquals(3, xmlTrack.size());
        assertEquals(10_500L, xmlTrack.comments.get(0).timeMs);
        assertEquals(DanmakuEngine.MODE_SCROLL, xmlTrack.comments.get(0).mode);
        assertEquals("高能预警 & 来了", xmlTrack.comments.get(0).text);
        assertEquals(DanmakuEngine.MODE_TOP, xmlTrack.comments.get(1).mode);
        assertEquals(DanmakuEngine.MODE_BOTTOM, xmlTrack.comments.get(2).mode);
        assertEquals(1, xmlTrack.lowerBound(11_000L));

        String dandan = "{\"comments\":[{\"p\":\"4.5,1,16711680,u1\",\"m\":\"弹弹play弹幕\"}]}";
        DanmakuEngine.DanmakuTrack ddTrack = DanmakuEngine.parseText(dandan);
        assertEquals(1, ddTrack.size());
        assertEquals(4_500L, ddTrack.comments.get(0).timeMs);
        assertEquals(0xFF0000, ddTrack.comments.get(0).colorRgb);

        String dplayer = "{\"code\":0,\"data\":[[6.2,1,\"#ffe066\",\"u\",\"顶部弹幕\"]]}";
        DanmakuEngine.DanmakuTrack dpTrack = DanmakuEngine.parseText(dplayer);
        assertEquals(1, dpTrack.size());
        assertEquals(DanmakuEngine.MODE_TOP, dpTrack.comments.get(0).mode);
        assertEquals(0xFFE066, dpTrack.comments.get(0).colorRgb);
    }

    @Test
    public void spiderPlayExtractsMultipleDanmakuFormatsAndDetectsNetDiskUrls() {
        String playJson = "{\"url\":\"https://dl-pc-zb.quark.cn/file/movie.mkv\","
                + "\"danmaku\":[{\"name\":\"B站弹幕\",\"url\":\"https://comment.bilibili.com/12345.xml\"},"
                + "{\"name\":\"代理弹幕\",\"url\":\"proxy://do=danmu&id=9\"}]}";
        Models.PlayResolved pr = Models.parseSpiderPlay(playJson);
        assertEquals(2, pr.danmakuTracks.size());
        assertEquals("B站弹幕", pr.danmakuTracks.get(0).name);
        assertEquals("https://comment.bilibili.com/12345.xml", pr.danmaku);
        assertTrue(LocalProxyServer.isNetDiskAcceleratableUrl(pr.url));
        assertTrue(LocalProxyServer.isNetDiskAcceleratableUrl("https://bj29.cn-beijing.data.alipan.com/a.mp4"));
        assertFalse(LocalProxyServer.isNetDiskAcceleratableUrl("https://cdn.example.com/live/index.m3u8"));
    }

    @Test
    public void strictContentRangeParserAndBoundedReaderRejectCorruptedChunks() throws Exception {
        // B01: Valid strict Content-Range
        long[] parsed = LocalProxyServer.parseContentRangeStrict("bytes 0-1023/4096");
        assertNotNull(parsed);
        assertEquals(0L, parsed[0]);
        assertEquals(1023L, parsed[1]);
        assertEquals(4096L, parsed[2]);

        // Reject wildcard total, reversed range, malformed headers
        assertNull(LocalProxyServer.parseContentRangeStrict("bytes 0-1023/*"));
        assertNull(LocalProxyServer.parseContentRangeStrict("bytes 500-100/4096"));
        assertNull(LocalProxyServer.parseContentRangeStrict("bytes 0-4096/4096"));
        assertNull(LocalProxyServer.parseContentRangeStrict("items 0-10/100"));

        // Exact bounded chunk succeeds
        byte[] exact = new byte[]{1, 2, 3, 4};
        assertArrayEquals(exact, LocalProxyServer.readBoundedExactChunk(
                okhttp3.ResponseBody.create(exact, null), 4));

        // Short chunk throws IOException
        boolean threwShort = false;
        try {
            LocalProxyServer.readBoundedExactChunk(
                    okhttp3.ResponseBody.create(new byte[]{1, 2}, null), 4);
        } catch (java.io.IOException expected) {
            threwShort = true;
        }
        assertTrue(threwShort);

        // Oversized chunk (e.g. server ignored Range and returned whole file) throws IOException immediately
        boolean threwOverflow = false;
        try {
            LocalProxyServer.readBoundedExactChunk(
                    okhttp3.ResponseBody.create(new byte[]{1, 2, 3, 4, 5}, null), 4);
        } catch (java.io.IOException expected) {
            threwOverflow = true;
        }
        assertTrue(threwOverflow);
    }

    @Test
    public void onlineSubtitleBoundedReaderRejectsOversizedPayload() throws Exception {
        // H13: Bounded UTF-8 reader accepts small payloads and rejects > maxBytes explicitly
        String ok = OnlineSubtitleSearcher.readBoundedUtf8(
                okhttp3.ResponseBody.create("hello".getBytes(StandardCharsets.UTF_8), null), 16);
        assertEquals("hello", ok);

        boolean threwOverflow = false;
        try {
            OnlineSubtitleSearcher.readBoundedUtf8(
                    okhttp3.ResponseBody.create("0123456789abcdef!".getBytes(StandardCharsets.UTF_8), null), 8);
        } catch (java.io.IOException expected) {
            threwOverflow = true;
        }
        assertTrue(threwOverflow);
    }

    @Test
    public void strictOnlineSubtitleParsersRejectMalformedHttp200Pages_M11() throws Exception {
        // Valid empty responses still succeed
        assertTrue(OnlineSubtitleSearcher.parseOpenSubtitlesJsonStrict("[]").isEmpty());
        assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                "<!DOCTYPE html><html><body><form action=\"index.php\"><input name=\"search\"></form>"
                        + "<table class=\"sub-table\"><tbody></tbody></table><!-- SubtitleCat --></body></html>")
                .isEmpty());

        boolean threwOsHtml = false;
        try {
            OnlineSubtitleSearcher.parseOpenSubtitlesJsonStrict("<html><body>Cloudflare Challenge</body></html>");
        } catch (java.io.IOException expected) {
            threwOsHtml = true;
        }
        assertTrue("M11: malformed HTTP 200 HTML must throw, not return empty matches", threwOsHtml);

        boolean threwOsErrorArray = false;
        try {
            OnlineSubtitleSearcher.parseOpenSubtitlesJsonStrict("[{\"error\":\"rate limited\"}]");
        } catch (java.io.IOException expected) {
            threwOsErrorArray = true;
        }
        assertTrue("M11: non-empty JSON array with no valid subtitle rows must throw", threwOsErrorArray);

        boolean threwSc = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict("<html><body>503 Service Blocked</body></html>");
        } catch (java.io.IOException expected) {
            threwSc = true;
        }
        assertTrue("M11: non-SubtitleCat HTTP 200 error page must throw", threwSc);

        boolean threwScPlain = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict("SubtitleCat search temporarily unavailable");
        } catch (java.io.IOException expected) {
            threwScPlain = true;
        }
        assertTrue("M11: plaintext SubtitleCat unavailable message must throw", threwScPlain);

        // M11 Round 4 tricky fixtures: error page containing a stray subs link, and branded generic 503 table
        boolean threwScLinkOnDenied = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html>SubtitleCat access denied <a href=\"subs/old.html\">Popular</a></html>");
        } catch (java.io.IOException expected) {
            threwScLinkOnDenied = true;
        }
        assertTrue("M11: access denied page with stray subs link must throw before returning links", threwScLinkOnDenied);

        boolean threwScTable503 = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body>SubtitleCat <table><tr><td>503</td></tr></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScTable503 = true;
        }
        assertTrue("M11: branded generic 503 table must throw", threwScTable503);

        // M11 Round 5 tricky fixtures: search input + stray link outside sub-table, and branded maintenance sub-table
        boolean threwScStrayLink = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><form><input name=\"search\"></form><a href=\"subs/old.html\">Popular</a></body></html>");
        } catch (java.io.IOException expected) {
            threwScStrayLink = true;
        }
        assertTrue("M11: stray link outside sub-table must throw", threwScStrayLink);

        boolean threwScMaintenanceTable = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><p>0 results</p><table class=\"sub-table\"><tbody><tr><td>Maintenance</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScMaintenanceTable = true;
        }
        assertTrue("M11: branded sub-table containing non-empty Maintenance row must throw even with external 0 results text", threwScMaintenanceTable);

        boolean threwScTheadLink = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><table class=\"sub-table\"><thead><tr><th><a href=\"subs/old.html\">Popular</a></th></tr></thead><tbody><tr><td>Maintenance</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScTheadLink = true;
        }
        assertTrue("M11: stray link inside thead must not count as a result row", threwScTheadLink);

        // M11 Round 6 tricky fixtures: positive count ("10 results") MUST NOT match "0 results",
        // and JSON error cell `<td>{"error":"maintenance"}</td>` MUST NOT become blank!
        boolean threwScPositiveCountTable = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><table class=\"sub-table\"><tbody><tr><td>10 results</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScPositiveCountTable = true;
        }
        assertTrue("M11: 10 results with no parsed rows must throw", threwScPositiveCountTable);

        boolean threwScPositiveCountPage = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><form action=\"index.php\"><input name=\"search\"></form><p>SubtitleCat: 10 results</p></body></html>");
        } catch (java.io.IOException expected) {
            threwScPositiveCountPage = true;
        }
        assertTrue("M11: page saying 10 results without sub-table must throw", threwScPositiveCountPage);

        boolean threwScJsonErrorCell = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><table class=\"sub-table\"><tbody><tr><td>{\"error\":\"maintenance\"}</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScJsonErrorCell = true;
        }
        assertTrue("M11: JSON error payload cell in sub-table must throw", threwScJsonErrorCell);

        // R5-03 valid counterexamples: cdnjs.cloudflare.com + echoed search <input value="Access Denied (2015)">
        // + echoed search <title>/<h2> + numeric <td>503</td> inside valid sub-table MUST succeed!
        java.util.List<OnlineSubtitleSearcher.OnlineSubItem> validWithCdn =
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        "<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title>"
                                + "<script src=\"https://cdnjs.cloudflare.com/ajax/libs/jquery/3.6.0/jquery.min.js\"></script></head>"
                                + "<body><form action=\"index.php\"><input name=\"search\" value=\"Access Denied (2015)\"></form>"
                                + "<h2>Search results for \"Access Denied (2015)\"</h2>"
                                + "<table class=\"table sub-table\"><tbody><tr><td><a href=\"subs/123/Access-Denied.html\">Access Denied (2015)</a></td><td>503</td></tr></tbody></table></body></html>");
        assertEquals(1, validWithCdn.size());
        assertEquals("Access Denied (2015)", validWithCdn.get(0).title);

        boolean threwScErrorHeadingWithTable = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><head><title>Access Denied</title></head><body><h1>Access Denied</h1><table class=\"sub-table\"><tbody><tr><td><a href=\"subs/old.html\">Popular</a></td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScErrorHeadingWithTable = true;
        }
        assertTrue("R5-03: standalone Access Denied heading must still reject", threwScErrorHeadingWithTable);

        // M11 Round 7 & Round 8 fixtures: error paragraph alongside an empty sub-table (even right
        // after a preceding `<p>Search results for Dune</p>` block!) MUST throw!
        boolean threwScErrorParaWithEmptyTable = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><p>Service unavailable</p><table class=\"sub-table\"><tbody></tbody></table></html>");
        } catch (java.io.IOException expected) {
            threwScErrorParaWithEmptyTable = true;
        }
        assertTrue("M11: Service unavailable paragraph alongside empty sub-table must throw", threwScErrorParaWithEmptyTable);

        boolean threwScQueryThenErrorBlock = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><p>Search results for Dune</p><p>Service unavailable</p><table class=\"sub-table\"><tbody></tbody></table></html>");
        } catch (java.io.IOException expected) {
            threwScQueryThenErrorBlock = true;
        }
        assertTrue("M11: preceding query paragraph must NEVER consume following Service unavailable paragraph", threwScQueryThenErrorBlock);

        boolean threwScInlineColonError = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><p>Search results for Dune: Service unavailable</p><table class=\"sub-table\"><tbody></tbody></table></html>");
        } catch (java.io.IOException expected) {
            threwScInlineColonError = true;
        }
        assertTrue("M11: colon-separated Service unavailable after unquoted query echo must throw", threwScInlineColonError);

        // R5-03 Round 7 & Round 8 opposite fixtures: echoed query in title/form/heading OR inside a
        // zero-result status cell MUST succeed as empty, while genuine denial cells still throw!
        assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                "<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title></head>"
                        + "<body><form action=\"index.php\"><input name=\"search\" value=\"Access Denied (2015)\"></form>"
                        + "<h2>Search results for \"Access Denied (2015)\"</h2><p>0 results</p></body></html>").isEmpty());
        assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                "<!DOCTYPE html><html><body><table class=\"sub-table\"><tbody><tr><td>0 results for \"Access Denied (2015)\"</td></tr></tbody></table></body></html>").isEmpty());

        boolean threwScDeniedZeroCell = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<!DOCTYPE html><html><body><table class=\"sub-table\"><tbody><tr><td>Access denied (0 results)</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScDeniedZeroCell = true;
        }
        assertTrue("R5-03: genuine Access denied status cell must still throw", threwScDeniedZeroCell);

        boolean threwScZeroEchoThenDenied = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<!DOCTYPE html><html><body><table class=\"sub-table\"><tbody><tr><td>0 results for \"Dune\": Access denied</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwScZeroEchoThenDenied = true;
        }
        assertTrue("R5-03: trailing Access denied after echoed query must still throw", threwScZeroEchoThenDenied);

        // M11 Round 9 fixtures: source-wrapped `<p>Service\nunavailable</p>` and cell `<br>` break
        // `<td>0 results for Dune<br>Access denied</td>` MUST both throw!
        for (String sep : new String[]{"\n", "\r\n"}) {
            boolean threwWrappedOutage = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        "<html><p>Service" + sep + "unavailable</p><table class=\"sub-table\"><tbody></tbody></table></html>");
            } catch (java.io.IOException expected) {
                threwWrappedOutage = true;
            }
            assertTrue("M11: source-wrapped Service unavailable must throw", threwWrappedOutage);
        }

        boolean threwCellBrDenial = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><body><table class=\"sub-table\"><tbody><tr><td>0 results for Dune<br>Access denied</td></tr></tbody></table></body></html>");
        } catch (java.io.IOException expected) {
            threwCellBrDenial = true;
        }
        assertTrue("M11: cell <br> boundary must stop unquoted query echo from consuming Access denied", threwCellBrDenial);

        // R5-03 Round 9 fixtures: ordinary HTML whitespace (space, LF, CRLF) inside wrapped query echo
        // MUST behave identically and succeed as empty!
        for (String sep : new String[]{" ", "\n", "\r\n"}) {
            assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title></head>"
                            + "<body><form action=\"index.php\"><input name=\"search\" value=\"Access Denied (2015)\"></form>"
                            + "<p>0 results for" + sep + "\"Access Denied (2015)\"</p></body></html>").isEmpty());
            assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<!DOCTYPE html><html><body><table class=\"sub-table\"><tbody><tr><td>0 results for"
                            + sep + "\"Access Denied (2015)\"</td></tr></tbody></table></body></html>").isEmpty());
        }

        // M11 Round 10 full matrix: EVERY recognized outage phrase MUST throw BOTH outside an empty
        // sub-table AND after a zero count inside a cell (e.g. `<br>Too many requests`), while quoted
        // zero-result echoes for the same phrase still succeed cleanly as empty!
        String[] allOutagePhrases = new String[]{
                "access denied", "just a moment", "attention required",
                "temporarily unavailable", "service unavailable", "502 bad gateway",
                "503 service", "403 forbidden", "rate limit", "too many requests",
                "error 503", "error 502", "error 403", "under maintenance", "maintenance mode"
        };
        for (String phrase : allOutagePhrases) {
            boolean threwOutside = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        "<html><p>" + phrase + "</p><table class=\"sub-table\"><tbody></tbody></table></html>");
            } catch (java.io.IOException expected) {
                threwOutside = true;
            }
            assertTrue("M11: outside outage phrase `" + phrase + "` must throw", threwOutside);

            boolean threwInCell = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        "<html><body><table class=\"sub-table\"><tbody><tr><td>0 results for Dune<br>"
                                + phrase + "</td></tr></tbody></table></body></html>");
            } catch (java.io.IOException expected) {
                threwInCell = true;
            }
            assertTrue("M11: cell outage phrase `" + phrase + "` after zero count must throw", threwInCell);

            assertTrue("R5-03: quoted title echo `" + phrase + "` inside zero-result cell must succeed as empty",
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                            "<!DOCTYPE html><html><body><table class=\"sub-table\"><tbody><tr><td>0 results for \""
                                    + phrase + "\"</td></tr></tbody></table></body></html>").isEmpty());

            for (String tag : new String[]{"title", "h1", "h2", "h3"}) {
                boolean threwHeading = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                            "<html><" + tag + ">" + phrase + "</" + tag + "><table class=\"sub-table\"><tbody></tbody></table></html>");
                } catch (java.io.IOException expected) {
                    threwHeading = true;
                }
                assertTrue("M11: standalone <" + tag + ">" + phrase + "</" + tag + "> outage heading must throw", threwHeading);

                assertTrue("R5-03: echoed <" + tag + ">Search results for \"" + phrase + "\"</" + tag + "> must succeed as empty",
                        OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                                "<!DOCTYPE html><html><" + tag + ">Search results for \"" + phrase
                                        + "\" - SubtitleCat</" + tag + "><body><form action=\"index.php\"><input name=\"search\" value=\""
                                        + phrase + "\"></form><p>0 results</p></body></html>").isEmpty());

                assertTrue("R5-03: echoed <" + tag + ">0 results for \"" + phrase + "\"</" + tag + "> must succeed as empty",
                        OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                                "<!DOCTYPE html><html><body><" + tag + ">0 results for \"" + phrase
                                        + "\"</" + tag + "><table class=\"sub-table\"><tbody></tbody></table></body></html>").isEmpty());

                // M11 Round 12: headings beginning with `Search ...` WITHOUT a confirmed `for`
                // query echo (e.g. `<h1>Search temporarily unavailable</h1>`) MUST throw!
                String searchPrefixedOutage = "<html><" + tag + ">Search " + phrase + "</" + tag
                        + "><table class=\"sub-table\"><tbody></tbody></table></html>";
                boolean threwSearchPrefixedNoQ = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(searchPrefixedOutage);
                } catch (java.io.IOException expected) {
                    threwSearchPrefixedNoQ = true;
                }
                assertTrue("M11: <" + tag + ">Search " + phrase + "</" + tag + "> must throw (no query)", threwSearchPrefixedNoQ);

                boolean threwSearchPrefixedWithQ = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(searchPrefixedOutage, phrase);
                } catch (java.io.IOException expected) {
                    threwSearchPrefixedWithQ = true;
                }
                assertTrue("M11: <" + tag + ">Search " + phrase + "</" + tag + "> must throw even when query matches phrase", threwSearchPrefixedWithQ);

                // M11 Round 12: residual status text after confirmed query echo MUST throw!
                boolean threwResidualOutage = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                            "<html><" + tag + ">Search results for Dune - " + phrase + "</" + tag
                                    + "><table class=\"sub-table\"><tbody></tbody></table></html>",
                            "Dune");
                } catch (java.io.IOException expected) {
                    threwResidualOutage = true;
                }
                assertTrue("M11: <" + tag + ">Search results for Dune - " + phrase + "</" + tag + "> must throw", threwResidualOutage);

                // M11 Round 12: branded outage heading MUST throw when query does not confirm it!
                String brandedOutage = "<html><" + tag + ">SubtitleCat - " + phrase + "</" + tag
                        + "><table class=\"sub-table\"><tbody></tbody></table></html>";
                boolean threwBrandedUnconfirmed = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(brandedOutage);
                } catch (java.io.IOException expected) {
                    threwBrandedUnconfirmed = true;
                }
                assertTrue("M11: unconfirmed <" + tag + ">SubtitleCat - " + phrase + "</" + tag + "> must throw", threwBrandedUnconfirmed);

                boolean threwBrandedWrongQ = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(brandedOutage, "Dune");
                } catch (java.io.IOException expected) {
                    threwBrandedWrongQ = true;
                }
                assertTrue("M11: <" + tag + ">SubtitleCat - " + phrase + "</" + tag + "> for unrelated query Dune must throw", threwBrandedWrongQ);

                // R5-03 Round 12: standalone denial heading MUST still reject even if submitted
                // query equals the phrase!
                boolean threwStandaloneDenial = false;
                try {
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                            "<html><" + tag + ">" + phrase + "</" + tag
                                    + "><body><table class=\"sub-table\"><tbody><tr><td><a href=\"subs/1/Hit.html\">Hit</a></td></tr></tbody></table></body></html>",
                            phrase);
                } catch (java.io.IOException expected) {
                    threwStandaloneDenial = true;
                }
                assertTrue("R5-03: standalone <" + tag + ">" + phrase + "</" + tag + "> must reject even when query equals phrase", threwStandaloneDenial);
            }

            // R5-03 Round 12: branded title with confirmed query retains valid result row!
            java.util.List<OnlineSubtitleSearcher.OnlineSubItem> brandedMatrixHits =
                    OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                            "<!DOCTYPE html><html><head><title>SubtitleCat - " + phrase + "</title></head>"
                                    + "<body><form action=\"index.php\"><input name=\"search\" value=\"" + phrase + "\"></form>"
                                    + "<table class=\"sub-table\"><tbody><tr><td><a href=\"subs/123/Hit.html\">"
                                    + phrase + "</a></td></tr></tbody></table></body></html>",
                            phrase);
            assertEquals("R5-03: branded title for confirmed query `" + phrase + "` must retain 1 hit", 1, brandedMatrixHits.size());
            assertEquals(phrase, brandedMatrixHits.get(0).title);
        }

        // Round 12 exact M11 + R5-03 regressions:
        // 1. `<h1>Search temporarily unavailable</h1>` MUST fail regardless of submitted query.
        String searchTempUnavail =
                "<h1>Search temporarily unavailable</h1><table class=\"sub-table\"><tbody></tbody></table>";
        for (String q : new String[]{null, "Dune", "Temporarily unavailable"}) {
            boolean threw = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(searchTempUnavail, q);
            } catch (java.io.IOException expected) {
                threw = true;
            }
            assertTrue("M11: Search temporarily unavailable must throw for query=" + q, threw);
        }
        // 2. Existing one-hit fixture with `<title>SubtitleCat - Access Denied (2015)</title>`
        //    MUST retain its 1 hit (both 1-arg via `<input value>` and 2-arg with submitted query).
        String brandedAccessDeniedFixture =
                "<!DOCTYPE html><html><head><title>SubtitleCat - Access Denied (2015)</title>"
                        + "<script src=\"https://cdnjs.cloudflare.com/ajax/libs/jquery/3.6.0/jquery.min.js\"></script></head>"
                        + "<body><form action=\"index.php\"><input name=\"search\" value=\"Access Denied (2015)\"></form>"
                        + "<h2>Search results for \"Access Denied (2015)\"</h2>"
                        + "<table class=\"table sub-table\"><tbody><tr><td><a href=\"subs/123/Access-Denied.html\">Access Denied (2015)</a></td><td>503</td></tr></tbody></table></body></html>";
        java.util.List<OnlineSubtitleSearcher.OnlineSubItem> branded1Arg =
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(brandedAccessDeniedFixture);
        assertEquals(1, branded1Arg.size());
        assertEquals("Access Denied (2015)", branded1Arg.get(0).title);
        java.util.List<OnlineSubtitleSearcher.OnlineSubItem> branded2Arg =
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        brandedAccessDeniedFixture, "Access Denied (2015)");
        assertEquals(1, branded2Arg.size());
        assertEquals("Access Denied (2015)", branded2Arg.get(0).title);
        // Suffix brand without `<input>` works when submitted query confirms it, and rejects unconfirmed:
        String brandedSuffixNoInput =
                "<!DOCTYPE html><html><head><title>Access Denied (2015) - SubtitleCat</title></head>"
                        + "<body><table class=\"sub-table\"><tbody><tr><td><a href=\"subs/123/Access-Denied.html\">Access Denied (2015)</a></td></tr></tbody></table></body></html>";
        java.util.List<OnlineSubtitleSearcher.OnlineSubItem> suffixHits =
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        brandedSuffixNoInput, "Access Denied (2015)");
        assertEquals(1, suffixHits.size());
        assertEquals("Access Denied (2015)", suffixHits.get(0).title);
        boolean threwUnconfirmedSuffix = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(brandedSuffixNoInput);
        } catch (java.io.IOException expected) {
            threwUnconfirmedSuffix = true;
        }
        assertTrue("R5-03: unconfirmed branded title without input or query must throw", threwUnconfirmedSuffix);
        // Residual outage text in branded title + short query + spoofed `<input>` MUST fail:
        boolean threwResidualBranded = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><head><title>SubtitleCat - Access Denied (2015) - Service unavailable</title></head><body><table class=\"sub-table\"><tbody></tbody></table></body></html>",
                    "Access Denied (2015)");
        } catch (java.io.IOException expected) {
            threwResidualBranded = true;
        }
        assertTrue("M11: residual Service unavailable in branded title must throw", threwResidualBranded);
        boolean threwShortQuery = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><head><title>SubtitleCat - Service unavailable</title></head><body><table class=\"sub-table\"><tbody></tbody></table></body></html>",
                    "a");
        } catch (java.io.IOException expected) {
            threwShortQuery = true;
        }
        assertTrue("M11: short query `a` must never mask Service unavailable", threwShortQuery);
        boolean threwSpoofedInput = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<html><head><title>SubtitleCat - Service unavailable</title></head><body><form><input name=\"search\" value=\"Service unavailable\"></form><table class=\"sub-table\"><tbody></tbody></table></body></html>",
                    "Dune");
        } catch (java.io.IOException expected) {
            threwSpoofedInput = true;
        }
        assertTrue("M11: submitted query must take precedence over spoofed search input", threwSpoofedInput);

        // Round 13 M11 + R5-03 + R13-01 regressions:
        // 1. HTML whitespace entities (`&nbsp;`, `&#160;`, `&#xA0;`, `&#x00a0;`, `&#32;`, `&ensp;`,
        //    raw UTF-8 `\u00A0`) and inline-tag split words (`<span>un</span>available`) MUST reject!
        for (String ws : new String[]{"&nbsp;", "&NBSP;", "&#160;", "&#xA0;", "&#x00a0;", "&#32;", "&ensp;", "\u00A0"}) {
            String nbspHeading =
                    "<h1>Search temporarily" + ws + "unavailable</h1><table class=\"sub-table\"><tbody></tbody></table>";
            boolean threwNbspNoQ = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(nbspHeading);
            } catch (java.io.IOException expected) {
                threwNbspNoQ = true;
            }
            assertTrue("M11 Round 13: `" + ws + "` in outage heading must reject (no query)", threwNbspNoQ);

            boolean threwNbspWithQ = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(nbspHeading, "Dune");
            } catch (java.io.IOException expected) {
                threwNbspWithQ = true;
            }
            assertTrue("M11 Round 13: `" + ws + "` in outage heading must reject (with query)", threwNbspWithQ);

            boolean threwNbspPara = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        "<html><p>Service" + ws + "unavailable</p><table class=\"sub-table\"><tbody></tbody></table></html>");
            } catch (java.io.IOException expected) {
                threwNbspPara = true;
            }
            assertTrue("M11 Round 13: `" + ws + "` in outage paragraph must reject", threwNbspPara);

            boolean threwNbspCell = false;
            try {
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        "<html><body><table class=\"sub-table\"><tbody><tr><td>0 results for Dune<br>Too"
                                + ws + "many requests</td></tr></tbody></table></body></html>");
            } catch (java.io.IOException expected) {
                threwNbspCell = true;
            }
            assertTrue("M11 Round 13: `" + ws + "` in outage cell must reject", threwNbspCell);
        }

        boolean threwSplitInlineOutage = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<h1>Search temporarily <span>un</span>available</h1><table class=\"sub-table\"><tbody></tbody></table>");
        } catch (java.io.IOException expected) {
            threwSplitInlineOutage = true;
        }
        assertTrue("M11 Round 13: inline-tag split unavailable must still reject", threwSplitInlineOutage);

        // 2. Existing one-hit fixture with inline markup inside quotes
        //    `<h2>Search results for "<strong>Access Denied (2015)</strong>"</h2>` MUST retain its
        //    1 hit in BOTH overloads (and still reject when followed by genuine outage text)!
        String inlineTagHitFixture =
                "<!DOCTYPE html><html><head><title>Search results for Access Denied (2015) - SubtitleCat</title>"
                        + "<script src=\"https://cdnjs.cloudflare.com/ajax/libs/jquery/3.6.0/jquery.min.js\"></script></head>"
                        + "<body><form action=\"index.php\"><input name=\"search\" value=\"Access Denied (2015)\"></form>"
                        + "<h2>Search results for \"<strong>Access Denied (2015)</strong>\"</h2>"
                        + "<table class=\"table sub-table\"><tbody><tr><td><a href=\"subs/123/Access-Denied.html\">Access Denied (2015)</a></td><td>503</td></tr></tbody></table></body></html>";
        java.util.List<OnlineSubtitleSearcher.OnlineSubItem> inline1Arg =
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(inlineTagHitFixture);
        assertEquals(1, inline1Arg.size());
        assertEquals("Access Denied (2015)", inline1Arg.get(0).title);
        java.util.List<OnlineSubtitleSearcher.OnlineSubItem> inline2Arg =
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                        inlineTagHitFixture, "Access Denied (2015)");
        assertEquals(1, inline2Arg.size());
        assertEquals("Access Denied (2015)", inline2Arg.get(0).title);

        boolean threwInlineTrailingOutage = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                    "<!DOCTYPE html><html><body><h2>Search results for \"<strong>Access Denied (2015)</strong>\" - <em>Service unavailable</em></h2><table class=\"sub-table\"><tbody></tbody></table></body></html>",
                    "Access Denied (2015)");
        } catch (java.io.IOException expected) {
            threwInlineTrailingOutage = true;
        }
        assertTrue("M11 Round 13: trailing outage after inline-wrapped confirmed echo must reject", threwInlineTrailingOutage);

        // 3. R13-01 dense single-block repetitive lead-in (10,000x `results for x; ` in one ~150 KB
        //    `<p>` block) MUST complete linearly with offset indexing and still detect trailing outage!
        StringBuilder denseSb = new StringBuilder(160_000);
        denseSb.append("<!DOCTYPE html><html><body><p>");
        for (int i = 0; i < 10_000; i++) {
            denseSb.append("results for x; ");
        }
        String densePrefix = denseSb.toString();
        String denseOk = densePrefix + "</p><table class=\"sub-table\"><tbody></tbody></table></body></html>";
        String denseErr = densePrefix + "Service unavailable</p><table class=\"sub-table\"><tbody></tbody></table></body></html>";
        assertTrue("R13-01: dense 10,000-lead single block without outage must succeed linearly as empty",
                OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(denseOk, "x").isEmpty());
        boolean threwDenseErr = false;
        try {
            OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(denseErr, "x");
        } catch (java.io.IOException expected) {
            threwDenseErr = true;
        }
        assertTrue("R13-01: dense 10,000-lead single block with trailing Service unavailable must throw", threwDenseErr);

        assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                "<!DOCTYPE html><html><body><table class=\"sub-table\"><tr><th>Name</th><th>Downloads</th></tr></table></body></html>").isEmpty());
        assertTrue(OnlineSubtitleSearcher.parseSubtitleCatSearchHtmlStrict(
                "<!DOCTYPE html><html><body><table class=\"sub-table\"><tbody><tr><td>0 results</td></tr></tbody></table></body></html>").isEmpty());
    }

    @Test
    public void danmakuAndSubtitleArchiveDecompressionRejectsOverflow_H13() throws Exception {
        // Build a 9 MiB compressible payload (> 8 MiB subtitle cap & > 6 MiB danmaku cap) wrapped in GZIP
        byte[] bigPlain = new byte[9 * 1024 * 1024];
        java.util.Arrays.fill(bigPlain, (byte) 'A');
        ByteArrayOutputStream gzOut = new ByteArrayOutputStream();
        try (GZIPOutputStream gzos = new GZIPOutputStream(gzOut)) {
            gzos.write(bigPlain);
        }
        byte[] gzBomb = gzOut.toByteArray();

        boolean subOverflowed = false;
        try {
            ExternalSubtitleEngine.decodeBytesChecked(gzBomb);
        } catch (ExternalSubtitleEngine.PayloadTooLargeException expected) {
            subOverflowed = true;
        }
        assertTrue("H13: oversized GZIP subtitle MUST throw PayloadTooLargeException, not truncate or fall back", subOverflowed);

        boolean dmOverflowed = false;
        try {
            DanmakuEngine.parseBytesChecked(gzBomb);
        } catch (DanmakuEngine.PayloadTooLargeException expected) {
            dmOverflowed = true;
        }
        assertTrue("H13: oversized GZIP danmaku MUST throw PayloadTooLargeException, not truncate or fall back", dmOverflowed);
    }

    @Test
    public void repoFingerprintDetectsSameUrlSiteConfigChanges_H15() {
        dev.dragonfly.android.core.Models.ActiveRepo a = new dev.dragonfly.android.core.Models.ActiveRepo();
        a.id = "repo-same-url";
        a.url = "https://example.com/tvbox.json";
        a.spiderJar = "https://example.com/spider.jar";
        dev.dragonfly.android.core.Models.SiteItem sa = new dev.dragonfly.android.core.Models.SiteItem();
        sa.key = "site1";
        sa.api = "https://old-endpoint.example.com/api";
        sa.ext = "{\"rule\":\"v1\"}";
        a.sites.add(sa);

        dev.dragonfly.android.core.Models.ActiveRepo b = new dev.dragonfly.android.core.Models.ActiveRepo();
        b.id = "repo-same-url";
        b.url = "https://example.com/tvbox.json";
        b.spiderJar = "https://example.com/spider.jar";
        dev.dragonfly.android.core.Models.SiteItem sb = new dev.dragonfly.android.core.Models.SiteItem();
        sb.key = "site1";
        sb.api = "https://new-endpoint.example.com/api";
        sb.ext = "{\"rule\":\"v2\"}";
        b.sites.add(sb);

        String fpA = dev.dragonfly.android.core.Models.ActiveRepo.computeFingerprint(a);
        String fpB = dev.dragonfly.android.core.Models.ActiveRepo.computeFingerprint(b);
        assertFalse("H15: same-URL refresh with changed site endpoint/rules MUST yield distinct fingerprint", fpA.equals(fpB));
    }

    @Test
    public void unifiedCustomLiveSourceTransitionsAndIdentitySelection_R4_01_H16() {
        // 1. Live saves source A -> KV batch contains json, name, url
        dev.dragonfly.android.core.Models.CustomLiveSource savedA =
                new dev.dragonfly.android.core.Models.CustomLiveSource("客厅源A", "https://a.example/live.m3u");
        java.util.Map<String, String> kv = new java.util.HashMap<>(savedA.toKvBatchMap());
        dev.dragonfly.android.core.Models.CustomLiveSource loadedA =
                dev.dragonfly.android.core.Models.CustomLiveSource.fromKvValues(
                        kv.get("custom_live_json"), kv.get("custom_live_name"), kv.get("custom_live_url"));
        assertTrue(loadedA.hasUrl());
        assertEquals("https://a.example/live.m3u", loadedA.url);
        assertEquals("客厅源A", loadedA.name);

        // 2. Settings replaces A with B -> overwrites unified json + legacy keys
        dev.dragonfly.android.core.Models.CustomLiveSource savedB =
                new dev.dragonfly.android.core.Models.CustomLiveSource("", "https://b.example/live.m3u");
        kv.putAll(savedB.toKvBatchMap());
        dev.dragonfly.android.core.Models.CustomLiveSource loadedB =
                dev.dragonfly.android.core.Models.CustomLiveSource.fromKvValues(
                        kv.get("custom_live_json"), kv.get("custom_live_name"), kv.get("custom_live_url"));
        assertEquals("https://b.example/live.m3u", loadedB.url);

        // 3. Settings clears source -> unified json clears url AND name (never falls back to stale A!)
        dev.dragonfly.android.core.Models.CustomLiveSource cleared =
                new dev.dragonfly.android.core.Models.CustomLiveSource("", "");
        kv.putAll(cleared.toKvBatchMap());
        dev.dragonfly.android.core.Models.CustomLiveSource loadedCleared =
                dev.dragonfly.android.core.Models.CustomLiveSource.fromKvValues(
                        kv.get("custom_live_json"), kv.get("custom_live_name"), kv.get("custom_live_url"));
        assertFalse(loadedCleared.hasUrl());
        assertEquals("", loadedCleared.url);
        assertEquals("", loadedCleared.name);

        // 4. Empty -> Settings adds C -> visible immediately
        dev.dragonfly.android.core.Models.CustomLiveSource savedC =
                new dev.dragonfly.android.core.Models.CustomLiveSource("", "https://c.example/live.m3u");
        kv.putAll(savedC.toKvBatchMap());
        dev.dragonfly.android.core.Models.CustomLiveSource loadedC =
                dev.dragonfly.android.core.Models.CustomLiveSource.fromKvValues(
                        kv.get("custom_live_json"), kv.get("custom_live_name"), kv.get("custom_live_url"));
        assertTrue(loadedC.hasUrl());
        assertEquals("https://c.example/live.m3u", loadedC.url);

        // 5. Legacy migration (no custom_live_json yet)
        dev.dragonfly.android.core.Models.CustomLiveSource legacy =
                dev.dragonfly.android.core.Models.CustomLiveSource.fromKvValues(
                        null, "老名称", "https://legacy.example/live.txt");
        assertTrue(legacy.hasUrl());
        assertEquals("老名称", legacy.name);
        assertEquals("https://legacy.example/live.txt", legacy.url);

        // 6. H16: Explicit repo source selection resolves by URL identity (never lands on custom slot 0!)
        java.util.List<dev.dragonfly.android.core.Models.LiveSourceItem> sources = new java.util.ArrayList<>();
        dev.dragonfly.android.core.Models.LiveSourceItem customItem = new dev.dragonfly.android.core.Models.LiveSourceItem();
        customItem.name = "自定义";
        customItem.url = "https://repo1.example/live.m3u"; // even if same URL!
        customItem.isCustom = true;
        sources.add(customItem);

        dev.dragonfly.android.core.Models.LiveSourceItem repo1 = new dev.dragonfly.android.core.Models.LiveSourceItem();
        repo1.name = "仓库源1";
        repo1.url = "https://repo1.example/live.m3u";
        sources.add(repo1);

        dev.dragonfly.android.core.Models.LiveSourceItem repo2 = new dev.dragonfly.android.core.Models.LiveSourceItem();
        repo2.name = "仓库源2";
        repo2.url = "https://repo2.example/live.m3u";
        sources.add(repo2);

        assertEquals(1, dev.dragonfly.android.core.Models.CustomLiveSource.resolveSourceStartIndex(
                sources, "https://repo1.example/live.m3u", 0));
        assertEquals(2, dev.dragonfly.android.core.Models.CustomLiveSource.resolveSourceStartIndex(
                sources, "https://repo2.example/live.m3u", 0));

        // H16: When an explicitly selected repo URL vanished (e.g. custom-only list after repo refresh),
        // MUST return SOURCE_NOT_FOUND (-1) instead of silently falling back to custom slot 0 or another repo!
        assertEquals(
                dev.dragonfly.android.core.Models.CustomLiveSource.SOURCE_NOT_FOUND,
                dev.dragonfly.android.core.Models.CustomLiveSource.resolveSourceStartIndex(
                        sources, "https://expired-repo.example/live.m3u", 0));
        java.util.List<dev.dragonfly.android.core.Models.LiveSourceItem> customOnly =
                java.util.Collections.singletonList(customItem);
        assertEquals(
                dev.dragonfly.android.core.Models.CustomLiveSource.SOURCE_NOT_FOUND,
                dev.dragonfly.android.core.Models.CustomLiveSource.resolveSourceStartIndex(
                        customOnly, "https://repo1.example/live.m3u", 0));

        // 7. R4-01: Play custom A (gen=1) -> save C fails & repo fallback B fails (A stays displayed at gen=1
        // while DB holds C) -> clear C captures targetGen=1 -> on clear success:
        //   - if B fails again (displayed stays custom gen=1) -> MUST retire A!
        //   - if B succeeds first (displayed becomes repo gen=2, isCustom=false) -> MUST preserve B!
        //   - if newer custom D loaded first (displayed custom gen=2 != targetGen=1) -> MUST preserve D!
        assertTrue(dev.dragonfly.android.core.Models.LiveCatalogPayload.shouldRetireDisplayedCatalogOnCustomClear(
                true, 1L, 1L));
        assertFalse(dev.dragonfly.android.core.Models.LiveCatalogPayload.shouldRetireDisplayedCatalogOnCustomClear(
                false, 2L, 1L));
        assertFalse(dev.dragonfly.android.core.Models.LiveCatalogPayload.shouldRetireDisplayedCatalogOnCustomClear(
                true, 2L, 1L));
        assertFalse(dev.dragonfly.android.core.Models.LiveCatalogPayload.shouldRetireDisplayedCatalogOnCustomClear(
                true, 1L, -1L));

        // 8. R7-02: Shared LiveAttemptBudget(3) caps mixed worker-thread & main-thread repo
        // generation mismatches to EXACTLY 3 total attempts and 1 terminal callback!
        dev.dragonfly.android.core.Models.LiveAttemptBudget budget =
                new dev.dragonfly.android.core.Models.LiveAttemptBudget(3);
        int executedAttempts = 0;
        int terminalCallbacks = 0;
        String[] mismatchPoints = new String[]{"worker", "main", "main", "worker"};
        for (int step = 0; step < 10; step++) {
            if (!budget.tryConsumeAttempt()) {
                terminalCallbacks++;
                break;
            }
            executedAttempts++;
            String where = mismatchPoints[Math.min(executedAttempts - 1, mismatchPoints.length - 1)];
            if ("main".equals(where) && budget.remaining() <= 0) {
                terminalCallbacks++;
                break;
            }
        }
        assertEquals("R7-02: total snapshot attempts across worker+main mismatches must be exactly 3", 3, executedAttempts);
        assertEquals("R7-02: exhausted budget must emit exactly 1 terminal callback", 1, terminalCallbacks);
        assertEquals(0, budget.remaining());
    }

    @Test
    public void episodeSwitchMatchingAndErrorHumanizer_HIG37_HIG40() {
        // HIG-37: Match episode by exact title, by episode number ignoring resolution tags,
        // and return -1 when target source lacks the active episode (forcing timestamp reset + picker!)
        dev.dragonfly.android.core.Models.PlayLine line = new dev.dragonfly.android.core.Models.PlayLine();
        line.flag = "备用蓝光";
        dev.dragonfly.android.core.Models.EpisodeItem e1 = new dev.dragonfly.android.core.Models.EpisodeItem();
        e1.name = "第01集 1080p";
        e1.url = "http://a/1.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem e2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        e2.name = "EP02 4K";
        e2.url = "http://a/2.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem e3 = new dev.dragonfly.android.core.Models.EpisodeItem();
        e3.name = "第03集";
        e3.url = "http://a/3.m3u8";
        line.episodes.add(e1);
        line.episodes.add(e2);
        line.episodes.add(e3);

        assertEquals(1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(line, "第02集", 5));
        assertEquals(2, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(line, "第03集", 0));
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(line, "第12集", 11));
        // HIG-37 Round 2: Missing middle episode at an IN-BOUNDS index must return -1 (never fall back to wrong ep!)
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(line, "第05集", 1));

        // HIG-37 Round 2: Season + Episode disambiguation (S01E02 matches S01E02, rejects S02E02 and S01E03)
        dev.dragonfly.android.core.Models.PlayLine seasonal = new dev.dragonfly.android.core.Models.PlayLine();
        seasonal.flag = "美剧双语";
        dev.dragonfly.android.core.Models.EpisodeItem s1e2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        s1e2.name = "S01E02";
        s1e2.url = "http://s/102.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem s1e3 = new dev.dragonfly.android.core.Models.EpisodeItem();
        s1e3.name = "S01E03";
        s1e3.url = "http://s/103.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem s2e2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        s2e2.name = "S02E02";
        s2e2.url = "http://s/202.m3u8";
        seasonal.episodes.add(s1e2);
        seasonal.episodes.add(s1e3);
        seasonal.episodes.add(s2e2);
        assertEquals(0, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(seasonal, "第1季 第2集", 2));
        assertEquals(2, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(seasonal, "第2季 第2集", 0));
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(seasonal, "S03E02", 0));

        // HIG-37 Round 3: Unknown-season "第2集" placed BEFORE "第2季 第2集" must NOT steal S02E02 match!
        dev.dragonfly.android.core.Models.PlayLine mixedSeason = new dev.dragonfly.android.core.Models.PlayLine();
        mixedSeason.flag = "混合线路";
        dev.dragonfly.android.core.Models.EpisodeItem bareEp2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        bareEp2.name = "第2集";
        bareEp2.url = "http://m/2.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem s2Ep2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        s2Ep2.name = "第2季 第2集";
        s2Ep2.url = "http://m/s2e2.m3u8";
        mixedSeason.episodes.add(bareEp2);
        mixedSeason.episodes.add(s2Ep2);
        assertEquals(1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(mixedSeason, "S02E02", 0));

        // HIG-37 Round 3: Distinct non-numeric titles must NEVER match by raw index
        dev.dragonfly.android.core.Models.PlayLine nonNumeric = new dev.dragonfly.android.core.Models.PlayLine();
        nonNumeric.flag = "花絮线路";
        dev.dragonfly.android.core.Models.EpisodeItem nn1 = new dev.dragonfly.android.core.Models.EpisodeItem();
        nn1.name = "正片";
        nn1.url = "http://n/main.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem nn2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        nn2.name = "彩蛋";
        nn2.url = "http://n/extra.m3u8";
        nonNumeric.episodes.add(nn1);
        nonNumeric.episodes.add(nn2);
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(nonNumeric, "预告片", 0));
        assertEquals(0, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(nonNumeric, "正片", 1));

        // HIG-37 Round 5: Duplicate identical normalized titles must be rejected as ambiguous (-1)
        dev.dragonfly.android.core.Models.PlayLine duplicateTitles = new dev.dragonfly.android.core.Models.PlayLine();
        duplicateTitles.flag = "同名线路";
        dev.dragonfly.android.core.Models.EpisodeItem dupA = new dev.dragonfly.android.core.Models.EpisodeItem();
        dupA.name = "第2集";
        dupA.url = "http://dup/a.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem dupB = new dev.dragonfly.android.core.Models.EpisodeItem();
        dupB.name = "第2集";
        dupB.url = "http://dup/b.m3u8";
        duplicateTitles.episodes.add(dupA);
        duplicateTitles.episodes.add(dupB);
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(duplicateTitles, "第2集", 0));

        // HIG-37 Round 5: S01E02 against [S02E02, 第2集] must reject unknown-season fallback when conflicting season exists
        dev.dragonfly.android.core.Models.PlayLine s1Conflict = new dev.dragonfly.android.core.Models.PlayLine();
        s1Conflict.flag = "季冲突线路";
        dev.dragonfly.android.core.Models.EpisodeItem s2Only = new dev.dragonfly.android.core.Models.EpisodeItem();
        s2Only.name = "S02E02";
        s2Only.url = "http://c/s2e2.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem bare2 = new dev.dragonfly.android.core.Models.EpisodeItem();
        bare2.name = "第2集";
        bare2.url = "http://c/bare2.m3u8";
        s1Conflict.episodes.add(s2Only);
        s1Conflict.episodes.add(bare2);
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(s1Conflict, "S01E02", 0));

        // HIG-37 Round 6: Whole-line Season 2 evidence ([S02E01, 第2集, S02E03]) must also reject S01E02!
        dev.dragonfly.android.core.Models.PlayLine s2LineBare2 = new dev.dragonfly.android.core.Models.PlayLine();
        s2LineBare2.flag = "全季冲突线路";
        dev.dragonfly.android.core.Models.EpisodeItem s2e1 = new dev.dragonfly.android.core.Models.EpisodeItem();
        s2e1.name = "S02E01";
        s2e1.url = "http://c/s2e1.m3u8";
        dev.dragonfly.android.core.Models.EpisodeItem s2e3 = new dev.dragonfly.android.core.Models.EpisodeItem();
        s2e3.name = "S02E03";
        s2e3.url = "http://c/s2e3.m3u8";
        s2LineBare2.episodes.add(s2e1);
        s2LineBare2.episodes.add(bare2);
        s2LineBare2.episodes.add(s2e3);
        assertEquals(-1, dev.dragonfly.android.player.PlayerActivity.findMatchingEpisodeIndex(s2LineBare2, "S01E02", 0));

        // R4-HIG-05 + R5-HIG-03: Field-level merge, Web untouched-enabled resolution, AND partial-read fail-closed!
        dev.dragonfly.android.core.LocalProxyServer.LanBridgeState init =
                new dev.dragonfly.android.core.LocalProxyServer.LanBridgeState(false, "1111");
        dev.dragonfly.android.core.LocalProxyServer.LanBridgeState afterNativePin =
                dev.dragonfly.android.core.LocalProxyServer.mergeLanBridgePatch(
                        init, null, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.SET, "  999999  ");
        assertFalse(afterNativePin.enabled);
        assertEquals("999999", afterNativePin.pin);
        dev.dragonfly.android.core.LocalProxyServer.LanBridgeState afterWebToggle =
                dev.dragonfly.android.core.LocalProxyServer.mergeLanBridgePatch(
                        afterNativePin, Boolean.TRUE, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.KEEP, "");
        assertTrue(afterWebToggle.enabled);
        assertEquals("999999", afterWebToggle.pin);
        dev.dragonfly.android.core.LocalProxyServer.LanBridgeState afterClear =
                dev.dragonfly.android.core.LocalProxyServer.mergeLanBridgePatch(
                        afterWebToggle, null, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.CLEAR, "");
        assertTrue(afterClear.enabled);
        assertEquals("", afterClear.pin);

        // R4-HIG-05: Stale Web page (orig_enabled=0, checkbox untouched) editing ONLY PIN passes enabledPatch=null!
        java.util.HashMap<String, String> webOnlyPin = new java.util.HashMap<>();
        webOnlyPin.put("orig_enabled", "0");
        webOnlyPin.put("pin", "7777");
        assertNull(dev.dragonfly.android.core.LocalProxyServer.resolveWebBridgeEnabledPatch(webOnlyPin));
        java.util.HashMap<String, String> webToggleOn = new java.util.HashMap<>();
        webToggleOn.put("enabled_patch", "1");
        assertEquals(Boolean.TRUE, dev.dragonfly.android.core.LocalProxyServer.resolveWebBridgeEnabledPatch(webToggleOn));

        // R5-HIG-03 (P0): Partial first-read failure (enabled="1" OK, pin read ERROR) MUST fail closed
        // and refuse KEEP commits instead of publishing enabled=true with empty PIN!
        final boolean[] pinReadFails = new boolean[]{true};
        final int[] writeCount = new int[]{0};
        try {
            dev.dragonfly.android.core.LocalProxyServer.resetLanBridgeStateForTest(
                    new dev.dragonfly.android.core.LocalProxyServer.LanBridgeStorage() {
                        @Override
                        public dev.dragonfly.android.core.CoreBridge.KvReadResult readKv(String key) {
                            if ("lan_bridge_enabled".equals(key)) {
                                return dev.dragonfly.android.core.CoreBridge.KvReadResult.success("1");
                            }
                            if ("lan_bridge_pin".equals(key)) {
                                return pinReadFails[0]
                                        ? dev.dragonfly.android.core.CoreBridge.KvReadResult.error()
                                        : dev.dragonfly.android.core.CoreBridge.KvReadResult.success("8888");
                            }
                            return dev.dragonfly.android.core.CoreBridge.KvReadResult.success(null);
                        }

                        @Override
                        public boolean writeBatch(java.util.Map<String, String> entries) {
                            writeCount[0]++;
                            return true;
                        }
                    });
            dev.dragonfly.android.core.LocalProxyServer.LanBridgeLoadResult failedLoad =
                    dev.dragonfly.android.core.LocalProxyServer.loadLanBridgeStateResultSync();
            assertFalse(failedLoad.ok);
            assertFalse(dev.dragonfly.android.core.LocalProxyServer.isLanBridgeStateReady());
            assertFalse(dev.dragonfly.android.core.LocalProxyServer.isBridgeAuthorizedForTest(
                    false, new java.util.HashMap<>(), new java.util.HashMap<>()));
            dev.dragonfly.android.core.LocalProxyServer.LanBridgeCommitResult blockedCommit =
                    dev.dragonfly.android.core.LocalProxyServer.commitLanBridgePatchSync(
                            Boolean.TRUE, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.KEEP, "");
            assertFalse(blockedCommit.ok);
            assertEquals(0, writeCount[0]);

            // Once storage recovers, retry succeeds and strictly enforces PIN "8888"!
            pinReadFails[0] = false;
            dev.dragonfly.android.core.LocalProxyServer.LanBridgeLoadResult recovered =
                    dev.dragonfly.android.core.LocalProxyServer.loadLanBridgeStateResultSync();
            assertTrue(recovered.ok);
            assertTrue(recovered.state.enabled);
            assertEquals("8888", recovered.state.pin);
            assertFalse(dev.dragonfly.android.core.LocalProxyServer.isBridgeAuthorizedForTest(
                    false, new java.util.HashMap<>(), new java.util.HashMap<>()));
            java.util.HashMap<String, String> authHdr = new java.util.HashMap<>();
            authHdr.put("x-bridge-pin", "8888");
            assertTrue(dev.dragonfly.android.core.LocalProxyServer.isBridgeAuthorizedForTest(
                    false, new java.util.HashMap<>(), authHdr));

            // R6-HIG-06: KEEP toggle preserves pinVersion (no false Web conflict!), while SET/CLEAR increments it
            long verBeforeToggle = dev.dragonfly.android.core.LocalProxyServer.getLanBridgeState().pinVersion;
            dev.dragonfly.android.core.LocalProxyServer.LanBridgeCommitResult toggledOff =
                    dev.dragonfly.android.core.LocalProxyServer.commitLanBridgePatchSync(
                            Boolean.FALSE, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.KEEP, "");
            assertTrue(toggledOff.ok);
            assertEquals(verBeforeToggle, toggledOff.state.pinVersion);
            dev.dragonfly.android.core.LocalProxyServer.LanBridgeCommitResult toggledOn =
                    dev.dragonfly.android.core.LocalProxyServer.commitLanBridgePatchSync(
                            Boolean.TRUE, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.KEEP, "");
            assertTrue(toggledOn.ok);
            assertEquals(verBeforeToggle, toggledOn.state.pinVersion);

            // R6-HIG-01 (P0): Paired Android /proxy URL receives a short-lived resource-scoped playback ticket
            // while foreign CDN URLs remain completely untouched (no ticket, no PIN!)
            String rawT4 = "{\"url\":\"proxy://do=quark&id=ep1\",\"extra\":\"https://cdn.foreign.example/v.mp4\"}";
            String rewritten = dev.dragonfly.android.core.LocalProxyServer.rewriteLanProxyUrlsWithTickets(
                    rawT4, "http://192.168.1.8:9978");
            assertTrue(rewritten.contains("http://192.168.1.8:9978/proxy?do=quark&id=ep1&pt="));
            assertTrue(rewritten.contains("\"extra\":\"https://cdn.foreign.example/v.mp4\""));
            assertFalse(rewritten.contains("8888"));
            int ptIdx = rewritten.indexOf("pt=") + 3;
            String ticket = rewritten.substring(ptIdx, rewritten.indexOf('"', ptIdx));
            java.util.HashMap<String, String> matchParams = new java.util.HashMap<>();
            matchParams.put("do", "quark");
            matchParams.put("id", "ep1");
            matchParams.put("pt", ticket);
            assertTrue(dev.dragonfly.android.core.LocalProxyServer.isProxyTicketAuthorized(matchParams));
            // Same ticket MUST NOT authorize a different resource (id=ep2)!
            java.util.HashMap<String, String> otherParams = new java.util.HashMap<>();
            otherParams.put("do", "quark");
            otherParams.put("id", "ep2");
            otherParams.put("pt", ticket);
            assertFalse(dev.dragonfly.android.core.LocalProxyServer.isProxyTicketAuthorized(otherParams));

            // R7-HIG-03: Query containing `opt=` (substring "pt="), stale `pt=expired`, AND JSON-escaped
            // `\u0026` / `\u003d` / `\/` (both loopback and already-LAN-escaped) MUST receive a fresh
            // exact `pt` ticket matching the JSON-decoded request query!
            String optAndStaleJson = "{\"u1\":\"proxy://do=quark&opt=hd&id=ep3\","
                    + "\"u2\":\"http:\\/\\/127.0.0.1:" + dev.dragonfly.android.core.LocalProxyServer.getPort()
                    + "\\/proxy?do=quark\\u0026opt\\u003d1\\u0026pt\\u003dstale_dead\\u0026url=http:\\/\\/cdn.ex\\/a.m3u8\\u0026id=ep4\","
                    + "\"u3\":\"http:\\/\\/192.168.1.8:9978\\/proxy?do=quark\\u0026opt=4k\\u0026id=ep5\"}";
            String rewrittenOpt = dev.dragonfly.android.core.LocalProxyServer.rewriteLanProxyUrlsWithTickets(
                    optAndStaleJson, "http://192.168.1.8:9978");
            assertFalse("stale pt must be replaced: " + rewrittenOpt,
                    rewrittenOpt.contains("stale_dead"));
            org.json.JSONObject parsedOpt;
            try {
                parsedOpt = new org.json.JSONObject(rewrittenOpt);
                String[] urlsToCheck = new String[] {
                        parsedOpt.getString("u1"),
                        parsedOpt.getString("u2"),
                        parsedOpt.getString("u3")
                };
                for (String u : urlsToCheck) {
                    assertTrue("Expected LAN proxy URL: " + u, u.startsWith("http://192.168.1.8:9978/proxy?"));
                    String q = u.substring(u.indexOf('?') + 1);
                    java.util.HashMap<String, String> params = new java.util.HashMap<>();
                    for (String seg : q.split("&")) {
                        int eq = seg.indexOf('=');
                        String k = java.net.URLDecoder.decode(eq >= 0 ? seg.substring(0, eq) : seg, "UTF-8");
                        String v = java.net.URLDecoder.decode(eq >= 0 ? seg.substring(eq + 1) : "", "UTF-8");
                        params.put(k, v);
                    }
                    assertTrue("Decoded URL must carry fresh valid pt ticket: " + u,
                            params.containsKey("pt") && !params.get("pt").isEmpty());
                    assertTrue("Ticket must authorize exact decoded resource: " + u,
                            dev.dragonfly.android.core.LocalProxyServer.isProxyTicketAuthorized(params));
                    java.util.HashMap<String, String> tampered = new java.util.HashMap<>(params);
                    tampered.put("id", "tampered_other");
                    assertFalse("Ticket must reject tampered resource: " + u,
                            dev.dragonfly.android.core.LocalProxyServer.isProxyTicketAuthorized(tampered));
                }
            } catch (Exception e) {
                throw new AssertionError("Failed parsing rewritten LAN proxy JSON: " + rewrittenOpt, e);
            }

            // R8-HIG-05: Clock-controlled long-playback ticket lifecycle:
            // 1) Active playback Range/seek within 15m slides TTL forward (still VALID at t=25m!)
            // 2) Idle pause > 15m without renewal returns EXPIRED (distinct from INVALID!)
            // 3) Re-resolving while paired issues a fresh VALID ticket; rotating PIN or disabling
            //    bridge revokes even renewed tickets immediately as INVALID (never EXPIRED)!
            final long[] fakeNow = new long[] { 1_000_000L };
            dev.dragonfly.android.core.LocalProxyServer.setClockForTest(() -> fakeNow[0]);
            try {
                String longJson = dev.dragonfly.android.core.LocalProxyServer.rewriteLanProxyUrlsWithTickets(
                        "{\"url\":\"proxy://do=quark&id=long_ep\"}", "http://192.168.1.8:9978");
                int lpIdx = longJson.indexOf("pt=") + 3;
                String longTicket = longJson.substring(lpIdx, longJson.indexOf('"', lpIdx));
                java.util.HashMap<String, String> longParams = new java.util.HashMap<>();
                longParams.put("do", "quark");
                longParams.put("id", "long_ep");
                longParams.put("pt", longTicket);

                // Active fetch at +14m slides TTL to +29m -> still VALID at +25m!
                fakeNow[0] += 14L * 60L * 1000L;
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.VALID,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(longParams));
                fakeNow[0] += 11L * 60L * 1000L; // total +25m
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.VALID,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(longParams));

                // Pause > 15m (advance +16m) -> expires cleanly as EXPIRED!
                fakeNow[0] += 16L * 60L * 1000L;
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.EXPIRED,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(longParams));
                assertFalse(dev.dragonfly.android.core.LocalProxyServer.isProxyTicketAuthorized(longParams));

                // Re-resolve while bridge is still authorized -> fresh ticket is VALID!
                String renewedJson = dev.dragonfly.android.core.LocalProxyServer.rewriteLanProxyUrlsWithTickets(
                        "{\"url\":\"proxy://do=quark&id=long_ep\"}", "http://192.168.1.8:9978");
                int rpIdx = renewedJson.indexOf("pt=") + 3;
                String renewedTicket = renewedJson.substring(rpIdx, renewedJson.indexOf('"', rpIdx));
                java.util.HashMap<String, String> renewedParams = new java.util.HashMap<>();
                renewedParams.put("do", "quark");
                renewedParams.put("id", "long_ep");
                renewedParams.put("pt", renewedTicket);
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.VALID,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(renewedParams));

                // 4-hour hard session cap: even with active touches every 10 minutes, once > 4h
                // elapses from issuance, the ticket expires cleanly as EXPIRED!
                String capJson = dev.dragonfly.android.core.LocalProxyServer.rewriteLanProxyUrlsWithTickets(
                        "{\"url\":\"proxy://do=quark&id=cap_ep\"}", "http://192.168.1.8:9978");
                int cpIdx = capJson.indexOf("pt=") + 3;
                String capTicket = capJson.substring(cpIdx, capJson.indexOf('"', cpIdx));
                java.util.HashMap<String, String> capParams = new java.util.HashMap<>();
                capParams.put("do", "quark");
                capParams.put("id", "cap_ep");
                capParams.put("pt", capTicket);
                for (int step = 0; step < 23; step++) {
                    fakeNow[0] += 10L * 60L * 1000L; // 230 min < 240 min
                    assertEquals(
                            dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.VALID,
                            dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(capParams));
                }
                fakeNow[0] += 11L * 60L * 1000L; // 241 min > 4h hard cap (even though <15m since last touch!)
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.EXPIRED,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(capParams));

                // Rotating PIN increments pinVersion AND immediately revokes ALL tickets as INVALID!
                String freshForRotateJson = dev.dragonfly.android.core.LocalProxyServer.rewriteLanProxyUrlsWithTickets(
                        "{\"url\":\"proxy://do=quark&id=rot_ep\"}", "http://192.168.1.8:9978");
                int frIdx = freshForRotateJson.indexOf("pt=") + 3;
                String freshForRotate = freshForRotateJson.substring(frIdx, freshForRotateJson.indexOf('"', frIdx));
                java.util.HashMap<String, String> rotParams = new java.util.HashMap<>();
                rotParams.put("do", "quark");
                rotParams.put("id", "rot_ep");
                rotParams.put("pt", freshForRotate);
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.VALID,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(rotParams));
                dev.dragonfly.android.core.LocalProxyServer.LanBridgeCommitResult rotated =
                        dev.dragonfly.android.core.LocalProxyServer.commitLanBridgePatchSync(
                                null, dev.dragonfly.android.core.LocalProxyServer.PinPatchKind.SET, "9999");
                assertTrue(rotated.ok);
                assertEquals(verBeforeToggle + 1L, rotated.state.pinVersion);
                assertFalse(dev.dragonfly.android.core.LocalProxyServer.isProxyTicketAuthorized(matchParams));
                assertEquals(
                        dev.dragonfly.android.core.LocalProxyServer.ProxyTicketCheck.INVALID,
                        dev.dragonfly.android.core.LocalProxyServer.checkProxyTicket(rotParams));
            } finally {
                dev.dragonfly.android.core.LocalProxyServer.setClockForTest(null);
            }
        } finally {
            dev.dragonfly.android.core.LocalProxyServer.resetLanBridgeStateForTest(null);
        }

        // HIG-40: Technical exception strings, proxy internals, and raw ASCII errors are humanized cleanly
        String netMsg = dev.dragonfly.android.ui.Theme.humanizeError("java.net.SocketTimeoutException: failed to connect to 127.0.0.1", "连接失败");
        assertTrue(netMsg.contains("超时"));
        assertFalse(netMsg.contains("SocketTimeoutException"));
        assertFalse(netMsg.contains("127.0.0.1"));

        String decMsg = dev.dragonfly.android.ui.Theme.humanizeError("androidx.media3.exoplayer.ExoPlaybackException: codec decoder error", "播放失败");
        assertTrue(decMsg.contains("解码"));
        assertFalse(decMsg.contains("ExoPlaybackException"));

        String shortRaw = dev.dragonfly.android.ui.Theme.humanizeError("ECONNREFUSED", "连接失败");
        assertEquals("连接失败", shortRaw);
    }
}
