package android.os;

import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;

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

    public boolean post(Runnable r) {
        if (r == null) return false;
        EXEC.execute(() -> {
            try {
                r.run();
            } catch (Throwable ignored) {
            }
        });
        return true;
    }

    public boolean postDelayed(Runnable r, long delayMillis) {
        if (r == null) return false;
        EXEC.schedule(() -> {
            try {
                r.run();
            } catch (Throwable ignored) {
            }
        }, Math.max(0L, delayMillis), TimeUnit.MILLISECONDS);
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
