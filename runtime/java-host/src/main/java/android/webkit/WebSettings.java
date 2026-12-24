package android.webkit;

public class WebSettings {
    public static final int MIXED_CONTENT_ALWAYS_ALLOW = 0;
    private String userAgent = "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36";

    public void setJavaScriptEnabled(boolean flag) {}
    public void setDomStorageEnabled(boolean flag) {}
    public void setDatabaseEnabled(boolean flag) {}
    public void setMixedContentMode(int mode) {}
    public void setUseWideViewPort(boolean use) {}
    public void setLoadWithOverviewMode(boolean overview) {}
    public void setMediaPlaybackRequiresUserGesture(boolean require) {}
    public void setCacheMode(int mode) {}
    public void setUserAgentString(String ua) { if (ua != null) this.userAgent = ua; }
    public String getUserAgentString() { return userAgent; }
    public static String getDefaultUserAgent(android.content.Context context) {
        return "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/126.0.0.0 Mobile Safari/537.36";
    }
}
