package android.content.pm;

public class PackageInfo {
    public String packageName = "dev.dragonfly.app";
    public String versionName = "26.12.24";
    public int versionCode = 2612242;
    public ApplicationInfo applicationInfo = new ApplicationInfo();
    public Signature[] signatures = new Signature[0];

    public long getLongVersionCode() {
        return versionCode;
    }
}
