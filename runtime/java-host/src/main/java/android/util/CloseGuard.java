package android.util;

public final class CloseGuard {
    private static final CloseGuard NOOP = new CloseGuard();
    public static CloseGuard get() { return NOOP; }
    public void open(String closer) {}
    public void close() {}
    public void warnIfOpen() {}
}
