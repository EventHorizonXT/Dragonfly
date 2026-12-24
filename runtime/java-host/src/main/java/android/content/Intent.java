package android.content;

import android.net.Uri;
import android.os.Bundle;

import java.io.Serializable;
import java.util.HashMap;
import java.util.Map;

public class Intent {
    public static final String ACTION_VIEW = "android.intent.action.VIEW";
    public static final String ACTION_MAIN = "android.intent.action.MAIN";
    public static final int FLAG_ACTIVITY_NEW_TASK = 0x10000000;

    private String action;
    private Uri data;
    private String type;
    private int flags;
    private final Map<String, Object> extras = new HashMap<>();

    public Intent() {}
    public Intent(String action) { this.action = action; }
    public Intent(String action, Uri uri) { this.action = action; this.data = uri; }
    public Intent(Context pkgCtx, Class<?> cls) {}

    public String getAction() { return action; }
    public Intent setAction(String action) { this.action = action; return this; }
    public Uri getData() { return data; }
    public Intent setData(Uri data) { this.data = data; return this; }
    public Intent setDataAndType(Uri data, String type) { this.data = data; this.type = type; return this; }
    public String getType() { return type; }
    public Intent addFlags(int flags) { this.flags |= flags; return this; }
    public Intent setFlags(int flags) { this.flags = flags; return this; }
    public int getFlags() { return flags; }
    public Intent putExtra(String name, String value) { extras.put(name, value); return this; }
    public Intent putExtra(String name, int value) { extras.put(name, value); return this; }
    public Intent putExtra(String name, long value) { extras.put(name, value); return this; }
    public Intent putExtra(String name, boolean value) { extras.put(name, value); return this; }
    public Intent putExtra(String name, Serializable value) { extras.put(name, value); return this; }
    public Intent putExtras(Bundle b) { return this; }
    public String getStringExtra(String name) { Object v = extras.get(name); return v instanceof String ? (String) v : null; }
    public int getIntExtra(String name, int def) { Object v = extras.get(name); return v instanceof Number ? ((Number) v).intValue() : def; }
    public long getLongExtra(String name, long def) { Object v = extras.get(name); return v instanceof Number ? ((Number) v).longValue() : def; }
    public boolean getBooleanExtra(String name, boolean def) { Object v = extras.get(name); return v instanceof Boolean ? (Boolean) v : def; }
}
