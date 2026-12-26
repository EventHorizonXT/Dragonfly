package dev.dragonfly.android.player;

import android.os.Handler;
import android.os.Looper;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import dev.dragonfly.android.core.HttpClients;
import okhttp3.Call;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * In-app online subtitle searcher querying OpenSubtitles REST (`chi` / `zht` / all) and
 * SubtitleCat concurrently with zero CAPTCHA / zero API-key setup.
 *
 * - Non-blocking fan-out collector with a single 9s overall deadline (zero thread-pool deadlock, H14)
 * - Cancels all in-flight futures and OkHttp calls immediately on supersession or teardown (H14)
 * - Bounded 2 MiB streaming response reads rejecting overflow before parsing (H13)
 * - Preserves per-provider failure outcomes so total outage surfaces an error instead of empty list (M11)
 */
public final class OnlineSubtitleSearcher {
    private static final String OPENSUB_UA = "VLSub 0.11.1";
    private static final int MAX_SEARCH_BODY_BYTES = 2 * 1024 * 1024; // 2 MiB hard cap (H13)
    private static final long OVERALL_SEARCH_TIMEOUT_MS = 9_000L;
    private static final ExecutorService SEARCH_POOL = Executors.newFixedThreadPool(4);
    private static final ScheduledExecutorService TIMEOUT_SCHEDULER =
            Executors.newSingleThreadScheduledExecutor(r -> {
                Thread t = new Thread(r, "df-sub-search-timer");
                t.setDaemon(true);
                return t;
            });
    private static volatile Handler sMainHandler;

    private static final Pattern EP_PATTERN = Pattern.compile(
            "(?:第\\s*0*(\\d{1,3})\\s*[集话話]|(?:ep?|s\\d+e)\\s*0*(\\d{1,3}))",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern SUBCAT_ROW = Pattern.compile(
            "href=\"(subs/[^\"]+\\.html)\"[^>]*>([^<]+)</a>");
    private static final Pattern SUBCAT_ANY_SRT = Pattern.compile(
            "href=\"(/subs/[^\"]+\\.srt)\"");

    public static final class OnlineSubItem {
        public final String id;
        public final String title;
        public final String language;
        public final String format;
        public final String downloadUrl;
        public final String source;
        public final long downloads;
        public final boolean needsDetailResolve;

        public OnlineSubItem(
                String id,
                String title,
                String language,
                String format,
                String downloadUrl,
                String source,
                long downloads,
                boolean needsDetailResolve) {
            this.id = id;
            this.title = title;
            this.language = language;
            this.format = format;
            this.downloadUrl = downloadUrl;
            this.source = source;
            this.downloads = downloads;
            this.needsDetailResolve = needsDetailResolve;
        }

        public String badgeText() {
            StringBuilder sb = new StringBuilder();
            if (!language.isEmpty()) sb.append(language);
            if (!format.isEmpty()) {
                if (sb.length() > 0) sb.append(" · ");
                sb.append(format);
            }
            if (!source.isEmpty()) {
                if (sb.length() > 0) sb.append(" · ");
                sb.append(source);
            }
            return sb.toString();
        }
    }

    public interface SearchCallback {
        void onResults(List<OnlineSubItem> results);
        void onError(String message);
    }

    public interface ResolveCallback {
        void onResolved(String directUrl);
        void onError(String message);
    }

    public interface CancelToken {
        void cancel();
    }

    private OnlineSubtitleSearcher() {
    }

    private static void postMain(Runnable r) {
        if (sMainHandler == null) {
            synchronized (OnlineSubtitleSearcher.class) {
                if (sMainHandler == null) {
                    sMainHandler = new Handler(Looper.getMainLooper());
                }
            }
        }
        sMainHandler.post(r);
    }

    /** Strips netdisk release noise (`4K`, `HDR`, `国语中字`, etc.) and appends episode code if present. */
    public static String cleanQuery(String title, String episodeName) {
        String base = title != null ? title : "";
        base = base.replace('《', ' ').replace('》', ' ')
                .replace('【', ' ').replace('】', ' ')
                .replace('[', ' ').replace(']', ' ');
        String[] noise = new String[]{
                "4K", "2160P", "2160p", "1080P", "1080p", "720P", "720p",
                "HDR", "DV", "REMUX", "Remux", "高码", "原盘", "国语", "粤语",
                "中字", "蓝光", "全集", "更新至", "完结"
        };
        for (String n : noise) {
            base = base.replace(n, " ");
        }
        base = base.replaceAll("\\s+", " ").trim();
        if (episodeName != null && !episodeName.trim().isEmpty()) {
            Matcher m = EP_PATTERN.matcher(episodeName);
            if (m.find()) {
                String g = m.group(1) != null ? m.group(1) : m.group(2);
                if (g != null && !g.isEmpty()) {
                    try {
                        int ep = Integer.parseInt(g);
                        if (ep > 0 && !base.isEmpty()) {
                            return String.format(Locale.US, "%s E%02d", base, ep);
                        }
                    } catch (NumberFormatException ignored) {
                    }
                }
            }
        }
        return base;
    }

    /**
     * Reads at most `maxBytes` from `body` into a UTF-8 String; throws immediately on overflow (H13).
     */
    public static String readBoundedUtf8(ResponseBody body, int maxBytes) throws IOException {
        if (body == null) throw new IOException("响应体为空");
        long cl = body.contentLength();
        if (cl > maxBytes) {
            throw new IOException("响应体积超过 " + (maxBytes / (1024 * 1024)) + " MiB 安全上限");
        }
        ByteArrayOutputStream bos = new ByteArrayOutputStream();
        byte[] buf = new byte[16 * 1024];
        int total = 0;
        try (InputStream in = body.byteStream()) {
            int n;
            while ((n = in.read(buf)) != -1) {
                total += n;
                if (total > maxBytes) {
                    throw new IOException("响应体积超过 " + (maxBytes / (1024 * 1024)) + " MiB 安全上限");
                }
                bos.write(buf, 0, n);
            }
        }
        return new String(bos.toByteArray(), StandardCharsets.UTF_8);
    }

    private interface ProviderTask {
        List<OnlineSubItem> run(Set<Call> activeCalls, AtomicBoolean cancelled) throws Exception;
    }

    public static CancelToken searchAsync(String rawQuery, SearchCallback cb) {
        final String query = rawQuery != null ? rawQuery.trim() : "";
        if (query.isEmpty()) {
            postMain(() -> {
                if (cb != null) cb.onError("请输入片名或关键词");
            });
            return () -> {};
        }

        final AtomicBoolean cancelled = new AtomicBoolean(false);
        final AtomicBoolean finished = new AtomicBoolean(false);
        final Set<Call> activeCalls = Collections.newSetFromMap(new ConcurrentHashMap<>());
        final List<Future<?>> futures = Collections.synchronizedList(new ArrayList<>(4));
        final List<OnlineSubItem> combined = new ArrayList<>();
        final Set<String> seen = new HashSet<>();
        final List<String> providerErrors = new ArrayList<>();
        final AtomicInteger succeededProviders = new AtomicInteger(0);
        final AtomicInteger remaining = new AtomicInteger(4);
        final Object collectLock = new Object();

        final Runnable cancelInflight = () -> {
            for (Call call : activeCalls) {
                try {
                    call.cancel();
                } catch (Throwable ignored) {
                }
            }
            activeCalls.clear();
            synchronized (futures) {
                for (Future<?> f : futures) {
                    try {
                        f.cancel(true);
                    } catch (Throwable ignored) {
                    }
                }
            }
        };

        final ScheduledFuture<?>[] deadlineRef = new ScheduledFuture<?>[1];
        final Runnable finishOnce = () -> {
            if (!finished.compareAndSet(false, true)) return;
            ScheduledFuture<?> df = deadlineRef[0];
            if (df != null) df.cancel(false);
            cancelInflight.run();
            if (cancelled.get()) return;

            final List<OnlineSubItem> finalList;
            final String failureMsg;
            synchronized (collectLock) {
                if (succeededProviders.get() == 0) {
                    finalList = null;
                    String detail = providerErrors.isEmpty()
                            ? "所有在线字幕源均超时或不可用"
                            : String.join("；", providerErrors);
                    failureMsg = "在线字幕检索失败：" + detail;
                } else {
                    Collections.sort(combined, (a, b) -> {
                        int lr = Integer.compare(languageRank(b.language), languageRank(a.language));
                        if (lr != 0) return lr;
                        return Long.compare(b.downloads, a.downloads);
                    });
                    finalList = combined.size() > 40
                            ? new ArrayList<>(combined.subList(0, 40))
                            : new ArrayList<>(combined);
                    failureMsg = null;
                }
            }
            postMain(() -> {
                if (cancelled.get() || cb == null) return;
                if (failureMsg != null) {
                    cb.onError(failureMsg);
                } else {
                    cb.onResults(finalList);
                }
            });
        };

        // Single 9s overall deadline (never stacks 4 x 9s = 36s, H14)
        deadlineRef[0] = TIMEOUT_SCHEDULER.schedule(
                finishOnce, OVERALL_SEARCH_TIMEOUT_MS, TimeUnit.MILLISECONDS);

        final String[] labels = new String[]{
                "OpenSubtitles(简)", "OpenSubtitles(繁)", "SubtitleCat", "OpenSubtitles(全)"
        };
        final ProviderTask[] tasks = new ProviderTask[]{
                (calls, canc) -> searchOpenSubtitles(query, "chi", calls, canc),
                (calls, canc) -> searchOpenSubtitles(query, "zht", calls, canc),
                (calls, canc) -> searchSubtitleCat(query, calls, canc),
                (calls, canc) -> searchOpenSubtitles(query, null, calls, canc),
        };

        // Fan-out directly onto SEARCH_POOL with ZERO blocking parent thread (H14)
        for (int i = 0; i < tasks.length; i++) {
            final String label = labels[i];
            final ProviderTask task = tasks[i];
            Future<?> f = SEARCH_POOL.submit(() -> {
                if (cancelled.get() || finished.get()) {
                    if (remaining.decrementAndGet() == 0) finishOnce.run();
                    return;
                }
                try {
                    List<OnlineSubItem> batch = task.run(activeCalls, cancelled);
                    if (!cancelled.get() && !finished.get()) {
                        synchronized (collectLock) {
                            succeededProviders.incrementAndGet();
                            if (batch != null) {
                                for (OnlineSubItem item : batch) {
                                    String key = item.source + "::" + item.downloadUrl;
                                    if (seen.add(key)) combined.add(item);
                                }
                            }
                        }
                    }
                } catch (Throwable t) {
                    if (!cancelled.get() && !finished.get()) {
                        String msg = t.getMessage() != null ? t.getMessage() : t.getClass().getSimpleName();
                        synchronized (collectLock) {
                            providerErrors.add(label + ": " + msg);
                        }
                    }
                } finally {
                    if (remaining.decrementAndGet() == 0) {
                        finishOnce.run();
                    }
                }
            });
            futures.add(f);
        }

        return () -> {
            cancelled.set(true);
            finished.set(true);
            ScheduledFuture<?> df = deadlineRef[0];
            if (df != null) df.cancel(false);
            cancelInflight.run();
        };
    }

    public static CancelToken resolveDownloadUrlAsync(OnlineSubItem item, ResolveCallback cb) {
        if (item == null || item.downloadUrl == null || item.downloadUrl.isEmpty()) {
            postMain(() -> {
                if (cb != null) cb.onError("无效字幕结果");
            });
            return () -> {};
        }
        if (!item.needsDetailResolve) {
            postMain(() -> {
                if (cb != null) cb.onResolved(item.downloadUrl);
            });
            return () -> {};
        }
        final AtomicBoolean cancelled = new AtomicBoolean(false);
        final java.util.concurrent.atomic.AtomicReference<Call> callRef =
                new java.util.concurrent.atomic.AtomicReference<>(null);
        final Future<?> future = SEARCH_POOL.submit(() -> {
            try {
                if (cancelled.get()) return;
                Request req = new Request.Builder()
                        .url(item.downloadUrl)
                        .header("User-Agent", HttpClients.BROWSER_UA)
                        .build();
                Call call = HttpClients.get().newCall(req);
                callRef.set(call);
                if (cancelled.get()) {
                    call.cancel();
                    return;
                }
                try (Response resp = call.execute()) {
                    if (cancelled.get()) return;
                    if (!resp.isSuccessful() || resp.body() == null) {
                        throw new IllegalStateException("HTTP " + resp.code());
                    }
                    String html = readBoundedUtf8(resp.body(), MAX_SEARCH_BODY_BYTES);
                    String resolved = parseSubtitleCatDetailHref(html);
                    if (resolved == null || resolved.isEmpty()) {
                        throw new IllegalStateException("未找到可下载的 .srt 字幕文件");
                    }
                    postMain(() -> {
                        if (!cancelled.get() && cb != null) cb.onResolved(resolved);
                    });
                } finally {
                    callRef.set(null);
                }
            } catch (Throwable t) {
                if (!cancelled.get()) {
                    String msg = t.getMessage() != null ? t.getMessage() : "字幕解析失败";
                    postMain(() -> {
                        if (!cancelled.get() && cb != null) cb.onError(msg);
                    });
                }
            }
        });
        return () -> {
            cancelled.set(true);
            Call c = callRef.getAndSet(null);
            if (c != null) {
                try {
                    c.cancel();
                } catch (Throwable ignored) {
                }
            }
            future.cancel(true);
        };
    }

    private static List<OnlineSubItem> searchOpenSubtitles(
            String query, String lang, Set<Call> activeCalls, AtomicBoolean cancelled) throws Exception {
        if (cancelled.get()) return Collections.emptyList();
        String enc = URLEncoder.encode(query, "UTF-8").replace("+", "%20");
        String url = (lang != null && !lang.isEmpty())
                ? ("https://rest.opensubtitles.org/search/query-" + enc + "/sublanguageid-" + lang)
                : ("https://rest.opensubtitles.org/search/query-" + enc);
        Request req = new Request.Builder()
                .url(url)
                .header("User-Agent", OPENSUB_UA)
                .header("X-User-Agent", OPENSUB_UA)
                .build();
        Call call = HttpClients.get().newCall(req);
        activeCalls.add(call);
        if (cancelled.get()) {
            call.cancel();
            activeCalls.remove(call);
            return Collections.emptyList();
        }
        try (Response resp = call.execute()) {
            if (!resp.isSuccessful() || resp.body() == null) {
                throw new IOException("HTTP " + resp.code());
            }
            return parseOpenSubtitlesJsonStrict(readBoundedUtf8(resp.body(), MAX_SEARCH_BODY_BYTES));
        } finally {
            activeCalls.remove(call);
        }
    }

    /**
     * M11: Strictly parses OpenSubtitles JSON responses, throwing on HTTP 200 HTML/error bodies
     * instead of collapsing provider failures into an empty "no matches" result.
     */
    public static List<OnlineSubItem> parseOpenSubtitlesJsonStrict(String raw) throws IOException {
        if (raw == null || raw.trim().isEmpty()) {
            throw new IOException("OpenSubtitles 返回空响应");
        }
        String trimmed = raw.trim();
        if (!trimmed.startsWith("[")) {
            throw new IOException("OpenSubtitles 返回非数组 JSON（可能被拦截或限流）");
        }
        List<OnlineSubItem> out = new ArrayList<>();
        int totalRows;
        try {
            JSONArray arr = new JSONArray(trimmed);
            totalRows = arr.length();
            for (int i = 0; i < totalRows; i++) {
                JSONObject o = arr.optJSONObject(i);
                if (o == null) continue;
                String dl = o.optString("SubDownloadLink", "").trim();
                if (dl.isEmpty()) continue;
                String title = o.optString("SubFileName", "").trim();
                if (title.isEmpty()) title = o.optString("MovieReleaseName", "").trim();
                if (title.isEmpty()) title = o.optString("MovieName", "在线字幕").trim();
                String lang = friendlyLang(o.optString("SubLanguageID", ""), o.optString("LanguageName", ""));
                String fmt = o.optString("SubFormat", "srt").trim().toUpperCase(Locale.ROOT);
                long downloads = 0L;
                try {
                    downloads = Long.parseLong(o.optString("SubDownloadsCnt", "0").trim());
                } catch (NumberFormatException ignored) {
                }
                String id = "os:" + o.optString("IDSubtitleFile", dl);
                out.add(new OnlineSubItem(id, title, lang, fmt, dl, "OpenSubtitles", downloads, false));
            }
        } catch (Throwable t) {
            throw new IOException("OpenSubtitles JSON 解析失败：" + t.getMessage(), t);
        }
        // M11: Non-empty JSON array with ZERO recognizable subtitle rows (e.g. `[{"error":"rate limited"}]`)
        // is a provider error payload, NOT a valid empty search response!
        if (totalRows > 0 && out.isEmpty()) {
            throw new IOException("OpenSubtitles 返回非有效字幕条目（可能被限流或返回错误对象）");
        }
        return out;
    }

    public static List<OnlineSubItem> parseOpenSubtitlesJson(String raw) {
        try {
            return parseOpenSubtitlesJsonStrict(raw);
        } catch (IOException ignored) {
            return new ArrayList<>();
        }
    }

    private static List<OnlineSubItem> searchSubtitleCat(
            String query, Set<Call> activeCalls, AtomicBoolean cancelled) throws Exception {
        if (cancelled.get()) return Collections.emptyList();
        String enc = URLEncoder.encode(query, "UTF-8");
        String url = "https://www.subtitlecat.com/index.php?search=" + enc;
        Request req = new Request.Builder()
                .url(url)
                .header("User-Agent", HttpClients.BROWSER_UA)
                .build();
        Call call = HttpClients.get().newCall(req);
        activeCalls.add(call);
        if (cancelled.get()) {
            call.cancel();
            activeCalls.remove(call);
            return Collections.emptyList();
        }
        try (Response resp = call.execute()) {
            if (!resp.isSuccessful() || resp.body() == null) {
                throw new IOException("HTTP " + resp.code());
            }
            return parseSubtitleCatSearchHtmlStrict(
                    readBoundedUtf8(resp.body(), MAX_SEARCH_BODY_BYTES), query);
        } finally {
            activeCalls.remove(call);
        }
    }

    private static final Pattern SCRIPT_OR_STYLE_BLOCK = Pattern.compile(
            "<(?:script|style)\\b[^>]*>[\\s\\S]*?</(?:script|style)>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern SUBCAT_TABLE = Pattern.compile(
            "<table\\b[^>]*class\\s*=\\s*[\"'][^\"']*\\bsub-table\\b[^\"']*[\"'][^>]*>([\\s\\S]*?)</table>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern HEADING_BLOCK = Pattern.compile(
            "<(?:title|h[1-3])\\b[^>]*>([\\s\\S]*?)</(?:title|h[1-3])>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern INPUT_TAG = Pattern.compile(
            "<input\\b[^>]*>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern INPUT_IS_SEARCH = Pattern.compile(
            "\\b(?:name|id)\\s*=\\s*(?:\"search\"|'search'|search(?:\\s|/|>|$))",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern INPUT_VALUE = Pattern.compile(
            "\\bvalue\\s*=\\s*(?:\"([^\"]*)\"|'([^']*)')",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern THEAD_OR_CAPTION = Pattern.compile(
            "<(?:thead|caption)\\b[^>]*>[\\s\\S]*?</(?:thead|caption)>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern TR_BLOCK = Pattern.compile(
            "<tr\\b[^>]*>([\\s\\S]*?)</tr>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern TD_BLOCK = Pattern.compile(
            "<td\\b[^>]*>([\\s\\S]*?)</td>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern HTML_TAG = Pattern.compile("<[^>]+>");
    private static final Pattern INLINE_TAG = Pattern.compile(
            "</?(?:a|abbr|b|bdi|bdo|big|cite|code|data|del|dfn|em|font|i|ins|kbd|mark|q|s|samp|small|span|strike|strong|sub|sup|time|tt|u|var|wbr)\\b[^>]*>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern HTML_ENTITY = Pattern.compile(
            "&(?:#([0-9]{1,7})|#[xX]([0-9a-fA-F]{1,6})|(amp|lt|gt|quot|apos|nbsp|ensp|emsp|thinsp|tab|newline|ndash|mdash|ldquo|rdquo|lsquo|rsquo));",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern WHITESPACE_RUN = Pattern.compile(
            "[\\s\\u00A0\\u1680\\u2000-\\u200A\\u202F\\u205F\\u3000]+");
    private static final Pattern STANDALONE_NO_RESULTS = Pattern.compile(
            "(?:^|[^0-9a-z])(?:no\\s+subtitles(?:\\s+found)?|no\\s+results(?:\\s+found)?|nothing\\s+found|0\\s+results)(?:$|[^0-9a-z])",
            Pattern.CASE_INSENSITIVE);

    private static boolean isHtmlWhitespaceCodePoint(int cp) {
        return Character.isWhitespace(cp)
                || cp == 0x00A0
                || cp == 0x1680
                || (cp >= 0x2000 && cp <= 0x200A)
                || cp == 0x202F
                || cp == 0x205F
                || cp == 0x3000;
    }

    private static String stripHtmlTagsOnly(String html) {
        if (html == null || html.isEmpty()) return "";
        String noInline = INLINE_TAG.matcher(html).replaceAll("");
        String decoded = unescapeHtml(HTML_TAG.matcher(noInline).replaceAll(" "));
        return WHITESPACE_RUN.matcher(decoded).replaceAll(" ").trim();
    }

    private static String normalizeSubcatQuery(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        String collapsed = WHITESPACE_RUN.matcher(unescapeHtml(raw))
                .replaceAll(" ")
                .trim()
                .toLowerCase(Locale.ROOT);
        return collapsed.isEmpty() ? null : collapsed;
    }

    /**
     * Resolves the confirmed query for SubtitleCat echo stripping: caller-supplied submitted query
     * takes strict precedence, falling back to `<input name="search" value="...">` ONLY when the
     * 1-arg parser is invoked without a query.
     */
    private static String resolveEffectiveSubcatQuery(String submittedQuery, String outsideTable) {
        String fromSubmitted = normalizeSubcatQuery(submittedQuery);
        if (fromSubmitted != null) return fromSubmitted;
        if (outsideTable == null || outsideTable.isEmpty()) return null;
        Matcher inputMatcher = INPUT_TAG.matcher(outsideTable);
        while (inputMatcher.find()) {
            String tag = inputMatcher.group();
            if (!INPUT_IS_SEARCH.matcher(tag).find()) continue;
            Matcher valMatcher = INPUT_VALUE.matcher(tag);
            if (valMatcher.find()) {
                String rawVal = valMatcher.group(1) != null ? valMatcher.group(1) : valMatcher.group(2);
                String normalized = normalizeSubcatQuery(rawVal);
                if (normalized != null) return normalized;
            }
        }
        return null;
    }

    private static final Pattern BLOCK_BOUNDARY_TAG = Pattern.compile(
            "</?(?:p|div|li|tr|td|th|section|article|header|footer|aside|main|nav|blockquote|pre|ul|ol|dl|dt|dd|h[1-6]|form|fieldset|table|br|hr)\\b[^>]*>",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern ZERO_RESULT_ECHO_CLAUSE = Pattern.compile(
            "\\b((?:no\\s+subtitles(?:\\s+found)?|no\\s+results(?:\\s+found)?|0\\s+results|nothing\\s+found))\\s+for(?:\\s*[:\\-]\\s*|\\s+)(?:\"[^\"\\n]{1,120}\"|'[^'\\n]{1,120}'|[^,.;!:|\\n]{1,80})",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern QUERY_ECHO_CLAUSE = Pattern.compile(
            "\\b(?:search\\s+results?\\s+for|results?\\s+for|subtitles?\\s+for|showing\\s+results?\\s+for|searched\\s+for)(?:\\s*[:\\-]\\s*|\\s+)(?:\"[^\"\\n]{1,120}\"|'[^'\\n]{1,120}'|[^,.;!:|\\n]{1,80})",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern ZERO_RESULT_QUOTED_ECHO = Pattern.compile(
            "\\b((?:no\\s+subtitles(?:\\s+found)?|no\\s+results(?:\\s+found)?|0\\s+results|nothing\\s+found))\\s+for(?:\\s*[:\\-]\\s*|\\s+)(?:\"[^\"\\n]{1,120}\"|'[^'\\n]{1,120}')",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern QUERY_QUOTED_ECHO = Pattern.compile(
            "\\b(?:search\\s+results?\\s+for|results?\\s+for|subtitles?\\s+for|showing\\s+results?\\s+for|searched\\s+for)(?:\\s*[:\\-]\\s*|\\s+)(?:\"[^\"\\n]{1,120}\"|'[^'\\n]{1,120}')",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern ZERO_RESULT_LEAD = Pattern.compile(
            "\\b((?:no\\s+subtitles(?:\\s+found)?|no\\s+results(?:\\s+found)?|0\\s+results|nothing\\s+found))\\s+for(?:\\s*[:\\-]\\s*|\\s+)",
            Pattern.CASE_INSENSITIVE);
    private static final Pattern QUERY_LEAD = Pattern.compile(
            "\\b(?:search\\s+results?\\s+for|results?\\s+for|subtitles?\\s+for|showing\\s+results?\\s+for|searched\\s+for)(?:\\s*[:\\-]\\s*|\\s+)",
            Pattern.CASE_INSENSITIVE);

    private static boolean hasConfirmedQueryEndBoundary(String s, int offset) {
        if (s == null || offset >= s.length()) return true;
        char first = s.charAt(offset);
        if (first == ':' || first == ';' || first == ',' || first == '.' || first == '!'
                || first == '?' || first == '|' || first == ')' || first == ']'
                || first == '"' || first == '\'') {
            return true;
        }
        int rem = s.length() - offset;
        return s.startsWith(" - ", offset)
                || s.startsWith(" \u2013 ", offset)
                || s.startsWith(" \u2014 ", offset)
                || s.startsWith(" | ", offset)
                || s.startsWith(" on subtitlecat", offset)
                || s.startsWith(" at subtitlecat", offset)
                || (rem == " subtitles".length() && s.startsWith(" subtitles", offset))
                || (rem == " subtitle".length() && s.startsWith(" subtitle", offset))
                || s.startsWith(" subtitles ", offset)
                || s.startsWith(" subtitle ", offset);
    }

    /**
     * Offset-based O(|query|) matcher with zero substring copies (R13-01), tolerating optional
     * whitespace immediately inside matching quotes (R5-03).
     */
    private static int matchConfirmedQueryPrefix(String s, int offset, String queryLow) {
        if (s == null || queryLow == null || queryLow.isEmpty() || offset < 0 || offset >= s.length()) {
            return -1;
        }
        int len = s.length();
        char first = s.charAt(offset);
        if (first == '"' || first == '\'') {
            int pos = offset + 1;
            while (pos < len && s.charAt(pos) == ' ') pos++;
            if (s.startsWith(queryLow, pos)) {
                int afterQ = pos + queryLow.length();
                while (afterQ < len && s.charAt(afterQ) == ' ') afterQ++;
                if (afterQ < len && s.charAt(afterQ) == first) {
                    return (afterQ + 1) - offset;
                }
            }
        }
        if (s.startsWith(queryLow, offset)) {
            int afterOffset = offset + queryLow.length();
            if (hasConfirmedQueryEndBoundary(s, afterOffset)) {
                return queryLow.length();
            }
        }
        return -1;
    }

    private static String stripConfirmedLeadIn(
            String lineLow, Pattern leadPattern, String queryLow, boolean keepGroup1) {
        if (lineLow == null || lineLow.isEmpty() || queryLow == null || queryLow.isEmpty()) {
            return lineLow != null ? lineLow : "";
        }
        StringBuilder out = new StringBuilder(lineLow.length());
        Matcher m = leadPattern.matcher(lineLow);
        int cursor = 0;
        while (cursor < lineLow.length()) {
            if (!m.find(cursor)) {
                out.append(lineLow, cursor, lineLow.length());
                break;
            }
            int absStart = m.start();
            int absEnd = m.end();
            int consumedTail = matchConfirmedQueryPrefix(lineLow, absEnd, queryLow);
            if (consumedTail >= 0) {
                out.append(lineLow, cursor, absStart);
                if (keepGroup1 && m.groupCount() >= 1 && m.group(1) != null) {
                    out.append(m.group(1));
                } else {
                    out.append(' ');
                }
                cursor = absEnd + consumedTail;
            } else {
                out.append(lineLow, cursor, absEnd);
                cursor = absEnd;
            }
        }
        return out.toString();
    }

    private static String stripConfirmedQueryEchoesOnLine(String lineLow, String queryLow) {
        String step1 = stripConfirmedLeadIn(lineLow, ZERO_RESULT_LEAD, queryLow, true);
        return stripConfirmedLeadIn(step1, QUERY_LEAD, queryLow, false);
    }

    private static String stripOuterMatchingQuotes(String s) {
        if (s == null) return "";
        String t = s.trim();
        if (t.length() >= 2
                && ((t.charAt(0) == '"' && t.charAt(t.length() - 1) == '"')
                || (t.charAt(0) == '\'' && t.charAt(t.length() - 1) == '\''))) {
            return t.substring(1, t.length() - 1).trim();
        }
        return t;
    }

    private static final String[] BRAND_NAMES = new String[]{"subtitlecat.com", "subtitlecat"};
    private static final String[] BRAND_SEPS = new String[]{" - ", " \u2013 ", " \u2014 ", " | ", ": ", "|"};
    private static final String[] SUB_SEPS = new String[]{": ", " - ", " \u2013 ", " \u2014 ", " | "};

    /**
     * Removes ONLY a confirmed query segment from a recognized branded SubtitleCat heading,
     * preserving residual status text and never modifying standalone non-branded denial headings.
     */
    private static String stripBrandedTitleQuery(String headingLow, String queryLow) {
        if (headingLow == null || queryLow == null || queryLow.isEmpty()) {
            return headingLow != null ? headingLow : "";
        }
        String h = headingLow.trim();
        for (String brand : BRAND_NAMES) {
            if (h.startsWith(brand)) {
                String afterBrand = h.substring(brand.length());
                for (String sep : BRAND_SEPS) {
                    if (afterBrand.startsWith(sep)) {
                        String rest = afterBrand.substring(sep.length()).trim();
                        if (stripOuterMatchingQuotes(rest).equals(queryLow)) {
                            return brand;
                        }
                        if (rest.startsWith("search")) {
                            String afterSearch = rest.substring("search".length());
                            for (String subSep : SUB_SEPS) {
                                if (afterSearch.startsWith(subSep)) {
                                    String subRest = afterSearch.substring(subSep.length()).trim();
                                    if (stripOuterMatchingQuotes(subRest).equals(queryLow)) {
                                        return brand;
                                    }
                                    int subConsumed = matchConfirmedQueryPrefix(subRest, 0, queryLow);
                                    if (subConsumed >= 0) {
                                        String tail = subRest.substring(subConsumed).trim();
                                        return tail.isEmpty() ? brand : (brand + " " + tail);
                                    }
                                }
                            }
                        }
                        int consumed = matchConfirmedQueryPrefix(rest, 0, queryLow);
                        if (consumed >= 0) {
                            String tail = rest.substring(consumed).trim();
                            return tail.isEmpty() ? brand : (brand + " " + tail);
                        }
                    }
                }
            }
        }
        for (String brand : BRAND_NAMES) {
            if (h.endsWith(brand)) {
                String beforeBrand = h.substring(0, h.length() - brand.length());
                for (String sep : BRAND_SEPS) {
                    if (beforeBrand.endsWith(sep)) {
                        String head = beforeBrand.substring(0, beforeBrand.length() - sep.length()).trim();
                        if (stripOuterMatchingQuotes(head).equals(queryLow)) {
                            return brand;
                        }
                        int consumed = matchConfirmedQueryPrefix(head, 0, queryLow);
                        if (consumed >= 0) {
                            String tail = head.substring(consumed).trim();
                            return tail.isEmpty() ? brand : (tail + " " + brand);
                        }
                        for (String midSep : SUB_SEPS) {
                            int idx = head.lastIndexOf(midSep);
                            if (idx >= 0) {
                                String last = head.substring(idx + midSep.length());
                                if (stripOuterMatchingQuotes(last).equals(queryLow)) {
                                    return head.substring(0, idx).trim() + " " + brand;
                                }
                            }
                        }
                    }
                }
            }
        }
        return headingLow;
    }

    /**
     * Validates standalone headings (`<title>`, `<h1>`..`<h3>`) against the canonical 15-phrase
     * outage predicate without blindly exempting `search`-prefixed outage headings (M11 + R5-03).
     */
    private static boolean containsErrorHeadingPhrase(String headingLow, String effectiveQueryLow) {
        String trimmed = headingLow != null ? headingLow.trim() : "";
        String cleaned;
        if (effectiveQueryLow != null && !effectiveQueryLow.isEmpty()) {
            String afterEcho = stripConfirmedQueryEchoesOnLine(trimmed, effectiveQueryLow);
            cleaned = stripBrandedTitleQuery(afterEcho, effectiveQueryLow);
        } else {
            String step1 = ZERO_RESULT_QUOTED_ECHO.matcher(trimmed).replaceAll("$1");
            cleaned = QUERY_QUOTED_ECHO.matcher(step1).replaceAll(" ");
        }
        String collapsed = WHITESPACE_RUN.matcher(cleaned).replaceAll(" ").trim().toLowerCase(Locale.ROOT);
        return containsErrorStatusPhrase(collapsed)
                || collapsed.startsWith("502 ")
                || collapsed.startsWith("503 ")
                || collapsed.startsWith("403 ");
    }

    /**
     * R5-03 + M11: Strips recognized echoed query clauses within a SINGLE normalized block,
     * preferring confirmed query matching when available.
     */
    private static String stripQueryEchoesOnLine(String lineLow, String effectiveQueryLow) {
        if (lineLow == null || lineLow.isEmpty()) return "";
        if (effectiveQueryLow != null && !effectiveQueryLow.isEmpty()) {
            return stripConfirmedQueryEchoesOnLine(lineLow, effectiveQueryLow);
        }
        String out = ZERO_RESULT_ECHO_CLAUSE.matcher(lineLow).replaceAll("$1");
        out = QUERY_ECHO_CLAUSE.matcher(out).replaceAll(" ");
        return out;
    }

    /**
     * R5-03 + M11: Unified block-aware HTML cleaner used on BOTH outside-table prose AND raw `<td>`
     * status cells:
     * 1. Normalizes ordinary HTML source whitespace (`\r`, `\n`, `\t`) to spaces FIRST so source
     *    line wrapping (`<p>0 results for\n"Access Denied"</p>` and `<p>Service\nunavailable</p>`)
     *    produces identical visible text to spaces.
     * 2. Converts ONLY structural HTML block boundaries (`<p>`, `<div>`, `<br>`, `<li>`, etc.) to `\n`
     *    so `<td>0 results for Dune<br>Access denied</td>` and `<p>Search results for Dune</p><p>Service unavailable</p>`
     *    remain strictly separated across echo removal.
     */
    private static String cleanHtmlBlocksForErrorScan(
            String rawHtml, boolean stripHeadings, String effectiveQueryLow) {
        if (rawHtml == null || rawHtml.isEmpty()) return "";
        String s = rawHtml.replace('\r', ' ').replace('\n', ' ').replace('\t', ' ');
        s = INPUT_TAG.matcher(s).replaceAll("\n");
        if (stripHeadings) {
            s = HEADING_BLOCK.matcher(s).replaceAll("\n");
        }
        s = BLOCK_BOUNDARY_TAG.matcher(s).replaceAll("\n");
        s = INLINE_TAG.matcher(s).replaceAll("");
        s = HTML_TAG.matcher(s).replaceAll(" ");
        StringBuilder sb = new StringBuilder();
        for (String rawBlock : s.split("\n")) {
            String normalizedLow = WHITESPACE_RUN.matcher(unescapeHtml(rawBlock))
                    .replaceAll(" ")
                    .trim()
                    .toLowerCase(Locale.ROOT);
            if (normalizedLow.isEmpty()) continue;
            String cleaned = WHITESPACE_RUN
                    .matcher(stripQueryEchoesOnLine(normalizedLow, effectiveQueryLow))
                    .replaceAll(" ")
                    .trim();
            if (!cleaned.isEmpty()) {
                if (sb.length() > 0) sb.append('\n');
                sb.append(cleaned);
            }
        }
        return sb.toString();
    }

    static final String[] SUBCAT_ERROR_PHRASES = new String[]{
            "access denied",
            "just a moment",
            "attention required",
            "temporarily unavailable",
            "service unavailable",
            "502 bad gateway",
            "503 service",
            "403 forbidden",
            "rate limit",
            "too many requests",
            "error 503",
            "error 502",
            "error 403",
            "under maintenance",
            "maintenance mode"
    };

    /**
     * M11: Evaluates the full canonical outage/error phrase set after collapsing residual whitespace
     * left by block-aware echo removal (reused identically by outside prose AND cleaned status cells!).
     */
    private static boolean containsErrorStatusPhrase(String cleanedBlocksLow) {
        if (cleanedBlocksLow == null || cleanedBlocksLow.isEmpty()) return false;
        String collapsed = WHITESPACE_RUN.matcher(cleanedBlocksLow).replaceAll(" ").trim();
        for (String phrase : SUBCAT_ERROR_PHRASES) {
            if (collapsed.contains(phrase)) return true;
        }
        return false;
    }

    /**
     * M11 + R5-03: Validates SubtitleCat page health via Cloudflare/WAF challenge structures and
     * non-search error headings outside `sub-table` (excluding `<script>`, `<style>`, `<input>`
     * search attributes, echoed search headings, numeric `<td>503</td>`, and valid in-table titles),
     * extracts links strictly from `<tr>...<td>` rows inside `sub-table`, checks outside-table
     * error prose consistently before accepting ANY empty result (with or without `sub-table`),
     * and uses standalone zero-result boundary matching + HTML-only visible text.
     */
    public static List<OnlineSubItem> parseSubtitleCatSearchHtmlStrict(String html) throws IOException {
        return parseSubtitleCatSearchHtmlStrict(html, null);
    }

    public static List<OnlineSubItem> parseSubtitleCatSearchHtmlStrict(
            String html, String submittedQuery) throws IOException {
        if (html == null || html.trim().isEmpty()) {
            throw new IOException("SubtitleCat 返回空响应");
        }
        String visible = SCRIPT_OR_STYLE_BLOCK.matcher(html).replaceAll(" ");
        Matcher tableMatcher = SUBCAT_TABLE.matcher(visible);
        String tableInner = tableMatcher.find() ? tableMatcher.group(1) : null;

        // Scope challenge / error-heading checks strictly to markup OUTSIDE `sub-table`
        String outsideTable = tableInner != null
                ? SUBCAT_TABLE.matcher(visible).replaceAll(" ")
                : visible;
        String outLow = outsideTable.toLowerCase(Locale.ROOT);
        String effectiveQueryLow = resolveEffectiveSubcatQuery(submittedQuery, outsideTable);
        boolean hasChallengeElement = outLow.contains("cf-browser-verification")
                || outLow.contains("id=\"cf-wrapper\"")
                || outLow.contains("id='cf-wrapper'")
                || outLow.contains("challenge-platform")
                || outLow.contains("class=\"cf-error")
                || outLow.contains("class='cf-error");
        if (hasChallengeElement) {
            throw new IOException("SubtitleCat 返回错误或拦截页面");
        }

        Matcher headingMatcher = HEADING_BLOCK.matcher(outsideTable);
        while (headingMatcher.find()) {
            String headingLow = stripHtmlTagsOnly(headingMatcher.group(1)).toLowerCase(Locale.ROOT);
            if (containsErrorHeadingPhrase(headingLow, effectiveQueryLow)) {
                throw new IOException("SubtitleCat 返回错误或拦截页面");
            }
        }

        if (tableInner != null) {
            String dataSection = THEAD_OR_CAPTION.matcher(tableInner).replaceAll(" ");
            StringBuilder tdHtml = new StringBuilder();
            List<String> tdRawList = new ArrayList<>();
            List<String> tdPlainList = new ArrayList<>();
            Matcher trMatcher = TR_BLOCK.matcher(dataSection);
            while (trMatcher.find()) {
                String trInner = trMatcher.group(1);
                if (trInner == null) continue;
                Matcher tdMatcher = TD_BLOCK.matcher(trInner);
                while (tdMatcher.find()) {
                    String tdInner = tdMatcher.group(1);
                    if (tdInner == null) continue;
                    tdHtml.append(tdInner).append('\n');
                    tdRawList.add(tdInner);
                    String txt = stripHtmlTagsOnly(tdInner);
                    if (!txt.isEmpty()) {
                        tdPlainList.add(txt);
                    }
                }
            }

            List<OnlineSubItem> items = parseSubtitleCatSearchHtml(tdHtml.toString());
            if (!items.isEmpty()) {
                return items;
            }
            // M11 + R5-03: Check standalone outside-table error prose before accepting an empty table!
            String cleanedOutsideLow = cleanHtmlBlocksForErrorScan(outsideTable, true, effectiveQueryLow);
            if (containsErrorStatusPhrase(cleanedOutsideLow)) {
                throw new IOException("SubtitleCat 返回错误或服务不可用页面");
            }
            if (tdPlainList.isEmpty()) {
                return items;
            }
            StringBuilder rawCellSb = new StringBuilder();
            for (String cell : tdPlainList) {
                if (rawCellSb.length() > 0) rawCellSb.append(' ');
                rawCellSb.append(cell);
            }
            StringBuilder cleanedCellSb = new StringBuilder();
            for (String rawTd : tdRawList) {
                String cleanedBlock = cleanHtmlBlocksForErrorScan(rawTd, false, effectiveQueryLow);
                if (!cleanedBlock.isEmpty()) {
                    if (cleanedCellSb.length() > 0) cleanedCellSb.append('\n');
                    cleanedCellSb.append(cleanedBlock);
                }
            }
            String rawCellLow = rawCellSb.toString().toLowerCase(Locale.ROOT);
            boolean hasExplicitCellNoResults = STANDALONE_NO_RESULTS.matcher(rawCellLow).find();
            String cleanedCellLow = cleanedCellSb.toString();
            boolean cellLooksBroken = containsErrorStatusPhrase(cleanedCellLow)
                    || cleanedCellLow.contains("maintenance")
                    || cleanedCellLow.contains("unavailable")
                    || cleanedCellLow.contains("error")
                    || cleanedCellLow.contains("denied")
                    || cleanedCellLow.contains("{")
                    || cleanedCellLow.contains("}");
            if (hasExplicitCellNoResults && !cellLooksBroken) {
                return items;
            }
            throw new IOException("SubtitleCat 结果表格包含非字幕内容（可能处于维护或异常状态）");
        }

        boolean hasHtmlDoc = outLow.contains("<html")
                || outLow.contains("<!doctype html")
                || outLow.contains("<form");
        boolean hasSearchForm = outLow.contains("index.php?search")
                || outLow.contains("name=\"search\"")
                || outLow.contains("name='search'")
                || outLow.contains("id=\"search\"");
        String cleanedOutsideLow = cleanHtmlBlocksForErrorScan(outsideTable, true, effectiveQueryLow);
        boolean hasOutsideErrorBody = containsErrorStatusPhrase(cleanedOutsideLow);
        String outsideNoInputs = INPUT_TAG.matcher(outsideTable).replaceAll(" ");
        String rawOutsideTextLow = stripHtmlTagsOnly(outsideNoInputs).toLowerCase(Locale.ROOT);
        if (hasHtmlDoc
                && outLow.contains("subtitlecat")
                && hasSearchForm
                && !hasOutsideErrorBody
                && STANDALONE_NO_RESULTS.matcher(rawOutsideTextLow).find()) {
            return new ArrayList<>();
        }
        throw new IOException("SubtitleCat 返回非预期页面（缺少有效检索结果容器）");
    }

    public static List<OnlineSubItem> parseSubtitleCatSearchHtml(String html) {
        List<OnlineSubItem> out = new ArrayList<>();
        if (html == null || html.isEmpty()) return out;
        Set<String> seen = new HashSet<>();
        Matcher m = SUBCAT_ROW.matcher(html);
        while (m.find() && out.size() < 18) {
            String rel = m.group(1);
            String title = unescapeHtml(m.group(2)).trim();
            if (rel == null || rel.isEmpty() || title.isEmpty() || !seen.add(rel)) continue;
            String abs = "https://www.subtitlecat.com/" + (rel.startsWith("/") ? rel.substring(1) : rel);
            out.add(new OnlineSubItem("sc:" + rel, title, "简体中文 / 多语", "SRT", abs, "SubtitleCat", 0L, true));
        }
        return out;
    }

    public static String parseSubtitleCatDetailHref(String html) {
        if (html == null || html.isEmpty()) return null;
        String[] preferred = new String[]{"download_zh-CN", "download_zh-TW", "download_en"};
        for (String id : preferred) {
            String q = Pattern.quote(id);
            Pattern p = Pattern.compile("id=\"" + q + "\"[^>]*href=\"([^\"]+\\.srt)\"|href=\"([^\"]+\\.srt)\"[^>]*id=\"" + q + "\"");
            Matcher m = p.matcher(html);
            if (m.find()) {
                String href = m.group(1) != null ? m.group(1) : m.group(2);
                if (href != null && !href.isEmpty()) return buildSubtitleCatAbsUrl(href);
            }
        }
        Matcher fallback = SUBCAT_ANY_SRT.matcher(html);
        if (fallback.find()) {
            return buildSubtitleCatAbsUrl(fallback.group(1));
        }
        return null;
    }

    private static String buildSubtitleCatAbsUrl(String href) {
        String raw = unescapeHtml(href).trim();
        if (raw.startsWith("http://") || raw.startsWith("https://")) {
            return raw.replace(" ", "%20");
        }
        String path = raw.startsWith("/") ? raw : ("/" + raw);
        String[] segs = path.split("/", -1);
        StringBuilder sb = new StringBuilder("https://www.subtitlecat.com");
        for (int i = 0; i < segs.length; i++) {
            if (i > 0) sb.append('/');
            byte[] bytes = segs[i].getBytes(StandardCharsets.UTF_8);
            for (byte b : bytes) {
                int c = b & 0xFF;
                if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9')
                        || c == '-' || c == '_' || c == '.' || c == '~' || c == '%') {
                    sb.append((char) c);
                } else {
                    sb.append(String.format(Locale.US, "%%%02X", c));
                }
            }
        }
        return sb.toString();
    }

    private static String friendlyLang(String code, String name) {
        String c = code != null ? code.trim().toLowerCase(Locale.ROOT) : "";
        switch (c) {
            case "chi":
            case "chs":
            case "zh-cn":
            case "zho":
                return "简体中文";
            case "zht":
            case "cht":
            case "zh-tw":
                return "繁体中文";
            case "zhe":
                return "中英双语";
            case "eng":
            case "en":
                return "English";
            case "jpn":
            case "ja":
                return "日本語";
            case "kor":
            case "ko":
                return "한국어";
            default:
                if (name != null && !name.trim().isEmpty()) return name.trim();
                return c.isEmpty() ? "多语" : c;
        }
    }

    private static int languageRank(String lang) {
        if (lang == null) return 0;
        if (lang.contains("简体") || lang.contains("双语")) return 5;
        if (lang.contains("繁体") || lang.contains("中文")) return 4;
        if (lang.contains("English") || lang.equalsIgnoreCase("en")) return 3;
        return 1;
    }

    private static void appendDecodedCodePoint(StringBuilder sb, int cp, String rawEntity) {
        if (isHtmlWhitespaceCodePoint(cp)) {
            sb.append(' ');
        } else if (cp == 0x201C || cp == 0x201D) {
            sb.append('"');
        } else if (cp == 0x2018 || cp == 0x2019) {
            sb.append('\'');
        } else if (cp >= 0x20 && cp != 0x7F && Character.isValidCodePoint(cp)
                && (cp < 0xD800 || cp > 0xDFFF)) {
            sb.appendCodePoint(cp);
        } else {
            sb.append(rawEntity);
        }
    }

    private static String unescapeHtml(String s) {
        if (s == null || s.isEmpty()) return "";
        if (s.indexOf('&') < 0) return s;
        StringBuilder sb = new StringBuilder(s.length());
        Matcher m = HTML_ENTITY.matcher(s);
        int last = 0;
        while (m.find()) {
            sb.append(s, last, m.start());
            String dec = m.group(1);
            String hex = m.group(2);
            String named = m.group(3);
            if (dec != null) {
                try {
                    appendDecodedCodePoint(sb, Integer.parseInt(dec, 10), m.group(0));
                } catch (NumberFormatException ignored) {
                    sb.append(m.group(0));
                }
            } else if (hex != null) {
                try {
                    appendDecodedCodePoint(sb, Integer.parseInt(hex, 16), m.group(0));
                } catch (NumberFormatException ignored) {
                    sb.append(m.group(0));
                }
            } else if (named != null) {
                switch (named.toLowerCase(Locale.ROOT)) {
                    case "amp":
                        sb.append('&');
                        break;
                    case "lt":
                        sb.append('<');
                        break;
                    case "gt":
                        sb.append('>');
                        break;
                    case "quot":
                    case "ldquo":
                    case "rdquo":
                        sb.append('"');
                        break;
                    case "apos":
                    case "lsquo":
                    case "rsquo":
                        sb.append('\'');
                        break;
                    case "nbsp":
                    case "ensp":
                    case "emsp":
                    case "thinsp":
                    case "tab":
                    case "newline":
                        sb.append(' ');
                        break;
                    case "ndash":
                        sb.append('\u2013');
                        break;
                    case "mdash":
                        sb.append('\u2014');
                        break;
                    default:
                        sb.append(m.group(0));
                        break;
                }
            } else {
                sb.append(m.group(0));
            }
            last = m.end();
        }
        sb.append(s, last, s.length());
        return sb.toString();
    }
}
