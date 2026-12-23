package dev.dragonfly.android;

import org.junit.Test;

import java.nio.charset.StandardCharsets;
import java.util.List;

import dev.dragonfly.android.core.JarLoader;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.ui.Theme;

import static org.junit.Assert.*;

/**
 * JVM unit tests verifying TVBox JAR prefix stripping, MD5 spec parsing,
 * M3U8 proxy rewriting, fake-PNG TS unwrapping, Spider JSON parsing, and sniffer URL detection.
 */
public class JarAndProxyUnitTest {
    @Test
    public void parseSpiderSpecAndStripImageDisguisedJar() {
        String[] spec = JarLoader.parseSpiderSpec("https://cdn.example/fan.jpg;md5;F78E7F35F6E3");
        assertEquals("https://cdn.example/fan.jpg", spec[0]);
        assertEquals("f78e7f35f6e3", spec[1]);

        byte[] fakeJpgJar = new byte[]{(byte) 0xFF, (byte) 0xD8, (byte) 0xFF, 0x00, 'P', 'K', 0x03, 0x04, 0x14, 0x00};
        byte[] stripped = JarLoader.stripDisguisedJarPrefix(fakeJpgJar);
        assertEquals(6, stripped.length);
        assertEquals('P', stripped[0]);
        assertEquals('K', stripped[1]);
    }

    @Test
    public void stripFakePngPrefixFromDisguisedTsSegment() {
        byte[] pngPrefix = new byte[]{(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n', 1, 2, 3, 4};
        byte[] ts = new byte[188 * 3];
        ts[0] = 0x47;
        ts[188] = 0x47;
        ts[376] = 0x47;
        byte[] combined = new byte[pngPrefix.length + ts.length];
        System.arraycopy(pngPrefix, 0, combined, 0, pngPrefix.length);
        System.arraycopy(ts, 0, combined, pngPrefix.length, ts.length);

        byte[] cleaned = LocalProxyServer.stripFakeImageTsPrefix(combined);
        assertEquals(ts.length, cleaned.length);
        assertEquals(0x47, cleaned[0]);
        assertEquals(0x47, cleaned[188]);
    }

    @Test
    public void rewriteM3u8AndInferDoubanReferer() {
        String manifest = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:2.0,\nseg01.png\n";
        String rewritten = LocalProxyServer.rewriteM3u8(manifest, "https://cdn.example/live/index.m3u8", "m1");
        assertTrue(rewritten.contains("/seg?t=m1&u="));
        assertTrue(rewritten.contains("#EXT-X-KEY:METHOD=AES-128,URI=\"http://127.0.0.1:"));
        assertEquals("https://movie.douban.com/", LocalProxyServer.inferImageReferer("https://img9.doubanio.com/view/photo/s.jpg"));
    }

    @Test
    public void parseSpiderHomeFiltersDetailAndPlay() {
        Models.SiteItem site = new Models.SiteItem();
        site.key = "wogg";
        site.name = "玩偶哥哥";
        site.api = "csp_Wogg";

        String homeJson = "{\"class\":[{\"type_id\":\"1\",\"type_name\":\"电影\"}],\"filters\":{\"1\":[{\"key\":\"year\",\"name\":\"年份\",\"value\":[{\"n\":\"2026\",\"v\":\"2026\"}]}]},\"list\":[{\"vod_id\":\"88\",\"vod_name\":\"三体\",\"vod_pic\":\"https://img9.doubanio.com/a.jpg\",\"vod_remarks\":\"4K\"}]}";
        Models.HomeResult home = Models.parseSpiderHome(homeJson, site);
        assertEquals(1, home.categories.size());
        assertEquals(1, home.categories.get(0).filters.size());
        assertEquals("2026", home.categories.get(0).filters.get(0).values.get(0).value);
        assertEquals(1, home.items.size());
        assertEquals("三体", home.items.get(0).title);

        String detJson = "{\"list\":[{\"vod_id\":\"88\",\"vod_name\":\"三体\",\"vod_play_from\":\"蓝光$$$备用\",\"vod_play_url\":\"第1集$https://a/1.m3u8#第2集$https://a/2.m3u8$$$HD$https://b/1.mp4\"}]}";
        Models.VodDetailItem det = Models.parseSpiderDetail(detJson, site);
        assertNotNull(det);
        assertEquals(2, det.playLines.size());
        assertEquals(2, det.playLines.get(0).episodes.size());
        assertEquals("https://a/2.m3u8", det.playLines.get(0).episodes.get(1).url);

        String playJson = "{\"url\":\"https://cdn.example/play.m3u8\",\"header\":{\"Referer\":\"https://ref.test/\"},\"parse\":0}";
        Models.PlayResolved pr = Models.parseSpiderPlay(playJson);
        assertEquals("https://cdn.example/play.m3u8", pr.url);
        assertEquals("https://ref.test/", pr.headers.get("Referer"));
        assertFalse(pr.needSniff);
        assertTrue(WebViewSniffer.looksLikeDirectVideo(pr.url));
        assertTrue(WebViewSniffer.isLocalProxyUrl("http://127.0.0.1:9978/proxy?do=ali&type=m3u8"));
        assertTrue(WebViewSniffer.isLocalProxyUrl("proxy://do=quark&id=123"));
        assertEquals("http://127.0.0.1:9978/proxy?do=ali&type=m3u8", LocalProxyServer.normalizeProxyScheme("proxy://do=ali&type=m3u8"));
        assertFalse(WebViewSniffer.looksLikeDirectVideo("https://cdn.example/poster.jpg"));
        assertEquals("玩偶哥哥", Theme.cleanCompactSiteLabel("👽玩偶哥哥 | 4K 弹幕"));
        assertEquals("立播", Theme.cleanCompactSiteLabel("⭐立播 | 不卡"));
        assertEquals("瓜子", Theme.cleanCompactSiteLabel("👀瓜子┃不卡"));
    }
}
