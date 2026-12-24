package dev.dragonfly.android;

import org.junit.Test;

import java.nio.charset.StandardCharsets;
import java.util.List;

import dev.dragonfly.android.core.CloudDriveStore;
import dev.dragonfly.android.core.JarLoader;
import dev.dragonfly.android.core.LocalProxyServer;
import dev.dragonfly.android.core.Models;
import dev.dragonfly.android.core.WebViewSniffer;
import dev.dragonfly.android.ui.ImageHelper;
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

    @Test
    public void cloudDriveStoreResolvesVirtualFilesAndEnrichesExt() {
        CloudDriveStore.Config cfg = new CloudDriveStore.Config();
        cfg.quarkCookie = "__pus=quark123; __kp=abc";
        cfg.ucCookie = "__pus=uc456";
        cfg.aliToken = "0123456789abcdef0123456789abcdef";
        cfg.cookie115 = "UID=1; CID=2";
        assertEquals(4, cfg.configuredCount());

        byte[] q = CloudDriveStore.resolveVirtualFile(cfg, "TV/quark_cookie.txt");
        assertNotNull(q);
        assertEquals("__pus=quark123; __kp=abc", new String(q, StandardCharsets.UTF_8));

        byte[] u = CloudDriveStore.resolveVirtualFile(cfg, "tvbox/uc_cookie.txt");
        assertNotNull(u);
        assertEquals("__pus=uc456", new String(u, StandardCharsets.UTF_8));

        byte[] json = CloudDriveStore.resolveVirtualFile(cfg, "tvbox/lib/tokenm.json");
        assertNotNull(json);
        String jsonStr = new String(json, StandardCharsets.UTF_8);
        assertTrue(jsonStr.contains("__pus=quark123"));
        assertTrue(jsonStr.contains("__pus=uc456"));
        assertTrue(jsonStr.contains("0123456789abcdef0123456789abcdef"));

        // Path traversal must be rejected
        assertNull(CloudDriveStore.resolveVirtualFile(cfg, "../etc/passwd"));

        String enriched = CloudDriveStore.enrichSpiderExt(cfg, "{\"quark_cookie\":\"\",\"uc_cookie\":\"file://TV/uc_cookie.txt\"}");
        assertTrue(enriched.contains("__pus=quark123"));
        assertTrue(enriched.contains("__pus=uc456"));
    }

    @Test
    public void parsePosterSpecHandlesAtHeadersAndProtocolRelativeUrls() {
        ImageHelper.ParsedPoster p1 = ImageHelper.parsePosterSpec(
                "https://img9.doubanio.com/view/photo/s.jpg@Referer=https://movie.douban.com/@User-Agent=CustomUA");
        assertEquals("https://img9.doubanio.com/view/photo/s.jpg", p1.url);
        assertEquals("https://movie.douban.com/", p1.headers.get("Referer"));
        assertEquals("CustomUA", p1.headers.get("User-Agent"));

        ImageHelper.ParsedPoster p2 = ImageHelper.parsePosterSpec("//img3.doubanio.com/p123.jpg");
        assertEquals("https://img3.doubanio.com/p123.jpg", p2.url);

        ImageHelper.ParsedPoster p3 = ImageHelper.parsePosterSpec("proxy://do=pic&url=abc");
        assertEquals("http://127.0.0.1:9978/proxy?do=pic&url=abc", p3.url);

        ImageHelper.ParsedPoster p4 = ImageHelper.parsePosterSpec("data:image/png;base64,iVBORw0KGgo=");
        assertTrue(p4.isDataUri);
    }

    @Test
    public void verifyNeonP0FixesProxyArraySnifferQueryAndSecretSanitize() {
        // P0-04: multi-quality JSONArray with proxy:// URLs + subtitles
        String multiPlay = "{\"url\":[\"4K原画\",\"proxy://do=quark&type=m3u8&id=1\",\"1080P\",\"proxy://do=quark&type=m3u8&id=2\"],\"subs\":[{\"name\":\"中字\",\"url\":\"https://sub.test/zh.srt\"}]}";
        Models.PlayResolved pr = Models.parseSpiderPlay(multiPlay);
        assertEquals("proxy://do=quark&type=m3u8&id=1", pr.url);
        assertEquals(2, pr.variants.size());
        assertEquals("4K原画", pr.variants.get(0).label);
        assertEquals(1, pr.subtitles.size());

        // P0-05: HTML parse page containing `?url=...m3u8` must NOT be treated as direct video!
        assertFalse(WebViewSniffer.looksLikeDirectVideo("https://jx.example/parse.html?url=https://a.com/v.m3u8"));
        assertTrue(WebViewSniffer.isKnownWebPlayerPage("https://v.qq.com/x/cover/abc.html"));
        assertFalse(WebViewSniffer.isKnownWebPlayerPage("https://dl-pc-zb.quark.cn/download/123456?auth_key=xyz"));

        // P1-02: sanitize Cookie: prefix & newlines + return null (404) for empty individual files
        assertEquals("__pus=abc; __kp=123", CloudDriveStore.sanitizeSecret("Cookie: __pus=abc;\r\n__kp=123\n"));
        CloudDriveStore.Config emptyCfg = new CloudDriveStore.Config();
        assertNull(CloudDriveStore.resolveVirtualFile(emptyCfg, "TV/quark_cookie.txt"));
        assertNotNull(CloudDriveStore.resolveVirtualFile(emptyCfg, "TV/tokenm.json"));

        // Phase B0: exact boundary 376 & 377 byte fake PNG without TS sync must NOT throw OOB!
        byte[] boundary377 = new byte[377];
        boundary377[0] = (byte) 0x89;
        boundary377[1] = 'P';
        boundary377[2] = 'N';
        boundary377[3] = 'G';
        assertEquals(377, LocalProxyServer.stripFakeImageTsPrefix(boundary377).length);
        assertTrue(LocalProxyServer.isLoopbackRemoteIp("127.0.0.1"));
        assertTrue(LocalProxyServer.isLoopbackRemoteIp("::1"));
        assertFalse(LocalProxyServer.isLoopbackRemoteIp("192.168.1.55"));
    }

    @Test
    public void subtitleParsingMimeDetectionAndEngineBadgesWork() {
        // Parse both `subs` array (with lang/format) and single `subt` string used by Quark/Ali spiders
        String json = "{\"url\":\"https://cdn.example/movie.mkv\","
                + "\"subs\":[{\"name\":\"简中特效\",\"url\":\"proxy://do=quark&sub=1\",\"format\":\"ass\",\"lang\":\"zh-Hans\"}],"
                + "\"subt\":\"https://cdn.example/en.vtt\"}";
        Models.PlayResolved pr = Models.parseSpiderPlay(json);
        assertEquals(2, pr.subtitles.size());
        assertEquals("简中特效", pr.subtitles.get(0).name);
        assertEquals("zh-Hans", pr.subtitles.get(0).lang);
        assertEquals("https://cdn.example/en.vtt", pr.subtitles.get(1).url);

        // Subtitle MIME detection (URL extension, explicit format, SAF displayName fallback)
        assertEquals("text/vtt", dev.dragonfly.android.player.ExoPlayerHolder.detectSubtitleMime("https://x/a.vtt?t=1", ""));
        assertEquals("text/x-ssa", dev.dragonfly.android.player.ExoPlayerHolder.detectSubtitleMime("content://docs/123", "", "双语特效.ass"));
        assertEquals("application/ttml+xml", dev.dragonfly.android.player.ExoPlayerHolder.detectSubtitleMime("https://x/a.ttml", ""));
        assertEquals("application/x-subrip", dev.dragonfly.android.player.ExoPlayerHolder.detectSubtitleMime("content://docs/456", "", "movie.srt"));

        // Unified Player Engine + Decoder labels & language tags
        assertEquals("Media3 · 智能硬解", dev.dragonfly.android.player.ExoPlayerHolder.engineAndDecoderBadge(
                dev.dragonfly.android.player.ExoPlayerHolder.ENGINE_EXO,
                dev.dragonfly.android.player.ExoPlayerHolder.DECODER_AUTO));
        assertEquals("Media3 · 纯硬解", dev.dragonfly.android.player.ExoPlayerHolder.engineAndDecoderBadge(
                dev.dragonfly.android.player.ExoPlayerHolder.ENGINE_EXO,
                dev.dragonfly.android.player.ExoPlayerHolder.DECODER_HW_ONLY));
        assertEquals("Media3 · FFmpeg软解", dev.dragonfly.android.player.ExoPlayerHolder.engineAndDecoderBadge(
                dev.dragonfly.android.player.ExoPlayerHolder.ENGINE_EXO,
                dev.dragonfly.android.player.ExoPlayerHolder.DECODER_FFMPEG_PREFER));
        assertEquals("系统原生", dev.dragonfly.android.player.ExoPlayerHolder.engineAndDecoderBadge(
                dev.dragonfly.android.player.ExoPlayerHolder.ENGINE_SYSTEM,
                dev.dragonfly.android.player.ExoPlayerHolder.DECODER_AUTO));
        assertEquals("简体中文", dev.dragonfly.android.player.ExoPlayerHolder.friendlyLanguage("zh-Hans"));
        assertEquals("", dev.dragonfly.android.player.ExoPlayerHolder.friendlyLanguage("null"));
        assertEquals("ASS", dev.dragonfly.android.player.ExoPlayerHolder.friendlySubtitleCodec("text/x-ssa"));
    }

    @Test
    public void auditRegressionQrDetectionAndNullSubtitleJsonFields() {
        // P0-2: Real Quark/UC/Aliyun/qrserver/data-uri QR URLs must all match; video URLs must NOT
        assertTrue(ImageHelper.looksLikeQrImageUrl("http://127.0.0.1:9978/proxy?do=quark&type=qrcode"));
        assertTrue(ImageHelper.looksLikeQrImageUrl("proxy://do=uc&type=qr"));
        assertTrue(ImageHelper.looksLikeQrImageUrl("https://cdn.example/qrcode.png?t=12345"));
        assertTrue(ImageHelper.looksLikeQrImageUrl("https://api.qrserver.com/v1/create-qr-code/?size=240x240&data=abc"));
        assertTrue(ImageHelper.looksLikeQrImageUrl("data:image/png;base64,iVBORw0KGgo="));
        assertFalse(ImageHelper.looksLikeQrImageUrl("https://cdn.example/movie.m3u8?qrcode=1"));
        assertFalse(ImageHelper.looksLikeQrImageUrl("https://cdn.example/movie.mp4?do=qr"));
        assertFalse(ImageHelper.looksLikeQrImageUrl("https://cdn.example/poster.jpg"));

        // P1-4: Explicit JSON `null` in subtitle `lang`/`format`/`name` must never serialize as literal "null"
        String nullSubsJson = "{\"url\":\"https://cdn.example/video.mp4\","
                + "\"subs\":[{\"name\":null,\"url\":\"https://cdn.example/a.srt\",\"format\":null,\"lang\":null}]}";
        Models.PlayResolved pr = Models.parseSpiderPlay(nullSubsJson);
        assertEquals(1, pr.subtitles.size());
        assertEquals("字幕1", pr.subtitles.get(0).name);
        assertEquals("", pr.subtitles.get(0).format);
        assertEquals("", pr.subtitles.get(0).lang);
    }
}
