package dev.dragonfly.android.core;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.Serializable;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Strongly typed domain models shared across Android UI, JarLoader, HybridSpiderService,
 * and Media3 ExoPlayer.
 */
public final class Models {
    private Models() {
    }

    public static final class RepoRecordItem implements Serializable {
        public String id = "";
        public String name = "";
        public String url = "";
        public boolean isActive;
        public long updatedAt;

        public static RepoRecordItem fromJson(JSONObject obj) {
            RepoRecordItem r = new RepoRecordItem();
            if (obj == null) return r;
            r.id = obj.optString("id", "");
            r.name = obj.optString("name", "未命名配置");
            r.url = obj.optString("url", "");
            r.isActive = obj.optBoolean("is_active", false);
            r.updatedAt = obj.optLong("updated_at", 0L);
            return r;
        }
    }

    public static final class SiteItem implements Serializable {
        public String key = "";
        public String name = "";
        public int siteType;
        public String api = "";
        public String ext = "";
        public String jar = "";
        public String playUrl = "";
        public boolean searchable = true;
        public boolean quickSearch = false;
        public boolean filterable = true;
        public boolean changeable = true;

        public boolean isJarSpider() {
            return api != null && api.trim().startsWith("csp_");
        }

        public boolean isDouban() {
            String low = (api != null ? api : "").toLowerCase();
            return low.contains("douban") || low.contains("doudou");
        }

        public String protocolBadge() {
            if (isDouban()) return "豆瓣";
            if (isJarSpider()) return "JAR";
            if (siteType == 0) return "XML";
            if (siteType == 1) return "CMS";
            if (siteType == 3) return "JS";
            if (siteType == 4) return "T4";
            return "源";
        }

        public static SiteItem fromJson(JSONObject obj) {
            SiteItem s = new SiteItem();
            if (obj == null) return s;
            s.key = obj.optString("key", "");
            s.name = obj.optString("name", s.key);
            Object st = obj.opt("site_type");
            if (st instanceof String) {
                switch ((String) st) {
                    case "Xml": s.siteType = 0; break;
                    case "Json": s.siteType = 1; break;
                    case "Js": s.siteType = 3; break;
                    case "WebDav": s.siteType = 4; break;
                    case "NetDisk": s.siteType = 5; break;
                    default: s.siteType = 3; break;
                }
            } else if (st instanceof Number) {
                s.siteType = ((Number) st).intValue();
            } else {
                s.siteType = obj.optInt("type", 3);
            }
            s.api = obj.optString("api", "");
            Object extObj = obj.opt("ext");
            if (extObj != null && extObj != JSONObject.NULL) {
                s.ext = extObj.toString();
            }
            s.jar = obj.isNull("jar") ? "" : obj.optString("jar", "");
            s.playUrl = obj.isNull("play_url") ? "" : obj.optString("play_url", "");
            s.searchable = obj.optBoolean("searchable", true);
            s.quickSearch = obj.optBoolean("quick_search", false);
            s.filterable = obj.optBoolean("filterable", true);
            s.changeable = obj.optBoolean("changeable", true);
            return s;
        }
    }

    public static final class LiveSourceItem implements Serializable {
        public String name = "";
        public String url = "";
        public String epg = "";
        public String ua = "";
        public boolean boot;

        public static LiveSourceItem fromJson(JSONObject obj) {
            LiveSourceItem l = new LiveSourceItem();
            if (obj == null) return l;
            l.name = obj.optString("name", "直播源");
            l.url = obj.optString("url", "");
            l.epg = obj.isNull("epg") ? "" : obj.optString("epg", "");
            l.ua = obj.isNull("ua") ? "" : obj.optString("ua", "");
            l.boot = obj.optBoolean("boot", false);
            return l;
        }
    }

    public static final class ParseItem implements Serializable {
        public String name = "";
        public int type;
        public String url = "";

        public static ParseItem fromJson(JSONObject obj) {
            ParseItem p = new ParseItem();
            if (obj == null) return p;
            p.name = obj.optString("name", "解析");
            p.type = obj.optInt("parse_type", obj.optInt("type", 0));
            p.url = obj.optString("url", "");
            return p;
        }
    }

    public static final class ActiveRepo implements Serializable {
        public String id = "";
        public String name = "";
        public String url = "";
        public String spiderJar = "";
        public String wallpaper = "";
        public List<String> flags = new ArrayList<>();
        public List<SiteItem> sites = new ArrayList<>();
        public List<LiveSourceItem> lives = new ArrayList<>();
        public List<ParseItem> parses = new ArrayList<>();

        public SiteItem findSite(String key) {
            if (key == null) return null;
            for (SiteItem s : sites) {
                if (key.equals(s.key)) return s;
            }
            return null;
        }

        public static ActiveRepo fromJson(JSONObject obj) {
            if (obj == null) return null;
            ActiveRepo r = new ActiveRepo();
            r.id = obj.optString("id", "");
            r.name = obj.optString("name", "已激活配置");
            r.url = obj.optString("url", "");
            r.spiderJar = obj.isNull("spider_jar") ? "" : obj.optString("spider_jar", "");
            r.wallpaper = obj.isNull("wallpaper") ? "" : obj.optString("wallpaper", "");
            JSONArray fl = obj.optJSONArray("flags");
            if (fl != null) {
                for (int i = 0; i < fl.length(); i++) {
                    String f = fl.optString(i, "").trim();
                    if (!f.isEmpty()) r.flags.add(f);
                }
            }
            JSONArray sArr = obj.optJSONArray("sites");
            if (sArr != null) {
                for (int i = 0; i < sArr.length(); i++) {
                    SiteItem s = SiteItem.fromJson(sArr.optJSONObject(i));
                    if (!s.key.isEmpty()) r.sites.add(s);
                }
            }
            JSONArray lArr = obj.optJSONArray("lives");
            if (lArr != null) {
                for (int i = 0; i < lArr.length(); i++) {
                    LiveSourceItem l = LiveSourceItem.fromJson(lArr.optJSONObject(i));
                    if (!l.url.isEmpty()) r.lives.add(l);
                }
            }
            JSONArray pArr = obj.optJSONArray("parses");
            if (pArr != null) {
                for (int i = 0; i < pArr.length(); i++) {
                    ParseItem p = ParseItem.fromJson(pArr.optJSONObject(i));
                    if (!p.url.isEmpty()) r.parses.add(p);
                }
            }
            return r;
        }
    }

    public static final class FilterOption implements Serializable {
        public String name = "";
        public String value = "";
    }

    public static final class FilterGroup implements Serializable {
        public String key = "";
        public String name = "";
        public List<FilterOption> values = new ArrayList<>();
    }

    public static final class CategoryItem implements Serializable {
        public String id = "";
        public String name = "";
        public List<FilterGroup> filters = new ArrayList<>();
    }

    public static final class VodItem implements Serializable {
        public String siteKey = "";
        public String siteName = "";
        public String vodId = "";
        public String title = "";
        public String poster = "";
        public String remarks = "";
        public String year = "";
    }

    public static final class HomeResult {
        public List<CategoryItem> categories = new ArrayList<>();
        public List<VodItem> items = new ArrayList<>();
        public Map<String, List<FilterGroup>> filterMap = new HashMap<>();
    }

    public static final class EpisodeItem implements Serializable {
        public String name = "";
        public String url = "";
    }

    public static final class PlayLine implements Serializable {
        public String flag = "";
        public List<EpisodeItem> episodes = new ArrayList<>();
    }

    public static final class VodDetailItem implements Serializable {
        public String siteKey = "";
        public String siteName = "";
        public String vodId = "";
        public String title = "";
        public String poster = "";
        public String remarks = "";
        public String year = "";
        public String area = "";
        public String director = "";
        public String actors = "";
        public String content = "";
        public List<PlayLine> playLines = new ArrayList<>();
    }

    public static final class QualityVariant implements Serializable {
        public String label = "";
        public String url = "";
    }

    public static final class SubtitleItem implements Serializable {
        public String name = "";
        public String url = "";
        public String format = "";
        public String lang = "";
    }

    public static final class PlayResolved implements Serializable {
        public String url = "";
        public HashMap<String, String> headers = new HashMap<>();
        public boolean needSniff;
        public boolean jx;
        public String danmaku = "";
        public List<QualityVariant> variants = new ArrayList<>();
        public List<SubtitleItem> subtitles = new ArrayList<>();
    }

    public static final class LiveChannelItem implements Serializable {
        public String group = "";
        public String name = "";
        public String logo = "";
        public List<String> urls = new ArrayList<>();
        public HashMap<String, String> headers = new HashMap<>();
    }

    public static final class LiveGroupItem implements Serializable {
        public String name = "";
        public List<LiveChannelItem> channels = new ArrayList<>();
    }

    public static final class HistoryItem implements Serializable {
        public String id = "";
        public String siteKey = "";
        public String vodId = "";
        public String title = "";
        public String poster = "";
        public String playFlag = "";
        public int episodeIndex;
        public String episodeName = "";
        public long positionMs;
        public long durationMs;
        public long updatedAt;
    }

    /**
     * Parses a standard TVBox/CatVod Spider `homeContent` JSON payload.
     */
    public static HomeResult parseSpiderHome(String json, SiteItem site) {
        HomeResult out = new HomeResult();
        if (json == null || json.trim().isEmpty()) return out;
        try {
            JSONObject root = new JSONObject(json);
            JSONObject filtersObj = root.optJSONObject("filters");
            if (filtersObj != null) {
                Iterator<String> keys = filtersObj.keys();
                while (keys.hasNext()) {
                    String tid = keys.next();
                    JSONArray fgArr = filtersObj.optJSONArray(tid);
                    if (fgArr != null) {
                        List<FilterGroup> groups = new ArrayList<>();
                        for (int i = 0; i < fgArr.length(); i++) {
                            JSONObject g = fgArr.optJSONObject(i);
                            if (g == null) continue;
                            FilterGroup fg = new FilterGroup();
                            fg.key = g.optString("key", "");
                            fg.name = g.optString("name", fg.key);
                            JSONArray vals = g.optJSONArray("value");
                            if (vals != null) {
                                for (int j = 0; j < vals.length(); j++) {
                                    JSONObject v = vals.optJSONObject(j);
                                    if (v == null) continue;
                                    FilterOption opt = new FilterOption();
                                    opt.name = v.optString("n", v.optString("name", ""));
                                    opt.value = v.optString("v", v.optString("value", ""));
                                    if (!opt.name.isEmpty()) fg.values.add(opt);
                                }
                            }
                            if (!fg.key.isEmpty() && !fg.values.isEmpty()) groups.add(fg);
                        }
                        out.filterMap.put(tid, groups);
                    }
                }
            }

            JSONArray classes = root.optJSONArray("class");
            if (classes == null) classes = root.optJSONArray("categories");
            if (classes != null) {
                for (int i = 0; i < classes.length(); i++) {
                    JSONObject c = classes.optJSONObject(i);
                    if (c == null) continue;
                    CategoryItem cat = new CategoryItem();
                    cat.id = c.optString("type_id", "");
                    cat.name = c.optString("type_name", "");
                    if (!cat.id.isEmpty() && !cat.name.isEmpty()) {
                        List<FilterGroup> fgs = out.filterMap.get(cat.id);
                        if (fgs != null) cat.filters = fgs;
                        out.categories.add(cat);
                    }
                }
            }

            out.items.addAll(parseSpiderVodList(root, site));
        } catch (Throwable ignored) {
        }
        return out;
    }

    public static List<VodItem> parseSpiderVodList(String json, SiteItem site) {
        if (json == null || json.trim().isEmpty()) return Collections.emptyList();
        try {
            return parseSpiderVodList(new JSONObject(json), site);
        } catch (Throwable ignored) {
            return Collections.emptyList();
        }
    }

    public static List<VodItem> parseSpiderVodList(JSONObject root, SiteItem site) {
        List<VodItem> items = new ArrayList<>();
        if (root == null) return items;
        JSONArray arr = root.optJSONArray("list");
        if (arr == null) arr = root.optJSONArray("items");
        if (arr == null) return items;
        for (int i = 0; i < arr.length(); i++) {
            JSONObject v = arr.optJSONObject(i);
            if (v == null) continue;
            VodItem item = new VodItem();
            item.siteKey = site != null ? site.key : v.optString("site_key", "");
            item.siteName = site != null ? site.name : v.optString("site_name", item.siteKey);
            item.vodId = v.optString("vod_id", "");
            item.title = v.optString("vod_name", v.optString("title", "")).trim();
            item.poster = v.optString("vod_pic", v.optString("poster", "")).trim();
            item.remarks = v.optString("vod_remarks", v.optString("remarks", "")).trim();
            item.year = v.isNull("vod_year") ? v.optString("year", "") : v.optString("vod_year", "");
            if ("null".equalsIgnoreCase(item.year)) item.year = "";
            if (item.vodId.isEmpty() && !item.title.isEmpty()) {
                item.vodId = "search:" + item.title;
            }
            if (!item.vodId.isEmpty() && !item.title.isEmpty()) {
                items.add(item);
            }
        }
        return items;
    }

    /**
     * Parses TVBox Spider `detailContent` JSON (`{ "list": [ { vod_play_from, vod_play_url, ... } ] }`).
     */
    public static VodDetailItem parseSpiderDetail(String json, SiteItem site) {
        if (json == null || json.trim().isEmpty()) return null;
        try {
            JSONObject root = new JSONObject(json);
            JSONObject obj = null;
            JSONArray list = root.optJSONArray("list");
            if (list != null && list.length() > 0) {
                obj = list.optJSONObject(0);
            } else if (root.has("vod_name") || root.has("summary")) {
                obj = root;
            }
            if (obj == null) return null;

            VodDetailItem d = new VodDetailItem();
            d.siteKey = site != null ? site.key : "";
            d.siteName = site != null ? site.name : "";

            if (obj.has("summary")) {
                // Rust core-ffi VodDetail format
                JSONObject sum = obj.optJSONObject("summary");
                if (sum != null) {
                    d.siteKey = sum.optString("site_key", d.siteKey);
                    d.vodId = sum.optString("vod_id", "");
                    d.title = sum.optString("title", "");
                    d.poster = sum.optString("poster", "");
                    d.remarks = sum.optString("remarks", "");
                    d.year = sum.isNull("year") ? "" : sum.optString("year", "");
                }
                d.director = obj.isNull("director") ? "" : obj.optString("director", "");
                d.actors = obj.isNull("actors") ? "" : obj.optString("actors", "");
                d.area = obj.isNull("area") ? "" : obj.optString("area", "");
                d.content = cleanHtml(obj.isNull("content") ? "" : obj.optString("content", ""));
                JSONArray srcs = obj.optJSONArray("play_sources");
                if (srcs != null) {
                    for (int i = 0; i < srcs.length(); i++) {
                        JSONObject s = srcs.optJSONObject(i);
                        if (s == null) continue;
                        PlayLine line = new PlayLine();
                        line.flag = s.optString("flag", "线路" + (i + 1));
                        JSONArray eps = s.optJSONArray("episodes");
                        if (eps != null) {
                            for (int j = 0; j < eps.length(); j++) {
                                JSONObject e = eps.optJSONObject(j);
                                if (e == null) continue;
                                EpisodeItem ep = new EpisodeItem();
                                ep.name = e.optString("name", "第" + (j + 1) + "集");
                                ep.url = e.optString("url", "");
                                if (!ep.url.isEmpty()) line.episodes.add(ep);
                            }
                        }
                        if (!line.episodes.isEmpty()) d.playLines.add(line);
                    }
                }
                return d;
            }

            d.vodId = obj.optString("vod_id", "");
            d.title = obj.optString("vod_name", "").trim();
            d.poster = obj.optString("vod_pic", "").trim();
            d.remarks = obj.optString("vod_remarks", "").trim();
            d.year = obj.optString("vod_year", "").trim();
            d.area = obj.optString("vod_area", "").trim();
            d.director = obj.optString("vod_director", "").trim();
            d.actors = obj.optString("vod_actor", "").trim();
            d.content = cleanHtml(obj.optString("vod_content", ""));

            String playFrom = obj.optString("vod_play_from", "");
            String playUrl = obj.optString("vod_play_url", "");
            d.playLines = parsePlaySources(playFrom, playUrl);
            return d;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static List<PlayLine> parsePlaySources(String playFrom, String playUrl) {
        List<PlayLine> lines = new ArrayList<>();
        if (playUrl == null || playUrl.trim().isEmpty()) return lines;
        String[] flags = playFrom != null && !playFrom.trim().isEmpty()
                ? playFrom.split("\\$\\$\\$")
                : new String[]{"默认线路"};
        String[] groups = playUrl.split("\\$\\$\\$");
        for (int i = 0; i < groups.length; i++) {
            String grp = groups[i].trim();
            if (grp.isEmpty()) continue;
            PlayLine line = new PlayLine();
            line.flag = (i < flags.length && !flags[i].trim().isEmpty())
                    ? flags[i].trim()
                    : ("线路" + (i + 1));
            String[] rawEps = grp.split("#");
            int epNum = 1;
            for (String raw : rawEps) {
                String t = raw.trim();
                if (t.isEmpty()) continue;
                EpisodeItem ep = new EpisodeItem();
                int sep = t.indexOf('$');
                if (sep > 0 && sep + 1 < t.length()) {
                    ep.name = t.substring(0, sep).trim();
                    ep.url = t.substring(sep + 1).trim();
                } else {
                    ep.name = "第" + epNum + "集";
                    ep.url = t;
                }
                if (ep.name.isEmpty()) ep.name = "第" + epNum + "集";
                if (!ep.url.isEmpty()) {
                    line.episodes.add(ep);
                    epNum++;
                }
            }
            if (!line.episodes.isEmpty()) lines.add(line);
        }
        return lines;
    }

    private static boolean isPlayableScheme(String s) {
        if (s == null) return false;
        String low = s.trim().toLowerCase();
        return low.startsWith("http://")
                || low.startsWith("https://")
                || low.startsWith("proxy://")
                || low.startsWith("rtmp://")
                || low.startsWith("rtsp://")
                || low.startsWith("file://");
    }

    /**
     * Parses TVBox Spider `playerContent` JSON (`{ url, header, parse, jx, danmaku, subs }`).
     * Supports paired multi-quality JSONArrays including `proxy://` URLs used by Quark/UC/Ali 4K spiders!
     */
    public static PlayResolved parseSpiderPlay(String json) {
        PlayResolved r = new PlayResolved();
        if (json == null || json.trim().isEmpty()) return r;
        try {
            JSONObject root = new JSONObject(json);
            Object urlObj = root.opt("url");
            if (urlObj instanceof JSONArray) {
                JSONArray arr = (JSONArray) urlObj;
                for (int i = 0; i < arr.length(); i++) {
                    String s = arr.optString(i, "").trim();
                    if (isPlayableScheme(s)) {
                        QualityVariant q = new QualityVariant();
                        q.label = (i > 0 && !isPlayableScheme(arr.optString(i - 1, "").trim()))
                                ? arr.optString(i - 1, "默认").trim()
                                : ("画质" + (r.variants.size() + 1));
                        q.url = s;
                        r.variants.add(q);
                        if (r.url.isEmpty()) r.url = s;
                    }
                }
            } else if (urlObj != null && urlObj != JSONObject.NULL) {
                r.url = urlObj.toString().trim();
            }

            r.needSniff = root.optInt("parse", 0) == 1 || "1".equals(root.optString("parse", "0"));
            r.jx = root.optInt("jx", 0) == 1 || "1".equals(root.optString("jx", "0"));
            r.danmaku = root.optString("danmaku", "");

            JSONArray subsArr = root.optJSONArray("subs");
            if (subsArr == null) subsArr = root.optJSONArray("subtitles");
            if (subsArr != null) {
                for (int i = 0; i < subsArr.length(); i++) {
                    JSONObject so = subsArr.optJSONObject(i);
                    if (so == null) continue;
                    String su = so.isNull("url") ? "" : so.optString("url", "").trim();
                    if (isPlayableScheme(su)) {
                        SubtitleItem sub = new SubtitleItem();
                        String rawName = so.isNull("name") ? "" : so.optString("name", "").trim();
                        sub.name = rawName.isEmpty() ? ("字幕" + (i + 1)) : rawName;
                        sub.url = su;
                        sub.format = so.isNull("format") ? "" : so.optString("format", "").trim();
                        sub.lang = so.isNull("lang") ? "" : so.optString("lang", "").trim();
                        r.subtitles.add(sub);
                    }
                }
            }
            // Many Chinese Quark/Aliyun/UC CatVod spiders return single external subtitle in `"subt"`!
            String singleSubt = root.isNull("subt") ? "" : root.optString("subt", "").trim();
            if (isPlayableScheme(singleSubt)) {
                boolean dup = false;
                for (SubtitleItem ex : r.subtitles) {
                    if (singleSubt.equals(ex.url)) {
                        dup = true;
                        break;
                    }
                }
                if (!dup) {
                    SubtitleItem sub = new SubtitleItem();
                    sub.name = "外挂字幕";
                    sub.url = singleSubt;
                    r.subtitles.add(sub);
                }
            }

            Object hdrObj = root.opt("header");
            if (hdrObj == null || hdrObj == JSONObject.NULL) hdrObj = root.opt("headers");
            if (hdrObj instanceof JSONObject) {
                extractHeaders((JSONObject) hdrObj, r.headers);
            } else if (hdrObj instanceof String) {
                String hs = ((String) hdrObj).trim();
                if (hs.startsWith("{")) {
                    extractHeaders(new JSONObject(hs), r.headers);
                }
            }
        } catch (Throwable ignored) {
        }
        return r;
    }

    private static void extractHeaders(JSONObject obj, Map<String, String> out) {
        Iterator<String> it = obj.keys();
        while (it.hasNext()) {
            String k = it.next();
            String v = obj.optString(k, "").trim();
            if (!k.trim().isEmpty() && !v.isEmpty()) {
                out.put(k.trim(), v);
            }
        }
    }

    public static String cleanHtml(String raw) {
        if (raw == null || raw.trim().isEmpty()) return "";
        return raw.replaceAll("<[^>]+>", " ")
                .replace("&nbsp;", " ")
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replaceAll("\\s+", " ")
                .trim();
    }

    public static String formatDuration(long ms) {
        if (ms <= 0) return "00:00";
        long secs = ms / 1000L;
        long h = secs / 3600L;
        long m = (secs % 3600L) / 60L;
        long s = secs % 60L;
        if (h > 0) {
            return String.format("%02d:%02d:%02d", h, m, s);
        }
        return String.format("%02d:%02d", m, s);
    }

    public static List<LiveGroupItem> parseRustLiveGroups(JSONArray arr) {
        List<LiveGroupItem> groups = new ArrayList<>();
        if (arr == null) return groups;
        for (int i = 0; i < arr.length(); i++) {
            JSONObject g = arr.optJSONObject(i);
            if (g == null) continue;
            LiveGroupItem grp = new LiveGroupItem();
            grp.name = g.optString("name", "直播");
            JSONArray chs = g.optJSONArray("channels");
            if (chs != null) {
                for (int j = 0; j < chs.length(); j++) {
                    JSONObject c = chs.optJSONObject(j);
                    if (c == null) continue;
                    LiveChannelItem ch = new LiveChannelItem();
                    ch.group = grp.name;
                    ch.name = c.optString("name", "频道");
                    ch.logo = !c.isNull("tvg_logo")
                            ? c.optString("tvg_logo", "")
                            : (c.isNull("logo") ? "" : c.optString("logo", ""));
                    JSONArray urls = c.optJSONArray("urls");
                    if (urls != null) {
                        for (int k = 0; k < urls.length(); k++) {
                            String u = urls.optString(k, "").trim();
                            if (!u.isEmpty()) ch.urls.add(u);
                        }
                    }
                    JSONObject hdrs = c.optJSONObject("headers");
                    if (hdrs != null) extractHeaders(hdrs, ch.headers);
                    if (!ch.urls.isEmpty()) grp.channels.add(ch);
                }
            }
            if (!grp.channels.isEmpty()) groups.add(grp);
        }
        return groups;
    }

    public static Map<String, String> buildHistoryJsonMap(VodDetailItem detail, String flag, int epIdx, String epName, long posMs, long durMs) {
        Map<String, String> m = new LinkedHashMap<>();
        m.put("id", detail.siteKey + "::" + detail.vodId);
        return m;
    }
}
