package android.webkit;

import android.content.Context;
import android.view.ViewGroup;
import java.util.Map;

public class WebView extends ViewGroup {
    private final WebSettings settings = new WebSettings();
    private WebViewClient client = new WebViewClient();
    private String url = "";

    public WebView(Context context) { super(context); }
    public WebSettings getSettings() { return settings; }
    public void setWebViewClient(WebViewClient client) { this.client = client != null ? client : new WebViewClient(); }
    public void loadUrl(String url) { this.url = url != null ? url : ""; }
    public void loadUrl(String url, Map<String, String> additionalHttpHeaders) { loadUrl(url); }
    public void loadData(String data, String mimeType, String encoding) {}
    public void loadDataWithBaseURL(String baseUrl, String data, String mimeType, String encoding, String historyUrl) {}
    public void evaluateJavascript(String script, ValueCallback<String> resultCallback) {
        if (resultCallback != null) resultCallback.onReceiveValue("null");
    }
    public void addJavascriptInterface(Object object, String name) {}
    public void stopLoading() {}
    public void clearCache(boolean includeDiskFiles) {}
    public void destroy() {}
    public String getUrl() { return url; }
}
