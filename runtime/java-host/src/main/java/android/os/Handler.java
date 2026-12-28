package android.os;

import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

import dev.dragonfly.javahost.HostRuntimeState;

public class Handler {
    private static final ScheduledExecutorService EXEC = Executors.newScheduledThreadPool(2, r -> {
        Thread t = new Thread(r, "dragonfly-handler");
        t.setDaemon(true);
        return t;
    });

    private final Looper looper;

    public Handler() {
        this(Looper.getMainLooper());
    }

    public Handler(Looper looper) {
        this.looper = looper != null ? looper : Looper.getMainLooper();
    }

    public Looper getLooper() {
        return looper;
    }

    private static Runnable wrapWithRequestScope(Runnable r) {
        // R2-HIG-05: Capture submitting request ID explicitly so pooled Handler threads NEVER
        // inherit an older request's ThreadLocal or leak QR attribution across concurrent requests!
        final String capturedReqId = HostRuntimeState.currentRequestId();
        return () -> {
            String prev = HostRuntimeState.bindRequestId(capturedReqId);
            try {
                r.run();
            } catch (Throwable ignored) {
            } finally {
                HostRuntimeState.restoreRequestId(prev);
            }
        };
    }

    public boolean post(Runnable r) {
        if (r == null) return false;
        EXEC.execute(wrapWithRequestScope(r));
        return true;
    }

    public boolean postDelayed(Runnable r, long delayMillis) {
        if (r == null) return false;
        EXEC.schedule(wrapWithRequestScope(r), Math.max(0L, delayMillis), TimeUnit.MILLISECONDS);
        return true;
    }

    public void removeCallbacks(Runnable r) {
    }

    public void removeCallbacksAndMessages(Object token) {
    }

    public void handleMessage(Message msg) {
    }

    public boolean sendEmptyMessage(int what) {
        Message m = new Message();
        m.what = what;
        return post(() -> handleMessage(m));
    }

    public boolean sendMessage(Message msg) {
        return post(() -> handleMessage(msg));
    }
}
