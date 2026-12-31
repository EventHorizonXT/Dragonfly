package dev.dragonfly.tv.legacy;

import android.app.Activity;

import org.json.JSONArray;
import org.json.JSONObject;
import java.util.Collections;

/** Detail and in-player selection must resolve the same provider and subtitle schema. */
final class LegacyPlayResolver {
    static final String SITE = "jar_site";
    static final String REPO_JAR = "repo_jar";

    interface Result {
        void accept(JSONObject stream, String error);
    }

    static void resolve(Activity host, String siteKey, String flag, String url,
                        String siteJson, String repoJar, Result callback) {
        if (siteJson == null) {
            resolveRust(siteKey, flag, url, callback);
            return;
        }
        new Thread(new Runnable() {
            @Override public void run() {
                try {
                    JSONObject site = new JSONObject(siteJson);
                    com.github.catvod.crawler.Spider spider = LegacyJarLoader.get().getSpider(
                            host.getApplicationContext(), siteKey, site.optString("api", ""),
                            site.isNull("ext") ? "" : site.optString("ext"),
                            site.isNull("jar") ? "" : site.optString("jar"), repoJar);
                    JSONObject data = new JSONObject(spider.playerContent(flag, url, Collections.<String>emptyList()));
                    if (!data.isNull("url") && !data.optString("url").trim().isEmpty()) {
                        host.runOnUiThread(new Runnable() { @Override public void run() { callback.accept(data, null); } });
                        return;
                    }
                } catch (Exception ignored) { /* Fall back to the shared resolver. */ }
                catch (LinkageError ignored) { /* Optional JAR may target a newer platform. */ }
                resolveRust(siteKey, flag, url, callback);
            }
        }, "legacy-jar-play").start();
    }

    private static void resolveRust(String siteKey, String flag, String url, Result callback) {
        CoreBridge.resolvePlay(siteKey, flag, url, new CoreBridge.JsonCallback() {
            @Override public void onResult(boolean ok, JSONObject env, String error) {
                JSONObject data = ok && env != null ? env.optJSONObject("data") : null;
                callback.accept(data == null || data.isNull("url") || data.optString("url").trim().isEmpty()
                        ? null : data, error);
            }
        });
    }

    static String headers(JSONObject data) {
        return data.isNull("headers") ? data.optString("header", "{}") : data.optString("headers", "{}");
    }

    static JSONArray subtitles(JSONObject data) {
        JSONArray tracks = data.optJSONArray("subtitles");
        if (tracks == null || tracks.length() == 0) tracks = data.optJSONArray("subs");
        JSONArray result = new JSONArray();
        for (int i = 0; tracks != null && i < tracks.length(); i++) {
            JSONObject track = tracks.optJSONObject(i);
            String url = (track == null ? tracks.optString(i) : track.optString("url", "")).trim();
            if (!url.startsWith("https://") && !url.startsWith("http://")) continue;
            String name = track == null ? "" : track.optString("name", track.optString("label", track.optString("lang", "")));
            try {
                result.put(new JSONObject().put("url", url).put("name", name.isEmpty() ? "字幕 " + (i + 1) : name));
            } catch (org.json.JSONException ignored) {}
        }
        return result;
    }
}
