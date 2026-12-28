package dev.dragonfly.javahost;

import com.github.catvod.crawler.Spider;

import org.json.JSONArray;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Unified static JSON-RPC entrypoint shared IDENTICALLY by:
 * 1. Desktop (macOS / Windows / Linux) NDJSON subprocess (`DragonflyJavaHostMain`)
 * 2. iOS / iPadOS in-process JNI on statically-linked OpenJDK Mobile Zero VM!
 *
 * Every request is a JSON object `{ "id": "...", "cmd": "...", ... }`, returning
 * `{ "id": "...", "ok": true/false, "data": ..., "proxy_port": 9978, "qr": {...}, "error": "..." }`.
 */
public final class DragonflyJavaHostBridge {
    private static final int MAX_ARCHIVES = Boolean.getBoolean("dragonfly.ios.static") ? 2 : 8;

    private static final Map<String, SpiderArchiveRuntime> ARCHIVES = new LinkedHashMap<>(8, 0.75f, true) {
        @Override
        protected boolean removeEldestEntry(Map.Entry<String, SpiderArchiveRuntime> eldest) {
            if (size() > MAX_ARCHIVES) {
                eldest.getValue().close();
                return true;
            }
            return false;
        }
    };

    private static volatile SpiderArchiveRuntime activeArchive;

    static {
        LocalProxyHost.setActiveDispatcher(DragonflyJavaHostBridge::dispatchProxyAcrossOpenArchives);
    }

    private DragonflyJavaHostBridge() {}

    public static String handleJson(String reqJson) {
        String reqId = "";
        try {
            JSONObject req = new JSONObject(reqJson);
            reqId = req.optString("id", "");
            String cmd = req.optString("cmd", "").trim();

            switch (cmd) {
                case "ping" -> {
                    int port = LocalProxyHost.ensureStarted();
                    JSONObject data = new JSONObject();
                    data.put("status", "ready");
                    data.put("proxy_port", port);
                    data.put("proxy_base", LocalProxyHost.getBaseUrl());
                    data.put("java_version", System.getProperty("java.version", ""));
                    data.put("vm_name", System.getProperty("java.vm.name", ""));
                    return ok(reqId, data);
                }
                case "configure" -> {
                    HostRuntimeState.configure(
                            req.optString("cache_dir", ""),
                            req.optString("data_dir", ""),
                            req.optJSONObject("cloud"));
                    int port = LocalProxyHost.ensureStarted();
                    JSONObject data = new JSONObject();
                    data.put("proxy_port", port);
                    data.put("proxy_base", LocalProxyHost.getBaseUrl());
                    return ok(reqId, data);
                }
                case "poll_qr" -> {
                    JSONObject data = new JSONObject();
                    String targetReqId = req.optString("target_req_id", "").trim();
                    if (!targetReqId.isEmpty()) {
                        // R2-HIG-05: Scoped delayed-QR polling strictly attributed to `target_req_id`
                        appendQrPrompt(data, HostRuntimeState.consumeQrForRequest(targetReqId));
                    } else {
                        appendQr(data);
                    }
                    data.put("toast", HostRuntimeState.getLastToast());
                    return ok(reqId, data);
                }
                case "cancel_qr" -> {
                    String targetReqId = req.optString("target_req_id", "").trim();
                    if (!targetReqId.isEmpty()) {
                        HostRuntimeState.cancelRequestQrScope(targetReqId);
                    }
                    return ok(reqId, new JSONObject());
                }
                case "clear_qr" -> {
                    HostRuntimeState.clearPendingQr();
                    return ok(reqId, new JSONObject());
                }
                case "home", "category", "detail", "search", "player" -> {
                    return executeSpiderCall(reqId, cmd, req);
                }
                case "shutdown" -> {
                    releaseAll();
                    return ok(reqId, new JSONObject().put("shutdown", true));
                }
                default -> {
                    return err(reqId, "Unknown command: " + cmd);
                }
            }
        } catch (Throwable t) {
            String msg = t.getMessage();
            Throwable cause = t.getCause();
            if ((msg == null || msg.isEmpty()) && cause != null) {
                msg = cause.getClass().getSimpleName() + ": " + cause.getMessage();
            }
            return err(reqId, t.getClass().getSimpleName() + ": " + (msg != null ? msg : "unknown error"));
        }
    }

    private static String executeSpiderCall(String reqId, String cmd, JSONObject req) throws Exception {
        String jarUrl = req.optString("jar_url", "").trim();
        String siteKey = req.optString("site_key", "").trim();
        String api = req.optString("api", "").trim();
        String ext = req.optString("ext", "");

        if (jarUrl.isEmpty()) {
            return err(reqId, "Missing jar_url for spider " + api);
        }

        SpiderArchiveRuntime archive = acquireArchive(jarUrl);
        activeArchive = archive;
        String scopeId = (reqId != null && !reqId.isEmpty())
                ? reqId
                : ("req-" + java.util.UUID.randomUUID());
        HostRuntimeState.beginRequestQrScope(scopeId);
        try {
            Spider spider = archive.getOrCreateSpider(siteKey, api, ext);
            String rawResult;
            switch (cmd) {
                case "home" -> rawResult = archive.callHome(spider, req.optBoolean("filter", true));
                case "category" -> {
                    String tid = req.optString("tid", "");
                    String pg = req.optString("pg", "1");
                    boolean filter = req.optBoolean("filter", true);
                    HashMap<String, String> filters = jsonToStringMap(req.optJSONObject("filters"));
                    rawResult = archive.callCategory(spider, tid, pg, filter, filters);
                }
                case "detail" -> {
                    List<String> ids = new ArrayList<>();
                    JSONArray arr = req.optJSONArray("ids");
                    if (arr != null) {
                        for (int i = 0; i < arr.length(); i++) ids.add(arr.optString(i, ""));
                    } else if (req.has("vod_id")) {
                        ids.add(req.optString("vod_id", ""));
                    }
                    rawResult = archive.callDetail(spider, ids);
                }
                case "search" -> {
                    String keyword = req.optString("keyword", "");
                    boolean quick = req.optBoolean("quick", false);
                    String pg = req.optString("pg", "1");
                    rawResult = archive.callSearch(spider, keyword, quick, pg);
                }
                case "player" -> {
                    String flag = req.optString("flag", "");
                    String playId = req.optString("play_id", "");
                    List<String> vipFlags = new ArrayList<>();
                    JSONArray vf = req.optJSONArray("vip_flags");
                    if (vf != null) {
                        for (int i = 0; i < vf.length(); i++) vipFlags.add(vf.optString(i, ""));
                    }
                    rawResult = archive.callPlayer(spider, flag, playId, vipFlags);
                }
                default -> rawResult = "{}";
            }

            JSONObject data = new JSONObject();
            data.put("raw", rawResult != null ? rawResult : "");
            data.put("proxy_port", LocalProxyHost.getPort());
            data.put("proxy_base", LocalProxyHost.getBaseUrl());
            data.put("scope_req_id", scopeId);
            // R2-HIG-05: Attach ONLY a QR explicitly attributed to THIS request scope (never global fallback!)
            HostRuntimeState.QrPrompt inlineQr = HostRuntimeState.consumeQrForRequest(scopeId);
            appendQrPrompt(data, inlineQr);
            if (inlineQr != null) {
                HostRuntimeState.cancelRequestQrScope(scopeId);
            }
            return ok(reqId, data);
        } finally {
            HostRuntimeState.endRequestQrScope(scopeId);
            archive.release();
        }
    }

    private static SpiderArchiveRuntime acquireArchive(String jarSpec) throws Exception {
        JarSpecDownloader.DownloadedJar downloaded = JarSpecDownloader.resolve(jarSpec);
        synchronized (ARCHIVES) {
            SpiderArchiveRuntime existing = ARCHIVES.get(downloaded.sha256);
            if (existing != null && existing.retain()) {
                return existing;
            }
            SpiderArchiveRuntime created = new SpiderArchiveRuntime(downloaded.file, downloaded.sha256);
            created.retain();
            ARCHIVES.put(downloaded.sha256, created);
            return created;
        }
    }

    private static Object[] dispatchProxyAcrossOpenArchives(Map<String, String> params) throws Exception {
        List<SpiderArchiveRuntime> candidates = new ArrayList<>();
        SpiderArchiveRuntime active = activeArchive;
        synchronized (ARCHIVES) {
            if (active != null && active.retain()) {
                candidates.add(active);
            }
            for (SpiderArchiveRuntime rt : ARCHIVES.values()) {
                if (rt != active && rt.retain()) {
                    candidates.add(rt);
                }
            }
        }
        try {
            for (SpiderArchiveRuntime rt : candidates) {
                Object[] res = rt.invokeProxy(params);
                if (res != null) {
                    return res;
                }
            }
            return null;
        } finally {
            for (SpiderArchiveRuntime rt : candidates) {
                rt.release();
            }
        }
    }

    public static void releaseAll() {
        synchronized (ARCHIVES) {
            for (SpiderArchiveRuntime rt : ARCHIVES.values()) {
                rt.close();
            }
            ARCHIVES.clear();
            activeArchive = null;
        }
    }

    private static void appendQr(JSONObject data) {
        appendQrPrompt(data, HostRuntimeState.getPendingQr());
    }

    private static void appendQrPrompt(JSONObject data, HostRuntimeState.QrPrompt qr) {
        if (qr != null) {
            try {
                JSONObject q = new JSONObject();
                q.put("id", qr.id);
                q.put("title", qr.title);
                q.put("message", qr.message);
                q.put("data_uri", qr.dataUri);
                q.put("image_url", qr.imageUrl);
                data.put("qr", q);
            } catch (Throwable ignored) {
            }
        }
    }

    private static HashMap<String, String> jsonToStringMap(JSONObject obj) {
        HashMap<String, String> map = new HashMap<>();
        if (obj == null) return map;
        Iterator<String> it = obj.keys();
        while (it.hasNext()) {
            String k = it.next();
            if (!obj.isNull(k)) {
                map.put(k, obj.optString(k, ""));
            }
        }
        return map;
    }

    private static String ok(String id, JSONObject data) {
        try {
            JSONObject resp = new JSONObject();
            resp.put("id", id);
            resp.put("ok", true);
            resp.put("data", data);
            return resp.toString();
        } catch (Throwable t) {
            return "{\"id\":\"\",\"ok\":false,\"error\":\"json_encode\"}";
        }
    }

    private static String err(String id, String message) {
        try {
            JSONObject resp = new JSONObject();
            resp.put("id", id);
            resp.put("ok", false);
            resp.put("error", message != null ? message : "unknown error");
            return resp.toString();
        } catch (Throwable t) {
            return "{\"id\":\"\",\"ok\":false,\"error\":\"json_encode\"}";
        }
    }
}
