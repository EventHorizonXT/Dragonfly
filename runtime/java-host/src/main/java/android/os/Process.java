package android.os;

public class Process {
    public static int myPid() {
        return (int) ProcessHandle.current().pid();
    }

    public static int myTid() {
        return (int) Thread.currentThread().getId();
    }

    public static int myUid() {
        return 10000;
    }

    public static void setThreadPriority(int priority) {
    }
}
