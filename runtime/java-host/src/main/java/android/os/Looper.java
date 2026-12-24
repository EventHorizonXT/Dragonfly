package android.os;

public class Looper {
    private static final Looper MAIN = new Looper(Thread.currentThread());
    private final Thread thread;

    private Looper(Thread thread) {
        this.thread = thread;
    }

    public static Looper getMainLooper() {
        return MAIN;
    }

    public static Looper myLooper() {
        return MAIN;
    }

    public static void prepare() {
    }

    public static void loop() {
    }

    public Thread getThread() {
        return thread;
    }
}
