package android.os;

public class SystemClock {
    private static final long START_NS = System.nanoTime();

    public static long elapsedRealtime() {
        return (System.nanoTime() - START_NS) / 1_000_000L;
    }

    public static long uptimeMillis() {
        return elapsedRealtime();
    }

    public static void sleep(long ms) {
        if (ms <= 0) return;
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }
}
