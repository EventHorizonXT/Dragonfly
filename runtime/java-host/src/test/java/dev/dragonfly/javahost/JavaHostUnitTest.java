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

    @Test
    public void fixesReversedDex2JarArrayCopyAndNormalizesPkcs7Cipher() throws Exception {
        short[] dst = new short[4];
        short[] src = new short[]{101, 202, 303, 404};
        OnDemandDexClassLoader.fixD2jArrayCopy(dst, 0, src, 0, src.length);
        assertArrayEquals(src, dst);

        javax.crypto.Cipher c1 = OnDemandDexClassLoader.getCipher("AES/CBC/PKCS7Padding");
        assertNotNull(c1);
        javax.crypto.Cipher c2 = OnDemandDexClassLoader.getCipher("AES/ECB/PKCS7Padding", "BC");
        assertNotNull(c2);
        assertEquals("AES/CBC/PKCS5Padding", OnDemandDexClassLoader.normalizeCipherTransformation("AES/CBC/PKCS7Padding"));

        // L01: Run real synthetic dex2jar-translated bytecode through GuardRewritingClassVisitor
        // and verify BOTH:
        // 1) `$d2j$hex$0$decode_short -> iconst_0 -> iconst_4 -> System.arraycopy` IS rewritten to
        //    `OnDemandDexClassLoader.fixD2jArrayCopy` and executes accurately with reversed args;
        // 2) an ordinary `System.arraycopy(src, 0, dst, 0, 4)` is NOT rewritten and still works!
        String fixtureInternalName = "dev/dragonfly/javahost/SyntheticD2jArrayCopyFixture";
        org.objectweb.asm.ClassWriter cw = new org.objectweb.asm.ClassWriter(
                org.objectweb.asm.ClassWriter.COMPUTE_FRAMES | org.objectweb.asm.ClassWriter.COMPUTE_MAXS);
        cw.visit(org.objectweb.asm.Opcodes.V17, org.objectweb.asm.Opcodes.ACC_PUBLIC,
                fixtureInternalName, null, "java/lang/Object", null);

        // static short[] $d2j$hex$0$decode_short() { return new short[]{11, 22, 33, 44}; }
        org.objectweb.asm.MethodVisitor mvDec = cw.visitMethod(
                org.objectweb.asm.Opcodes.ACC_PUBLIC | org.objectweb.asm.Opcodes.ACC_STATIC,
                "$d2j$hex$0$decode_short", "()[S", null, null);
        mvDec.visitCode();
        mvDec.visitInsn(org.objectweb.asm.Opcodes.ICONST_4);
        mvDec.visitIntInsn(org.objectweb.asm.Opcodes.NEWARRAY, org.objectweb.asm.Opcodes.T_SHORT);
        int[] vals = new int[]{11, 22, 33, 44};
        for (int i = 0; i < vals.length; i++) {
            mvDec.visitInsn(org.objectweb.asm.Opcodes.DUP);
            mvDec.visitInsn(org.objectweb.asm.Opcodes.ICONST_0 + i);
            mvDec.visitIntInsn(org.objectweb.asm.Opcodes.BIPUSH, vals[i]);
            mvDec.visitInsn(org.objectweb.asm.Opcodes.SASTORE);
        }
        mvDec.visitInsn(org.objectweb.asm.Opcodes.ARETURN);
        mvDec.visitMaxs(0, 0);
        mvDec.visitEnd();

        // static short[] runBuggyD2jCopy(): pushes (dst, 0, $d2j$hex$0$decode_short(), 0, 4) -> System.arraycopy
        org.objectweb.asm.MethodVisitor mvBuggy = cw.visitMethod(
                org.objectweb.asm.Opcodes.ACC_PUBLIC | org.objectweb.asm.Opcodes.ACC_STATIC,
                "runBuggyD2jCopy", "()[S", null, null);
        mvBuggy.visitCode();
        mvBuggy.visitInsn(org.objectweb.asm.Opcodes.ICONST_4);
        mvBuggy.visitIntInsn(org.objectweb.asm.Opcodes.NEWARRAY, org.objectweb.asm.Opcodes.T_SHORT);
        mvBuggy.visitVarInsn(org.objectweb.asm.Opcodes.ASTORE, 0);
        mvBuggy.visitVarInsn(org.objectweb.asm.Opcodes.ALOAD, 0);
        mvBuggy.visitInsn(org.objectweb.asm.Opcodes.ICONST_0);
        mvBuggy.visitMethodInsn(org.objectweb.asm.Opcodes.INVOKESTATIC,
                fixtureInternalName, "$d2j$hex$0$decode_short", "()[S", false);
        mvBuggy.visitInsn(org.objectweb.asm.Opcodes.ICONST_0);
        mvBuggy.visitInsn(org.objectweb.asm.Opcodes.ICONST_4);
        mvBuggy.visitMethodInsn(org.objectweb.asm.Opcodes.INVOKESTATIC,
                "java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V", false);
        mvBuggy.visitVarInsn(org.objectweb.asm.Opcodes.ALOAD, 0);
        mvBuggy.visitInsn(org.objectweb.asm.Opcodes.ARETURN);
        mvBuggy.visitMaxs(0, 0);
        mvBuggy.visitEnd();

        // static short[] runOrdinaryCopy(short[] input): ordinary System.arraycopy(input, 0, dst, 0, 4)
        org.objectweb.asm.MethodVisitor mvOrd = cw.visitMethod(
                org.objectweb.asm.Opcodes.ACC_PUBLIC | org.objectweb.asm.Opcodes.ACC_STATIC,
                "runOrdinaryCopy", "([S)[S", null, null);
        mvOrd.visitCode();
        mvOrd.visitInsn(org.objectweb.asm.Opcodes.ICONST_4);
        mvOrd.visitIntInsn(org.objectweb.asm.Opcodes.NEWARRAY, org.objectweb.asm.Opcodes.T_SHORT);
        mvOrd.visitVarInsn(org.objectweb.asm.Opcodes.ASTORE, 1);
        mvOrd.visitVarInsn(org.objectweb.asm.Opcodes.ALOAD, 0);
        mvOrd.visitInsn(org.objectweb.asm.Opcodes.ICONST_0);
        mvOrd.visitVarInsn(org.objectweb.asm.Opcodes.ALOAD, 1);
        mvOrd.visitInsn(org.objectweb.asm.Opcodes.ICONST_0);
        mvOrd.visitInsn(org.objectweb.asm.Opcodes.ICONST_4);
        mvOrd.visitMethodInsn(org.objectweb.asm.Opcodes.INVOKESTATIC,
                "java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V", false);
        mvOrd.visitVarInsn(org.objectweb.asm.Opcodes.ALOAD, 1);
        mvOrd.visitInsn(org.objectweb.asm.Opcodes.ARETURN);
        mvOrd.visitMaxs(0, 0);
        mvOrd.visitEnd();
        cw.visitEnd();

        byte[] rawClassBytes = cw.toByteArray();
        org.objectweb.asm.ClassWriter rewrittenCw = new org.objectweb.asm.ClassWriter(
                org.objectweb.asm.ClassWriter.COMPUTE_FRAMES | org.objectweb.asm.ClassWriter.COMPUTE_MAXS);
        new org.objectweb.asm.ClassReader(rawClassBytes).accept(
                new OnDemandDexClassLoader.GuardRewritingClassVisitor(
                        rewrittenCw, "unit-test-sha", java.util.Collections.emptyMap()),
                0);
        byte[] rewrittenBytes = rewrittenCw.toByteArray();

        // Inspect rewritten bytecode calls in both methods!
        final java.util.List<String> buggyCalls = new java.util.ArrayList<>();
        final java.util.List<String> ordinaryCalls = new java.util.ArrayList<>();
        new org.objectweb.asm.ClassReader(rewrittenBytes).accept(
                new org.objectweb.asm.ClassVisitor(org.objectweb.asm.Opcodes.ASM9) {
                    @Override
                    public org.objectweb.asm.MethodVisitor visitMethod(int access, String name, String desc, String sig, String[] ex) {
                        return new org.objectweb.asm.MethodVisitor(org.objectweb.asm.Opcodes.ASM9) {
                            @Override
                            public void visitMethodInsn(int opcode, String owner, String mName, String mDesc, boolean itf) {
                                if ("runBuggyD2jCopy".equals(name)) {
                                    buggyCalls.add(owner + "." + mName);
                                } else if ("runOrdinaryCopy".equals(name)) {
                                    ordinaryCalls.add(owner + "." + mName);
                                }
                            }
                        };
                    }
                },
                0);
        assertTrue("dex2jar reversed arraycopy must be rewritten to fixD2jArrayCopy",
                buggyCalls.contains("dev/dragonfly/javahost/OnDemandDexClassLoader.fixD2jArrayCopy"));
        assertFalse("dex2jar reversed arraycopy must no longer call java/lang/System.arraycopy",
                buggyCalls.contains("java/lang/System.arraycopy"));
        assertTrue("ordinary System.arraycopy must stay untouched",
                ordinaryCalls.contains("java/lang/System.arraycopy"));
        assertFalse("ordinary System.arraycopy must NOT be rewritten to fixD2jArrayCopy",
                ordinaryCalls.contains("dev/dragonfly/javahost/OnDemandDexClassLoader.fixD2jArrayCopy"));

        // Execute the rewritten class and assert both methods return the exact expected arrays!
        ClassLoader memLoader = new ClassLoader(JavaHostUnitTest.class.getClassLoader()) {
            Class<?> defineFixture(byte[] bytes) {
                return defineClass("dev.dragonfly.javahost.SyntheticD2jArrayCopyFixture", bytes, 0, bytes.length);
            }
        };
        Class<?> fixtureCls = (Class<?>) memLoader.getClass()
                .getDeclaredMethod("defineFixture", byte[].class)
                .invoke(memLoader, (Object) rewrittenBytes);
        short[] buggyOut = (short[]) fixtureCls.getMethod("runBuggyD2jCopy").invoke(null);
        assertArrayEquals(new short[]{11, 22, 33, 44}, buggyOut);
        short[] ordInput = new short[]{7, 8, 9, 10};
        short[] ordOut = (short[]) fixtureCls.getMethod("runOrdinaryCopy", short[].class).invoke(null, (Object) ordInput);
        assertArrayEquals(ordInput, ordOut);
    }

    @Test
    public void isolatesPerRequestQrAttributionAcrossPooledHandlerAndConcurrentRequests() throws Exception {
        HostRuntimeState.clearPendingQr();
        android.os.Handler handler = new android.os.Handler();

        // 1. Warm up BOTH pooled Handler threads inside an earlier request ("req-old")
        final java.util.concurrent.CountDownLatch warmLatch = new java.util.concurrent.CountDownLatch(2);
        HostRuntimeState.beginRequestQrScope("req-old");
        try {
            handler.post(warmLatch::countDown);
            handler.post(warmLatch::countDown);
            assertTrue(warmLatch.await(5, java.util.concurrent.TimeUnit.SECONDS));
        } finally {
            HostRuntimeState.endRequestQrScope("req-old");
        }

        // 2. Now run Play (posting async QR onto the ALREADY-WARMED Handler pool) & Home concurrently,
        // PLUS emit an unattributed global QR from an unrelated background thread!
        final HostRuntimeState.QrPrompt[] playResult = new HostRuntimeState.QrPrompt[1];
        final HostRuntimeState.QrPrompt[] homeResult = new HostRuntimeState.QrPrompt[1];
        final java.util.concurrent.CountDownLatch playCaptured = new java.util.concurrent.CountDownLatch(1);
        final java.util.concurrent.CountDownLatch homeFinished = new java.util.concurrent.CountDownLatch(1);

        Thread homeThread = new Thread(() -> {
            HostRuntimeState.beginRequestQrScope("req-home");
            try {
                playCaptured.await();
                // Home completes AFTER Play posted QR on reused Handler AND after unattributed global QR -> must get NULL!
                homeResult[0] = HostRuntimeState.consumeQrForRequest("req-home");
            } catch (InterruptedException ignored) {
            } finally {
                HostRuntimeState.endRequestQrScope("req-home");
                homeFinished.countDown();
            }
        });
        Thread playThread = new Thread(() -> {
            HostRuntimeState.beginRequestQrScope("req-play");
            try {
                final java.util.concurrent.CountDownLatch postedDone = new java.util.concurrent.CountDownLatch(1);
                handler.post(() -> {
                    HostRuntimeState.captureQrUrl("夸克授权", "扫码播放", "https://qr.test/play-handler-ep2");
                    postedDone.countDown();
                });
                assertTrue(postedDone.await(5, java.util.concurrent.TimeUnit.SECONDS));
                // Also test unattributed background QR cannot be hijacked by req-home
                Thread bg = new Thread(() -> HostRuntimeState.captureQrUrl("未知来源", "背景扫码", "https://qr.test/unscoped"));
                bg.start();
                bg.join(3000);
                playCaptured.countDown();
                homeFinished.await();
                playResult[0] = HostRuntimeState.consumeQrForRequest("req-play");
            } catch (InterruptedException ignored) {
            } finally {
                HostRuntimeState.endRequestQrScope("req-play");
            }
        });

        homeThread.start();
        playThread.start();
        homeThread.join(5000);
        playThread.join(5000);

        assertNull("Old warm-up request must NEVER receive Play's Handler QR",
                HostRuntimeState.consumeQrForRequest("req-old"));
        assertNull("Concurrent Home request must NEVER claim Play's QR or unscoped global QR", homeResult[0]);
        assertNotNull("Play request must receive its own Handler-propagated QR prompt", playResult[0]);
        assertEquals("https://qr.test/play-handler-ep2", playResult[0].imageUrl);

        // 3. R2-HIG-05 (Round 6): Delayed Handler QR firing AFTER the RPC returns is delivered
        // strictly to the originating reqId via `poll_qr(target_req_id)`, never to a sibling request,
        // and `cancel_qr(target_req_id)` discards any delayed QR cleanly!
        final java.util.concurrent.CountDownLatch delayedFired = new java.util.concurrent.CountDownLatch(1);
        HostRuntimeState.beginRequestQrScope("req-delayed-ep5");
        try {
            handler.postDelayed(() -> {
                HostRuntimeState.captureQrUrl("延迟扫码", "RPC 返回后弹码", "https://qr.test/delayed-ep5");
                delayedFired.countDown();
            }, 40L);
            // RPC returns BEFORE delayed runnable fires!
            assertNull(HostRuntimeState.consumeQrForRequest("req-delayed-ep5"));
        } finally {
            HostRuntimeState.endRequestQrScope("req-delayed-ep5");
        }
        assertTrue(delayedFired.await(3, java.util.concurrent.TimeUnit.SECONDS));
        // Unrelated sibling request MUST NOT receive req-delayed-ep5's delayed QR
        HostRuntimeState.beginRequestQrScope("req-sibling");
        try {
            assertNull(HostRuntimeState.consumeQrForRequest("req-sibling"));
        } finally {
            HostRuntimeState.cancelRequestQrScope("req-sibling");
        }
        // Polling via DragonflyJavaHostBridge `poll_qr` for `req-delayed-ep5` retrieves the exact QR!
        String pollResp = DragonflyJavaHostBridge.handleJson(
                "{\"id\":\"p1\",\"cmd\":\"poll_qr\",\"target_req_id\":\"req-delayed-ep5\"}");
        org.json.JSONObject pollObj = new org.json.JSONObject(pollResp);
        assertTrue(pollObj.optBoolean("ok", false));
        assertEquals("https://qr.test/delayed-ep5",
                pollObj.getJSONObject("data").getJSONObject("qr").getString("image_url"));
        // Subsequent cancel discards any further late emissions from cancelled requests
        final java.util.concurrent.CountDownLatch cancelledFired = new java.util.concurrent.CountDownLatch(1);
        HostRuntimeState.beginRequestQrScope("req-cancelled");
        try {
            handler.postDelayed(() -> {
                HostRuntimeState.captureQrUrl("已取消", "不应残留", "https://qr.test/should-drop");
                cancelledFired.countDown();
            }, 40L);
        } finally {
            HostRuntimeState.endRequestQrScope("req-cancelled");
        }
        DragonflyJavaHostBridge.handleJson(
                "{\"id\":\"c1\",\"cmd\":\"cancel_qr\",\"target_req_id\":\"req-cancelled\"}");
        assertTrue(cancelledFired.await(3, java.util.concurrent.TimeUnit.SECONDS));
        assertNull("Cancelled request must discard late QR emissions",
                HostRuntimeState.consumeQrForRequest("req-cancelled"));

        HostRuntimeState.cancelRequestQrScope("req-delayed-ep5");
        HostRuntimeState.clearPendingQr();
    }
}
