package dev.dragonfly.android;

import org.junit.Test;

import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.Map;
import java.util.TreeMap;

import dev.dragonfly.android.core.CloudDriveStore;
import dev.dragonfly.android.core.CloudQrLogin;
import dev.dragonfly.android.ui.QrBitmap;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

public class CloudQrLoginTest {

    @Test
    public void parsesQuarkAndUcQrFlowsAndValidatesRequiredCookies() throws Exception {
        String qJson = "{\"status\":2000000,\"message\":\"ok\",\"data\":{\"members\":{\"token\":\"sta_q_123\"}}}";
        CloudQrLogin.Session q = CloudQrLogin.parseQuarkUcToken(CloudQrLogin.Provider.QUARK, "rid-1", qJson);
        assertTrue(q.qrContent.startsWith("https://su.quark.cn/4_eMHBJ?"));
        assertTrue(q.qrContent.contains("token=sta_q_123"));
        assertTrue(q.qrContent.contains("client_id=532"));

        String uJson = "{\"status\":\"2000000\",\"message\":\"ok\",\"data\":{\"members\":{\"token\":\"sta_u_456\"}}}";
        CloudQrLogin.Session u = CloudQrLogin.parseQuarkUcToken(CloudQrLogin.Provider.UC, "rid-2", uJson);
        assertTrue(u.qrContent.startsWith("https://su.uc.cn/1_n0ZCv?"));
        assertTrue(u.qrContent.contains("token=sta_u_456"));
        assertTrue(u.qrContent.contains("client_id=381"));

        assertEquals(CloudQrLogin.PollStatus.WAITING,
                CloudQrLogin.parseQuarkUcPoll("{\"status\":50004001,\"message\":\"Query result is empty\"}").status);
        assertEquals(CloudQrLogin.PollStatus.EXPIRED,
                CloudQrLogin.parseQuarkUcPoll("{\"status\":50004002,\"message\":\"expired\"}").status);

        CloudQrLogin.PollResult ok = CloudQrLogin.parseQuarkUcPoll(
                "{\"status\":2000000,\"data\":{\"members\":{\"service_ticket\":\"ST-777\"}}}");
        assertEquals(CloudQrLogin.PollStatus.CONFIRMED, ok.status);
        assertEquals("ST-777", ok.credential);

        // Partial jar without __pus must be rejected
        Map<String, String> partial = new TreeMap<>();
        partial.put("sid", "only_sid");
        try {
            CloudQrLogin.validateQuarkUcJar(partial, true, true);
            fail("Expected missing __pus to fail");
        } catch (Exception expected) {
            assertTrue(expected.getMessage().contains("__pus"));
        }

        // __pus without __puus and failed followup must be rejected
        partial.put("__pus", "pus_val");
        try {
            CloudQrLogin.validateQuarkUcJar(partial, false, false);
            fail("Expected missing __puus with failed followup to fail");
        } catch (Exception expected) {
            assertTrue(expected.getMessage().contains("__puus"));
        }

        // Complete __pus + __puus passes
        partial.put("__puus", "puus_val");
        String cookie = CloudQrLogin.validateQuarkUcJar(partial, true, false);
        assertTrue(cookie.contains("__pus=pus_val"));
        assertTrue(cookie.contains("__puus=puus_val"));
    }

    @Test
    public void parsesAliyunGenerateBizExtGbkFallbackAndRejectsInvalid() throws Exception {
        String gen = "{\"content\":{\"data\":{\"t\":1798105576218,\"codeContent\":\"https://passport.aliyundrive.com/qrcodeCheck.htm?lgToken=abc\",\"ck\":\"ck_1\"},\"status\":0,\"success\":true}}";
        CloudQrLogin.Session sess = CloudQrLogin.parseAliGenerate(gen);
        assertEquals("ck_1", sess.token);
        assertEquals("1798105576218", sess.auxA);

        // UTF-8 bizExt with nested empty refreshToken falls back to root refreshToken
        String bizJson = "{\"pds_login_result\":{\"refreshToken\":\"  \",\"nickName\":\"蜻蜓\"},\"refreshToken\":\"rt_root_ok\"}";
        String bizB64 = java.util.Base64.getEncoder().encodeToString(bizJson.getBytes(StandardCharsets.UTF_8));
        String poll = "{\"content\":{\"data\":{\"qrCodeStatus\":\"CONFIRMED\",\"bizExt\":\"" + bizB64 + "\"}}}";
        CloudQrLogin.PollResult res = CloudQrLogin.parseAliPoll(poll);
        assertEquals(CloudQrLogin.PollStatus.CONFIRMED, res.status);
        assertEquals("rt_root_ok", res.credential);
        assertEquals("蜻蜓", res.accountHint);

        // GBK-encoded Chinese nickname must decode cleanly via strict UTF-8 -> GBK fallback (no mojibake!)
        String gbkJson = "{\"pds_login_result\":{\"refreshToken\":\"rt_gbk_ok\",\"nickName\":\"蜻蜓用户\"}}";
        byte[] gbkBytes = gbkJson.getBytes(Charset.forName("GBK"));
        String gbkB64 = java.util.Base64.getEncoder().withoutPadding().encodeToString(gbkBytes);
        CloudQrLogin.PollResult gbkRes = CloudQrLogin.parseAliPoll(
                "{\"content\":{\"data\":{\"qrCodeStatus\":\"CONFIRMED\",\"bizExt\":\"" + gbkB64 + "\"}}}");
        assertEquals(CloudQrLogin.PollStatus.CONFIRMED, gbkRes.status);
        assertEquals("rt_gbk_ok", gbkRes.credential);
        assertEquals("蜻蜓用户", gbkRes.accountHint);

        // Missing qrCodeStatus must fail instead of defaulting to WAITING
        try {
            CloudQrLogin.parseAliPoll("{\"content\":{\"data\":{}}}");
            fail("Expected missing qrCodeStatus to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }

        // Invalid Base64 characters must fail strictly
        try {
            CloudQrLogin.parseAliPoll("{\"content\":{\"data\":{\"qrCodeStatus\":\"CONFIRMED\",\"bizExt\":\"!!!bad_b64!!!\"}}}");
            fail("Expected invalid Base64 to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
    }

    @Test
    public void parses115AndBilibiliFlowsMergesDeletesAndChecksAllowlist() throws Exception {
        String t115 = "{\"state\":1,\"code\":0,\"data\":{\"uid\":\"u115\",\"time\":1700000000,\"sign\":\"s115\",\"qrcode\":\"https://115.com/scan/dg-u115\"}}";
        CloudQrLogin.Session s115 = CloudQrLogin.parse115Token(t115);
        assertEquals("https://115.com/scan/dg-u115", s115.qrContent);
        assertEquals(CloudQrLogin.PollStatus.SCANNED, CloudQrLogin.parse115Status("{\"state\":1,\"data\":{\"status\":1}}"));

        // Empty body, error state, unknown status must NOT silently map to WAITING
        try {
            CloudQrLogin.parse115Status("");
            fail("Expected empty 115 status to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
        try {
            CloudQrLogin.parse115Status("{\"state\":0,\"code\":99}");
            fail("Expected state=0 to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
        try {
            CloudQrLogin.parse115Status("{\"state\":1,\"data\":{\"status\":99}}");
            fail("Expected unknown 115 status to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
        // 115 login state=0 or missing SEID must be rejected
        try {
            CloudQrLogin.parse115LoginCookie("{\"state\":0,\"data\":{\"cookie\":{\"UID\":\"1\",\"CID\":\"2\",\"SEID\":\"3\"}}}", Collections.emptyList());
            fail("Expected 115 state=0 login to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
        try {
            CloudQrLogin.parse115LoginCookie("{\"state\":1,\"data\":{\"cookie\":{\"UID\":\"1\",\"CID\":\"2\"}}}", Collections.emptyList());
            fail("Expected 115 missing SEID to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }

        CloudQrLogin.PollResult ok115 = CloudQrLogin.parse115LoginCookie(
                "{\"state\":1,\"data\":{\"user_name\":\"u1\",\"cookie\":{\"UID\":\"1\",\"CID\":\"2\",\"SEID\":\"3\"}}}",
                Collections.emptyList());
        assertEquals(CloudQrLogin.PollStatus.CONFIRMED, ok115.status);
        assertTrue(ok115.credential.contains("UID=1"));
        assertTrue(ok115.credential.contains("SEID=3"));

        // Bilibili top-level error or missing SESSDATA must be rejected
        try {
            CloudQrLogin.parseBiliPoll("{\"code\":-400,\"data\":{\"code\":0}}", Collections.emptyList());
            fail("Expected Bili top-level code != 0 to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
        try {
            CloudQrLogin.parseBiliPoll("{\"code\":0,\"data\":{\"code\":0,\"url\":\"https://passport.biligame.com/x?DedeUserID=88\"}}", Collections.emptyList());
            fail("Expected Bili missing SESSDATA to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }

        CloudQrLogin.PollResult okBili = CloudQrLogin.parseBiliPoll(
                "{\"code\":0,\"data\":{\"code\":0,\"url\":\"https://passport.biligame.com/x/passport-login/web/crossDomain?DedeUserID=88&SESSDATA=s1&bili_jct=j2\"}}",
                Collections.singletonList("SESSDATA=hdr_s1; Path=/; HttpOnly"));
        assertEquals(CloudQrLogin.PollStatus.CONFIRMED, okBili.status);
        assertTrue(okBili.credential.contains("SESSDATA=hdr_s1"));
        assertTrue(okBili.credential.contains("bili_jct=j2"));
        assertEquals("UID 88", okBili.accountHint);

        // Cookie deletion directive must actively delete prior entry of same name
        Map<String, String> jar = new TreeMap<>();
        CloudQrLogin.mergeSetCookies(jar, Arrays.asList(
                "__pus=old; Path=/",
                "__kp=kp1; Path=/",
                "__pus=fresh; Path=/",
                "__kp=cleared; Max-Age=0; Path=/",
                "gone=deleted; Max-Age=0"
        ));
        assertEquals("__pus=fresh", CloudQrLogin.formatCookieHeader(jar));

        // HTTPS provider domain allowlist checks
        assertTrue(CloudQrLogin.isAllowedProviderUrl(CloudQrLogin.Provider.QUARK, "https://drive-pc.quark.cn/1/clouddrive/config"));
        assertFalse(CloudQrLogin.isAllowedProviderUrl(CloudQrLogin.Provider.QUARK, "http://pan.quark.cn/account/info"));
        assertFalse(CloudQrLogin.isAllowedProviderUrl(CloudQrLogin.Provider.QUARK, "https://evil-quark.cn/steal"));
        assertFalse(CloudQrLogin.isAllowedProviderUrl(CloudQrLogin.Provider.BILI, "https://evil.example.com/crossDomain"));
    }

    @Test
    public void encodesOfflineQrMatrixForProviderUrls() throws Exception {
        boolean[][] matrix = QrBitmap.encodeMatrix("https://su.quark.cn/4_eMHBJ?token=test&client_id=532", 64);
        assertNotNull(matrix);
        assertTrue(matrix.length >= 33);
        assertEquals(matrix.length, matrix[0].length);
    }

    @Test
    public void rejectsFloatingPointStatusCodesAndRollsBackPartialCloudSave() throws Exception {
        // Floating-point status (2.9) must NOT truncate to CONFIRMED (2)
        try {
            CloudQrLogin.parse115Status("{\"state\":1,\"data\":{\"status\":2.9}}");
            fail("Expected floating-point 115 status 2.9 to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }
        try {
            CloudQrLogin.parseBiliPoll("{\"code\":0,\"data\":{\"code\":0.5}}", Collections.emptyList());
            fail("Expected floating-point Bili code 0.5 to fail");
        } catch (Exception expected) {
            assertNotNull(expected.getMessage());
        }

        // Transactional batch commit: Ali QR submits both KV_ALI_TOKEN and KV_ALI_OPEN=""
        // in one atomic SQLite batch; failure leaves cached state untouched.
        Map<String, String> captured = new HashMap<>();
        CloudDriveStore.Config initial = new CloudDriveStore.Config();
        initial.aliToken = "old_rt";
        initial.aliOpenToken = "old_open";

        CloudDriveStore store = CloudDriveStore.get();
        try {
            store.setKvBatchWriterForTesting(batch -> {
                captured.clear();
                captured.putAll(batch);
                return false; // simulate transactional failure
            }, initial);

            boolean ok = store.updateProviderCredential(null, CloudQrLogin.Provider.ALI, "new_rt");
            assertFalse(ok);
            assertEquals(2, captured.size());
            assertEquals("new_rt", captured.get(CloudDriveStore.KV_ALI_TOKEN));
            assertEquals("", captured.get(CloudDriveStore.KV_ALI_OPEN));
            assertEquals("old_rt", store.getCached().aliToken);
            assertEquals("old_open", store.getCached().aliOpenToken);

            store.setKvBatchWriterForTesting(batch -> true, initial);
            assertTrue(store.updateProviderCredential(null, CloudQrLogin.Provider.ALI, "new_rt"));
            assertEquals("new_rt", store.getCached().aliToken);
            assertEquals("", store.getCached().aliOpenToken);
        } finally {
            store.setKvBatchWriterForTesting(null, new CloudDriveStore.Config());
        }
    }
}
