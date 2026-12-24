package android.os;

import java.util.HashMap;
import java.util.Map;
import java.util.Set;

public class Bundle {
    private final Map<String, Object> map = new HashMap<>();

    public void putString(String key, String value) { map.put(key, value); }
    public void putInt(String key, int value) { map.put(key, value); }
    public void putLong(String key, long value) { map.put(key, value); }
    public void putBoolean(String key, boolean value) { map.put(key, value); }
    public String getString(String key) { Object v = map.get(key); return v instanceof String ? (String) v : null; }
    public String getString(String key, String def) { String s = getString(key); return s != null ? s : def; }
    public int getInt(String key, int def) { Object v = map.get(key); return v instanceof Number ? ((Number) v).intValue() : def; }
    public long getLong(String key, long def) { Object v = map.get(key); return v instanceof Number ? ((Number) v).longValue() : def; }
    public boolean getBoolean(String key, boolean def) { Object v = map.get(key); return v instanceof Boolean ? (Boolean) v : def; }
    public boolean containsKey(String key) { return map.containsKey(key); }
    public Set<String> keySet() { return map.keySet(); }
}
