package android.content.pm;

public class PackageManager {
    public static final int PERMISSION_GRANTED = 0;
    public static final int PERMISSION_DENIED = -1;
    public static final int GET_SIGNATURES = 64;
    public static final int GET_META_DATA = 128;

    public static class NameNotFoundException extends Exception {
        public NameNotFoundException(String name) { super(name); }
    }

    private final ApplicationInfo appInfo;

    public PackageManager(ApplicationInfo appInfo) {
        this.appInfo = appInfo;
    }

    public PackageInfo getPackageInfo(String packageName, int flags) throws NameNotFoundException {
        PackageInfo info = new PackageInfo();
        info.packageName = packageName != null ? packageName : appInfo.packageName;
        info.applicationInfo = appInfo;
        return info;
    }

    public ApplicationInfo getApplicationInfo(String packageName, int flags) throws NameNotFoundException {
        return appInfo;
    }
}
