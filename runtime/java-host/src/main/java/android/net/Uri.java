package android.net;

import java.io.File;
import java.net.URI;
import java.net.URLDecoder;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Android android.net.Uri shim supporting parse, encode, decode, query parameters, and Builder. */
public class Uri {
    public static final Uri EMPTY = new Uri("");
    private final String raw;
    private final URI parsed;

    private Uri(String raw) {
        this.raw = raw != null ? raw : "";
        URI u = null;
        try {
            u = URI.create(this.raw);
        } catch (Throwable ignored) {
            try {
                u = URI.create(this.raw.replace(" ", "%20"));
            } catch (Throwable ignored2) {
            }
        }
        this.parsed = u;
    }

    public static Uri parse(String uriString) {
        return new Uri(uriString);
    }

    public static Uri fromFile(File file) {
        return new Uri(file != null ? file.toURI().toString() : "");
    }

    public static String encode(String s) {
        return encode(s, null);
    }

    public static String encode(String s, String allow) {
        if (s == null) return null;
        StringBuilder out = new StringBuilder(s.length() + 16);
        byte[] bytes = s.getBytes(StandardCharsets.UTF_8);
        for (byte b : bytes) {
            int c = b & 0xFF;
            boolean safe = (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
                    || c == '_' || c == '-' || c == '!' || c == '.' || c == '~' || c == '\''
                    || c == '(' || c == ')' || c == '*'
                    || (allow != null && c < 128 && allow.indexOf((char) c) >= 0);
            if (safe) {
                out.append((char) c);
            } else {
                out.append('%');
                out.append(Character.toUpperCase(Character.forDigit((c >> 4) & 0xF, 16)));
                out.append(Character.toUpperCase(Character.forDigit(c & 0xF, 16)));
            }
        }
        return out.toString();
    }

    public static String decode(String s) {
        if (s == null) return null;
        try {
            return URLDecoder.decode(s.replace("+", "%2B"), StandardCharsets.UTF_8);
        } catch (Throwable ignored) {
            return s;
        }
    }

    public String getScheme() {
        if (parsed != null && parsed.getScheme() != null) return parsed.getScheme();
        int idx = raw.indexOf("://");
        return idx > 0 ? raw.substring(0, idx) : null;
    }

    public String getHost() {
        return parsed != null ? parsed.getHost() : null;
    }

    public int getPort() {
        return parsed != null ? parsed.getPort() : -1;
    }

    public String getAuthority() {
        return parsed != null ? parsed.getRawAuthority() : null;
    }

    public String getPath() {
        return parsed != null ? parsed.getPath() : null;
    }

    public String getEncodedPath() {
        return parsed != null ? parsed.getRawPath() : null;
    }

    public String getQuery() {
        return parsed != null ? parsed.getQuery() : null;
    }

    public String getEncodedQuery() {
        if (parsed != null && parsed.getRawQuery() != null) return parsed.getRawQuery();
        int q = raw.indexOf('?');
        if (q >= 0) {
            int hash = raw.indexOf('#', q);
            return hash >= 0 ? raw.substring(q + 1, hash) : raw.substring(q + 1);
        }
        // TVBox proxy://do=quark&id=42 convention (query immediately after proxy://)
        if (raw.regionMatches(true, 0, "proxy://", 0, 8)) {
            String rest = raw.substring(8);
            int hash = rest.indexOf('#');
            return hash >= 0 ? rest.substring(0, hash) : rest;
        }
        return null;
    }

    public String getFragment() {
        return parsed != null ? parsed.getFragment() : null;
    }

    public String getLastPathSegment() {
        String p = getPath();
        if (p == null || p.isEmpty()) return null;
        while (p.endsWith("/") && p.length() > 1) p = p.substring(0, p.length() - 1);
        int idx = p.lastIndexOf('/');
        return idx >= 0 ? p.substring(idx + 1) : p;
    }

    public List<String> getPathSegments() {
        String p = getPath();
        if (p == null || p.isEmpty()) return Collections.emptyList();
        List<String> segs = new ArrayList<>();
        for (String s : p.split("/")) {
            if (!s.isEmpty()) segs.add(s);
        }
        return segs;
    }

    private Map<String, List<String>> parseQueryMap() {
        Map<String, List<String>> m = new LinkedHashMap<>();
        String q = getEncodedQuery();
        if (q == null || q.isEmpty()) return m;
        for (String pair : q.split("&")) {
            if (pair.isEmpty()) continue;
            int eq = pair.indexOf('=');
            String k = eq >= 0 ? decode(pair.substring(0, eq)) : decode(pair);
            String v = eq >= 0 ? decode(pair.substring(eq + 1)) : "";
            m.computeIfAbsent(k, x -> new ArrayList<>()).add(v);
        }
        return m;
    }

    public String getQueryParameter(String key) {
        List<String> vals = parseQueryMap().get(key);
        return (vals != null && !vals.isEmpty()) ? vals.get(0) : null;
    }

    public List<String> getQueryParameters(String key) {
        return parseQueryMap().getOrDefault(key, Collections.emptyList());
    }

    public Set<String> getQueryParameterNames() {
        return parseQueryMap().keySet();
    }

    public Builder buildUpon() {
        return new Builder(this);
    }

    @Override
    public String toString() {
        return raw;
    }

    @Override
    public boolean equals(Object o) {
        return (o instanceof Uri u) && raw.equals(u.raw);
    }

    @Override
    public int hashCode() {
        return raw.hashCode();
    }

    public static class Builder {
        private String scheme;
        private String authority;
        private String path = "";
        private final List<String> queryPairs = new ArrayList<>();
        private String fragment;

        public Builder() {}

        Builder(Uri src) {
            this.scheme = src.getScheme();
            this.authority = src.getAuthority();
            this.path = src.getEncodedPath() != null ? src.getEncodedPath() : "";
            String eq = src.getEncodedQuery();
            if (eq != null && !eq.isEmpty()) {
                for (String p : eq.split("&")) {
                    if (!p.isEmpty()) queryPairs.add(p);
                }
            }
            this.fragment = src.getFragment();
        }

        public Builder scheme(String s) { this.scheme = s; return this; }
        public Builder authority(String a) { this.authority = a; return this; }
        public Builder encodedAuthority(String a) { this.authority = a; return this; }
        public Builder path(String p) { this.path = p != null ? p : ""; return this; }
        public Builder encodedPath(String p) { this.path = p != null ? p : ""; return this; }
        public Builder appendPath(String seg) {
            if (seg != null) {
                if (!path.endsWith("/")) path += "/";
                path += encode(seg);
            }
            return this;
        }
        public Builder appendQueryParameter(String k, String v) {
            queryPairs.add(URLEncoder.encode(k != null ? k : "", StandardCharsets.UTF_8)
                    + "=" + URLEncoder.encode(v != null ? v : "", StandardCharsets.UTF_8));
            return this;
        }
        public Builder clearQuery() { queryPairs.clear(); return this; }
        public Builder fragment(String f) { this.fragment = f; return this; }

        public Uri build() {
            StringBuilder sb = new StringBuilder();
            if (scheme != null) sb.append(scheme).append(':');
            if (authority != null) sb.append("//").append(authority);
            if (path != null) sb.append(path);
            if (!queryPairs.isEmpty()) sb.append('?').append(String.join("&", queryPairs));
            if (fragment != null) sb.append('#').append(fragment);
            return new Uri(sb.toString());
        }
    }
}
