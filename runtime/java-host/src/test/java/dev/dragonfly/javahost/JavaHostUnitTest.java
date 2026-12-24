package dev.dragonfly.javahost;

import android.app.AlertDialog;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.net.Uri;
import android.util.Base64;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONObject;
import org.junit.Test;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

import static org.junit.Assert.*;

/**
 * Unit tests verifying Dragonfly JavaHost core capabilities:
 * - Disguised JAR prefix stripping & MD5 parsing
 * - Pure java.base PNG Bitmap encoding + AlertDialog QR capture & loopback `/qr/` serving
 * - Virtual cloud-drive credential sync (`/file/TV/quark_cookie.txt`, `tokenm.json`)
 * - Persistent SharedPreferences & Android Base64 / Uri shims
 * - Unified `DragonflyJavaHostBridge.handleJson` RPC protocol (Desktop NDJSON + iOS JNI)
 */
public class JavaHostUnitTest {
    @Test
    public void stripsDisguisedJpgHeaderAndParsesMd5Spec() {
        String[] parsed = JarSpecDownloader.parseSpiderSpec(
                "https://cdn.test/fan.jpg;md5;0123456789abcdef0123456789ABCDEF");
        assertEquals("https://cdn.test/fan.jpg", parsed[0]);
        assertEquals("0123456789abcdef0123456789abcdef", parsed[1]);

        // Reject path traversal & non-32-hex MD5 values (P0-1 security guard)
        assertEquals("", JarSpecDownloader.parseSpiderSpec("https://cdn.test/fan.jpg;md5;../../../etc/passwd")[1]);
        assertEquals("", JarSpecDownloader.parseSpiderSpec("https://cdn.test/fan.jpg;md5;..\\..\\evil")[1]);
        assertEquals("", JarSpecDownloader.parseSpiderSpec("https://cdn.test/fan.jpg;md5;ABCD1234")[1]);

        byte[] fake = new byte[]{(byte) 0xFF, (byte) 0xD8, (byte) 0xFF, 0x11, 'P', 'K', 0x03, 0x04, 0x14, 0x00};
        byte[] cleaned = JarSpecDownloader.stripDisguisedJarPrefix(fake);
        assertEquals(6, cleaned.length);
        assertEquals('P', cleaned[0]);
        assertEquals('K', cleaned[1]);
    }

    @Test
    public void capturesQrBitmapFromAlertDialogAndServesViaLoopbackProxy() throws Exception {
        File tmp = Files.createTempDirectory("df-jh-test").toFile();
        JSONObject cfg = new JSONObject();
        cfg.put("id", "t1");
        cfg.put("cmd", "configure");
        cfg.put("cache_dir", new File(tmp, "cache").getAbsolutePath());
        cfg.put("data_dir", new File(tmp, "data").getAbsolutePath());
        JSONObject cloud = new JSONObject();
        cloud.put("quark_cookie", "__pus=test_quark_cookie");
        cloud.put("uc_cookie", "__pus=test_uc_cookie");
        cloud.put("bili_cookie", "SESSDATA=test_bili");
        cfg.put("cloud", cloud);

        JSONObject cfgResp = new JSONObject(DragonflyJavaHostBridge.handleJson(cfg.toString()));
        assertTrue(cfgResp.getBoolean("ok"));
        int proxyPort = cfgResp.getJSONObject("data").getInt("proxy_port");
        assertTrue(proxyPort > 0);

        // Verify virtual cloud file HTTP serving (including bili_cookie)
        HttpURLConnection conn = (HttpURLConnection) new URL("http://127.0.0.1:" + proxyPort + "/file/TV/quark_cookie.txt").openConnection();
        assertEquals(200, conn.getResponseCode());
        String body = new String(conn.getInputStream().readAllBytes(), StandardCharsets.UTF_8);
        assertEquals("__pus=test_quark_cookie", body);
        assertEquals("SESSDATA=test_bili",
                new String(HostRuntimeState.resolveVirtualFile("TV/bili_cookie.txt"), StandardCharsets.UTF_8));
        // Clearing a credential removes the stale virtual file on disk
        JSONObject clearCfg = new JSONObject();
        clearCfg.put("id", "t1b");
        clearCfg.put("cmd", "configure");
        clearCfg.put("cloud", new JSONObject().put("bili_cookie", ""));
        assertTrue(new JSONObject(DragonflyJavaHostBridge.handleJson(clearCfg.toString())).getBoolean("ok"));
        assertNull(HostRuntimeState.resolveVirtualFile("TV/bili_cookie.txt"));
        assertFalse(new File(HostRuntimeState.getVirtualStorageDir(), "TV/bili_cookie.txt").exists());

        // Build a synthetic QR Bitmap and show it inside an AlertDialog just like Quark/Aliyun spiders do!
        Bitmap bmp = Bitmap.createBitmap(32, 32, Bitmap.Config.ARGB_8888);
        bmp.eraseColor(Color.WHITE);
        bmp.setPixel(10, 10, Color.BLACK);
        byte[] png = bmp.toPngBytes();
        assertTrue(png.length > 32);
        assertEquals((byte) 0x89, png[0]);
        assertEquals('P', png[1]);
        assertEquals('N', png[2]);
        assertEquals('G', png[3]);

        ImageView iv = new ImageView(HostRuntimeState.getActivity());
        iv.setImageBitmap(bmp);
        LinearLayout box = new LinearLayout(HostRuntimeState.getActivity());
        TextView tv = new TextView(HostRuntimeState.getActivity());
        tv.setText("请使用夸克 App 扫码登录");
        box.addView(tv);
        box.addView(iv);

        new AlertDialog.Builder(HostRuntimeState.getActivity())
                .setTitle("夸克网盘授权")
                .setView(box)
                .show();

        JSONObject pollResp = new JSONObject(DragonflyJavaHostBridge.handleJson("{\"id\":\"t2\",\"cmd\":\"poll_qr\"}"));
        assertTrue(pollResp.getBoolean("ok"));
        JSONObject qr = pollResp.getJSONObject("data").getJSONObject("qr");
        assertEquals("夸克网盘授权", qr.getString("title"));
        assertTrue(qr.getString("data_uri").startsWith("data:image/png;base64,"));
        assertTrue(qr.getString("image_url").contains("/qr/"));

        // Verify loopback /qr/<id>.png serves real PNG bytes
        HttpURLConnection qrConn = (HttpURLConnection) new URL(qr.getString("image_url")).openConnection();
        assertEquals(200, qrConn.getResponseCode());
        byte[] servedPng = qrConn.getInputStream().readAllBytes();
        assertEquals((byte) 0x89, servedPng[0]);
        assertEquals('P', servedPng[1]);

        // Verify SharedPreferences persistence & Android Base64/Uri shims
        SharedPreferences sp = HostRuntimeState.getApplication().getSharedPreferences("quark_test", 0);
        sp.edit().putString("token", "abc123").commit();
        assertEquals("abc123", sp.getString("token", ""));

        String b64 = Base64.encodeToString("蜻蜓TV".getBytes(StandardCharsets.UTF_8), Base64.NO_WRAP);
        assertEquals("蜻蜓TV", new String(Base64.decode(b64, Base64.DEFAULT), StandardCharsets.UTF_8));
        Uri u = Uri.parse("proxy://do=quark&id=42&name=%E8%9C%BB%E8%9C%93");
        assertEquals("proxy", u.getScheme());
        assertEquals("42", u.getQueryParameter("id"));
    }
}
