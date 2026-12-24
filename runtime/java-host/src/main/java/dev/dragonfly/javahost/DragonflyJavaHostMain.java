package dev.dragonfly.javahost;

import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Desktop NDJSON stdin/stdout server wrapper around `DragonflyJavaHostBridge`.
 * Isolates both `System.out` and `System.in` so neither noisy spider logs nor unidbg's
 * fallback debugger can corrupt or block the NDJSON RPC pipe!
 */
public final class DragonflyJavaHostMain {
    private static final Object WRITE_LOCK = new Object();

    public static void main(String[] args) throws Exception {
        InputStream rpcIn = System.in;
        PrintStream rpcOut = new PrintStream(System.out, true, StandardCharsets.UTF_8);
        System.setIn(new ByteArrayInputStream(new byte[0]));
        System.setOut(System.err);

        int proxyPort = LocalProxyHost.ensureStarted();
        System.err.println("[DragonflyJavaHost] Ready (proxy=127.0.0.1:" + proxyPort + ")");

        ExecutorService pool = Executors.newFixedThreadPool(6, r -> {
            Thread t = new Thread(r, "dragonfly-spider-worker");
            t.setDaemon(true);
            return t;
        });

        BufferedReader reader = new BufferedReader(new InputStreamReader(rpcIn, StandardCharsets.UTF_8));
        String line;
        while ((line = reader.readLine()) != null) {
            final String trimmed = line.trim();
            if (trimmed.isEmpty()) continue;
            pool.execute(() -> {
                String resp = DragonflyJavaHostBridge.handleJson(trimmed);
                synchronized (WRITE_LOCK) {
                    rpcOut.println(resp);
                    rpcOut.flush();
                }
            });
        }
        DragonflyJavaHostBridge.releaseAll();
        LocalProxyHost.stop();
        pool.shutdownNow();
        System.exit(0);
    }
}
