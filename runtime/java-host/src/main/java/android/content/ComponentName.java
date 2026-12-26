package android.content;

public class ComponentName {
    private final String pkg;
    private final String cls;

    public ComponentName(String pkg, String cls) {
        this.pkg = pkg;
        this.cls = cls;
    }

    public String getPackageName() { return pkg != null ? pkg : ""; }
    public String getClassName() { return cls != null ? cls : ""; }

    public String getShortClassName() {
        String c = getClassName();
        String p = getPackageName();
        if (!p.isEmpty() && c.startsWith(p) && c.length() > p.length() && c.charAt(p.length()) == '.') {
            return c.substring(p.length());
        }
        return c;
    }

    public String flattenToString() {
        return getPackageName() + "/" + getClassName();
    }

    public String flattenToShortString() {
        return getPackageName() + "/" + getShortClassName();
    }

    @Override
    public String toString() {
        return "ComponentInfo{" + flattenToString() + "}";
    }
}
