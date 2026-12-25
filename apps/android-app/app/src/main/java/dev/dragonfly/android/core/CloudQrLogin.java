package dev.dragonfly.android.core;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.ConnectException;
import java.net.SocketTimeoutException;
import java.net.URI;
import java.net.URLDecoder;
import java.net.URLEncoder;
import java.nio.ByteBuffer;
import java.nio.CharBuffer;
import java.nio.charset.Charset;
import java.nio.charset.CharsetDecoder;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.TreeMap;
import java.util.UUID;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

import okhttp3.Call;
import okhttp3.FormBody;
import okhttp3.HttpUrl;
import okhttp3.OkHttpClient;
import okhttp3.Request;
import okhttp3.Response;
import okhttp3.ResponseBody;

/**
 * Native 5-provider Cloud-Drive QR Code Login client (Quark / UC / Aliyun Drive / 115 / Bilibili).
 *
 * Uses official first-party HTTPS web/PC QR endpoints directly from the device with manual
 * domain-allowlisted hop-by-hop redirects, bounded response reads, strict auth-credential
 * verification, cancellable OkHttp calls, and sanitized error messages.
 */
public final class CloudQrLogin {
    private static final String BROWSER_UA =
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
                    + "(KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

    private static final String QUARK_CLIENT_ID = "532";
    private static final String UC_CLIENT_ID = "381";
    private static final String QUARK_QR_BASE = "https://su.quark.cn/4_eMHBJ";
    private static final String UC_QR_BASE = "https://su.uc.cn/1_n0ZCv";

    private static final int MAX_REDIRECT_HOPS = 5;
    private static final int MAX_RESPONSE_BYTES = 512 * 1024;
    public static final long SESSION_MAX_AGE_MS = 5L * 60L * 1000L;

    public enum Provider {
        QUARK("quark", "夸克网盘", "夸克", "夸克 App", "Cookie", new String[]{"quark.cn"}),
        UC("uc", "UC 网盘", "UC", "手机 UC 浏览器", "Cookie", new String[]{"uc.cn"}),
        ALI("ali", "阿里云盘", "阿里", "阿里云盘 App", "Refresh Token", new String[]{"aliyundrive.com", "alipan.com"}),
        PAN115("115", "115 网盘", "115", "115 App", "Cookie", new String[]{"115.com"}),
        BILI("bili", "哔哩哔哩", "B站", "哔哩哔哩 App", "Cookie", new String[]{"bilibili.com", "biligame.com"});

        public final String id;
        public final String displayName;
        public final String shortLabel;
        public final String appHint;
        public final String credentialLabel;
        final String[] allowedHostSuffixes;

        Provider(String id, String displayName, String shortLabel, String appHint,
                 String credentialLabel, String[] allowedHostSuffixes) {
            this.id = id;
            this.displayName = displayName;
            this.shortLabel = shortLabel;
            this.appHint = appHint;
            this.credentialLabel = credentialLabel;
            this.allowedHostSuffixes = allowedHostSuffixes;
        }
    }

    public static final class Session {
        public final Provider provider;
        public final String qrContent;
        public final String token;
        public final String auxA;
        public final String auxB;
        public final long createdAtMs;

        public Session(Provider provider, String qrContent, String token, String auxA, String auxB) {
            this(provider, qrContent, token, auxA, auxB, System.currentTimeMillis());
        }

        public Session(Provider provider, String qrContent, String token, String auxA, String auxB, long createdAtMs) {
            this.provider = provider;
            this.qrContent = qrContent;
            this.token = token;
            this.auxA = auxA;
            this.auxB = auxB;
            this.createdAtMs = createdAtMs;
        }

        public boolean isExpiredByClock() {
            return createdAtMs > 0L && (System.currentTimeMillis() - createdAtMs) >= SESSION_MAX_AGE_MS;
        }
    }

    public enum PollStatus {
        WAITING,
        SCANNED,
        CONFIRMED,
        EXPIRED,
        CANCELLED
    }

    public static final class PollResult {
        public final PollStatus status;
        public final String credential;
        public final String accountHint;

        public PollResult(PollStatus status, String credential, String accountHint) {
            this.status = status;
            this.credential = credential != null ? credential : "";
            this.accountHint = accountHint != null ? accountHint : "";
        }

        public static PollResult of(PollStatus status) {
            return new PollResult(status, "", "");
        }
    }

    private static final class FetchOutcome {
        final String body;
        final Map<String, String> cookies;

        FetchOutcome(String body, Map<String, String> cookies) {
            this.body = body;
            this.cookies = cookies;
        }
    }

    private static final OkHttpClient HTTP = new OkHttpClient.Builder()
            .connectTimeout(8, TimeUnit.SECONDS)
            .readTimeout(12, TimeUnit.SECONDS)
            .writeTimeout(10, TimeUnit.SECONDS)
            .followRedirects(false)
            .followSslRedirects(false)
            .build();

    private static final OkHttpClient LONG_POLL_HTTP = HTTP.newBuilder()
            .connectTimeout(6, TimeUnit.SECONDS)
            .readTimeout(8, TimeUnit.SECONDS)
            .build();

    private CloudQrLogin() {
    }

    public static Session startSession(Provider provider) throws Exception {
        return startSession(provider, null);
    }

    public static Session startSession(Provider provider, AtomicReference<Call> callRef) throws Exception {
        switch (provider) {
            case QUARK: {
                String rid = UUID.randomUUID().toString();
                String url = "https://uop.quark.cn/cas/ajax/getTokenForQrcodeLogin?client_id="
                        + QUARK_CLIENT_ID + "&v=1.2&request_id=" + urlEncode(rid);
                FetchOutcome out = fetchSafe(HTTP, Provider.QUARK, url, "https://pan.quark.cn/",
                        null, null, "请求夸克二维码失败", false, callRef);
                return parseQuarkUcToken(Provider.QUARK, rid, out.body);
            }
            case UC: {
                String rid = UUID.randomUUID().toString();
                String url = "https://api.open.uc.cn/cas/ajax/getTokenForQrcodeLogin?client_id="
                        + UC_CLIENT_ID + "&v=1.2&request_id=" + urlEncode(rid);
                FetchOutcome out = fetchSafe(HTTP, Provider.UC, url, "https://drive.uc.cn/",
                        null, null, "请求 UC 二维码失败", false, callRef);
                return parseQuarkUcToken(Provider.UC, rid, out.body);
            }
            case ALI: {
                String url = "https://passport.aliyundrive.com/newlogin/qrcode/generate.do"
                        + "?appName=aliyun_drive&fromSite=52&appEntrance=web&isMobile=false"
                        + "&lang=zh_CN&returnUrl=&bizParams=&_bx-v=2.0.31";
                FetchOutcome out = fetchSafe(HTTP, Provider.ALI, url, "https://www.alipan.com/",
                        null, null, "请求阿里云盘二维码失败", false, callRef);
                return parseAliGenerate(out.body);
            }
            case PAN115: {
                String url = "https://qrcodeapi.115.com/api/1.0/web/1.0/token/";
                FetchOutcome out = fetchSafe(HTTP, Provider.PAN115, url, "https://115.com/",
                        null, null, "请求 115 二维码失败", false, callRef);
                return parse115Token(out.body);
            }
            case BILI: {
                String url = "https://passport.bilibili.com/x/passport-login/web/qrcode/generate";
                FetchOutcome out = fetchSafe(HTTP, Provider.BILI, url, "https://www.bilibili.com/",
                        null, null, "请求 B 站二维码失败", false, callRef);
                return parseBiliGenerate(out.body);
            }
            default:
                throw new IllegalArgumentException("Unsupported provider: " + provider);
        }
    }

    public static PollResult pollOnce(Session session) throws Exception {
        return pollOnce(session, null);
    }

    public static PollResult pollOnce(Session session, AtomicReference<Call> callRef) throws Exception {
        if (session.isExpiredByClock()) {
            return PollResult.of(PollStatus.EXPIRED);
        }
        switch (session.provider) {
            case QUARK:
                return pollQuarkOrUc(session, true, callRef);
            case UC:
                return pollQuarkOrUc(session, false, callRef);
            case ALI:
                return pollAli(session, callRef);
            case PAN115:
                return poll115(session, callRef);
            case BILI:
                return pollBili(session, callRef);
            default:
                throw new IllegalArgumentException("Unsupported provider: " + session.provider);
        }
    }

    private static PollResult pollQuarkOrUc(Session session, boolean isQuark,
                                            AtomicReference<Call> callRef) throws Exception {
        Provider provider = isQuark ? Provider.QUARK : Provider.UC;
        String host = isQuark ? "https://uop.quark.cn" : "https://api.open.uc.cn";
        String clientId = isQuark ? QUARK_CLIENT_ID : UC_CLIENT_ID;
        String referer = isQuark ? "https://pan.quark.cn/" : "https://drive.uc.cn/";
        String url = host + "/cas/ajax/getServiceTicketByQrcodeToken?client_id=" + clientId
                + "&v=1.2&token=" + urlEncode(session.token)
                + "&request_id=" + urlEncode(session.auxA);
        FetchOutcome out = fetchSafe(HTTP, provider, url, referer, null, null,
                "轮询扫码状态失败", false, callRef);
        PollResult status = parseQuarkUcPoll(out.body);
        if (status.status != PollStatus.CONFIRMED) {
            return status;
        }
        return exchangeQuarkOrUcTicket(isQuark, status.credential, callRef);
    }

    private static PollResult exchangeQuarkOrUcTicket(boolean isQuark, String serviceTicket,
                                                      AtomicReference<Call> callRef) throws Exception {
        Provider provider = isQuark ? Provider.QUARK : Provider.UC;
        String infoUrl = isQuark
                ? "https://pan.quark.cn/account/info?st=" + urlEncode(serviceTicket) + "&lw=scan"
                : "https://drive.uc.cn/account/info?st=" + urlEncode(serviceTicket);
        String configUrl = isQuark
                ? "https://drive-pc.quark.cn/1/clouddrive/config?pr=ucpro&fr=pc"
                : "https://pc-api.uc.cn/1/clouddrive/config?pr=UCBrowser&fr=pc";
        String memberUrl = isQuark
                ? "https://drive-pc.quark.cn/1/clouddrive/member?pr=ucpro&fr=pc"
                : "https://pc-api.uc.cn/1/clouddrive/member?pr=UCBrowser&fr=pc";
        String referer = isQuark ? "https://pan.quark.cn/" : "https://drive.uc.cn/";

        FetchOutcome infoOut = fetchSafe(HTTP, provider, infoUrl, referer, null, null,
                "兑换网盘登录态失败", false, callRef);
        Map<String, String> jar = new TreeMap<>(infoOut.cookies);
        String accountHint = validateQuarkUcAccountInfo(infoOut.body);

        // Follow up on drive-pc / pc-api so `__puus` is minted into the Cookie jar.
        boolean followupSucceeded = false;
        IOException lastFollowupErr = null;
        for (String followUrl : new String[]{configUrl, memberUrl}) {
            if (jar.isEmpty()) break;
            try {
                FetchOutcome fOut = fetchSafe(HTTP, provider, followUrl, referer, null, jar,
                        "获取网盘会话票据失败", false, callRef);
                jar = fOut.cookies;
                followupSucceeded = true;
            } catch (IOException err) {
                lastFollowupErr = err;
            }
        }

        if (!followupSucceeded && isEmpty(jar.get("__puus")) && lastFollowupErr != null) {
            throw lastFollowupErr;
        }

        String finalCookie = validateQuarkUcJar(jar, followupSucceeded, !accountHint.isEmpty());
        return new PollResult(PollStatus.CONFIRMED, finalCookie, accountHint);
    }

    private static PollResult pollAli(Session session, AtomicReference<Call> callRef) throws Exception {
        FormBody form = new FormBody.Builder()
                .add("t", session.auxA)
                .add("ck", session.token)
                .add("appName", "aliyun_drive")
                .add("appEntrance", "web")
                .add("isMobile", "false")
                .add("lang", "zh_CN")
                .add("returnUrl", "")
                .add("navlanguage", "zh-CN")
                .add("fromSite", "52")
                .build();
        FetchOutcome out = fetchSafe(
                HTTP,
                Provider.ALI,
                "https://passport.aliyundrive.com/newlogin/qrcode/query.do?appName=aliyun_drive&fromSite=52&_bx-v=2.0.31",
                "https://www.alipan.com/",
                form,
                null,
                "轮询阿里云盘扫码状态失败",
                false,
                callRef);
        return parseAliPoll(out.body);
    }

    private static PollResult poll115(Session session, AtomicReference<Call> callRef) throws Exception {
        String url = "https://qrcodeapi.115.com/get/status/?uid=" + urlEncode(session.token)
                + "&time=" + urlEncode(session.auxA)
                + "&sign=" + urlEncode(session.auxB)
                + "&_=" + System.currentTimeMillis();
        FetchOutcome out = fetchSafe(LONG_POLL_HTTP, Provider.PAN115, url, "https://115.com/",
                null, null, "轮询 115 扫码状态失败", true, callRef);
        if (out == null) {
            return PollResult.of(PollStatus.WAITING);
        }
        PollStatus st = parse115Status(out.body);
        if (st != PollStatus.CONFIRMED) {
            return PollResult.of(st);
        }
        FormBody form = new FormBody.Builder()
                .add("account", session.token)
                .add("app", "web")
                .build();
        FetchOutcome loginOut = fetchSafe(
                HTTP,
                Provider.PAN115,
                "https://passportapi.115.com/app/1.0/web/1.0/login/qrcode/",
                "https://115.com/",
                form,
                null,
                "兑换 115 Cookie 失败",
                false,
                callRef);
        return parse115LoginCookieJar(loginOut.body, loginOut.cookies);
    }

    private static PollResult pollBili(Session session, AtomicReference<Call> callRef) throws Exception {
        String url = "https://passport.bilibili.com/x/passport-login/web/qrcode/poll?qrcode_key="
                + urlEncode(session.token);
        FetchOutcome out = fetchSafe(HTTP, Provider.BILI, url, "https://www.bilibili.com/",
                null, null, "轮询 B 站扫码状态失败", false, callRef);
        return parseBiliPollJar(out.body, out.cookies);
    }

    public static boolean isAllowedProviderUrl(Provider provider, String rawUrl) {
        if (provider == null || rawUrl == null || rawUrl.trim().isEmpty()) return false;
        HttpUrl parsed = HttpUrl.parse(rawUrl);
        if (parsed == null || !"https".equalsIgnoreCase(parsed.scheme())) return false;
        String host = parsed.host().toLowerCase(Locale.ROOT);
        for (String suffix : provider.allowedHostSuffixes) {
            if (host.equals(suffix) || (host.length() > suffix.length()
                    && host.endsWith(suffix)
                    && host.charAt(host.length() - suffix.length() - 1) == '.')) {
                return true;
            }
        }
        return false;
    }

    private static FetchOutcome fetchSafe(
            OkHttpClient client,
            Provider provider,
            String initialUrl,
            String referer,
            FormBody form,
            Map<String, String> initialJar,
            String actionLabel,
            boolean allowLongPollReadTimeout,
            AtomicReference<Call> callRef) throws IOException {
        if (!isAllowedProviderUrl(provider, initialUrl)) {
            throw new IOException(actionLabel + "：目标域名不在安全白名单");
        }
        HttpUrl current = HttpUrl.parse(initialUrl);
        if (current == null) {
            throw new IOException(actionLabel + "：请求地址无效");
        }
        Map<String, String> jar = new TreeMap<>();
        if (initialJar != null) jar.putAll(initialJar);
        FormBody curForm = form;

        for (int hop = 0; hop <= MAX_REDIRECT_HOPS; hop++) {
            Request.Builder rb = new Request.Builder()
                    .url(current)
                    .header("User-Agent", BROWSER_UA)
                    .header("Referer", referer);
            String cookieHdr = formatCookieHeader(jar);
            if (!cookieHdr.isEmpty()) {
                rb.header("Cookie", cookieHdr);
            }
            if (curForm != null) {
                rb.post(curForm);
            }
            Call call = client.newCall(rb.build());
            if (callRef != null) callRef.set(call);
            try (Response resp = call.execute()) {
                mergeSetCookies(jar, resp.headers("Set-Cookie"));
                int code = resp.code();
                if (code == 301 || code == 302 || code == 303 || code == 307 || code == 308) {
                    if (hop == MAX_REDIRECT_HOPS) {
                        throw new IOException(actionLabel + "：重定向次数过多");
                    }
                    String loc = resp.header("Location");
                    if (loc == null || loc.trim().isEmpty()) {
                        throw new IOException(actionLabel + "：重定向缺少目标地址");
                    }
                    HttpUrl next = current.resolve(loc.trim());
                    if (next == null || !isAllowedProviderUrl(provider, next.toString())) {
                        throw new IOException(actionLabel + "：拒绝跳转至非官方登录域");
                    }
                    if (code == 301 || code == 302 || code == 303) {
                        curForm = null;
                    }
                    current = next;
                    continue;
                }
                if (!resp.isSuccessful()) {
                    throw new IOException(actionLabel + "（HTTP " + code + "）");
                }
                String body = readBoundedBody(resp.body(), actionLabel);
                return new FetchOutcome(body, jar);
            } catch (SocketTimeoutException timeout) {
                String msg = timeout.getMessage() != null ? timeout.getMessage().toLowerCase(Locale.ROOT) : "";
                boolean isConnectTimeout = msg.contains("connect") || msg.contains("failed to connect");
                if (allowLongPollReadTimeout && !isConnectTimeout) {
                    return null;
                }
                throw new IOException(actionLabel + (isConnectTimeout ? "：网络连接超时" : "：网络请求超时"));
            } catch (ConnectException ce) {
                throw new IOException(actionLabel + "：网络连接失败");
            } catch (IOException ioe) {
                // Preserve already-sanitized Chinese messages; scrub raw OkHttp/URL strings.
                String m = ioe.getMessage();
                if (m != null && m.startsWith(actionLabel)) {
                    throw ioe;
                }
                throw new IOException(actionLabel + "：网络通信异常");
            } finally {
                if (callRef != null) callRef.compareAndSet(call, null);
            }
        }
        throw new IOException(actionLabel + "：重定向次数过多");
    }

    private static String readBoundedBody(ResponseBody body, String actionLabel) throws IOException {
        if (body == null) return "";
        try (InputStream is = body.byteStream()) {
            ByteArrayOutputStream baos = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            int total = 0;
            int n;
            while ((n = is.read(buf)) != -1) {
                total += n;
                if (total > MAX_RESPONSE_BYTES) {
                    throw new IOException(actionLabel + "：响应体超出安全上限");
                }
                baos.write(buf, 0, n);
            }
            return new String(baos.toByteArray(), StandardCharsets.UTF_8);
        }
    }

    private static String urlEncode(String s) {
        try {
            return URLEncoder.encode(s != null ? s : "", "UTF-8").replace("+", "%20");
        } catch (Exception ignored) {
            return s != null ? s : "";
        }
    }

    private static boolean isEmpty(String s) {
        return s == null || s.trim().isEmpty();
    }

    private static Integer optIntStrict(JSONObject obj, String key) {
        if (obj == null || !obj.has(key) || obj.isNull(key)) return null;
        Object v = obj.opt(key);
        if (v instanceof Integer || v instanceof Long || v instanceof Short || v instanceof Byte) {
            long lv = ((Number) v).longValue();
            if (lv < Integer.MIN_VALUE || lv > Integer.MAX_VALUE) return null;
            return (int) lv;
        }
        if (v instanceof Number) {
            // Reject floating-point values (e.g., 2.9 must NOT truncate to status 2).
            return null;
        }
        if (v instanceof String) {
            try {
                return Integer.parseInt(((String) v).trim());
            } catch (NumberFormatException ignored) {
                return null;
            }
        }
        return null;
    }

    private static Boolean optTruthyState(JSONObject obj, String key) {
        if (obj == null || !obj.has(key) || obj.isNull(key)) return null;
        Object v = obj.opt(key);
        if (v instanceof Boolean) return (Boolean) v;
        if (v instanceof Number) return ((Number) v).intValue() != 0;
        if (v instanceof String) {
            String s = ((String) v).trim().toLowerCase(Locale.ROOT);
            if ("1".equals(s) || "true".equals(s)) return Boolean.TRUE;
            if ("0".equals(s) || "false".equals(s)) return Boolean.FALSE;
        }
        return null;
    }

    // ---- Pure deterministic parsers (unit-tested in CloudQrLoginTest) ----

    private static boolean indicatesDeletion(String rawHeader, String val) {
        if (val.isEmpty() || "deleted".equalsIgnoreCase(val)) return true;
        String[] parts = rawHeader.split(";");
        for (int i = 1; i < parts.length; i++) {
            String attr = parts[i].trim();
            int eq = attr.indexOf('=');
            if (eq <= 0) continue;
            String k = attr.substring(0, eq).trim().toLowerCase(Locale.ROOT);
            String v = attr.substring(eq + 1).trim();
            if ("max-age".equals(k)) {
                try {
                    if (Long.parseLong(v) <= 0L) return true;
                } catch (NumberFormatException ignored) {
                }
            } else if ("expires".equals(k) && (v.contains("1970") || v.contains("1969"))) {
                return true;
            }
        }
        return false;
    }

    public static void mergeSetCookies(Map<String, String> jar, List<String> headers) {
        if (headers == null) return;
        for (String raw : headers) {
            if (raw == null) continue;
            int semi = raw.indexOf(';');
            String pair = semi >= 0 ? raw.substring(0, semi) : raw;
            int eq = pair.indexOf('=');
            if (eq <= 0) continue;
            String k = pair.substring(0, eq).trim();
            String v = pair.substring(eq + 1).trim();
            if (k.isEmpty()) continue;
            if (indicatesDeletion(raw, v)) {
                jar.remove(k);
                continue;
            }
            jar.put(k, v);
        }
    }

    public static String formatCookieHeader(Map<String, String> jar) {
        StringBuilder sb = new StringBuilder();
        for (Map.Entry<String, String> e : jar.entrySet()) {
            if (e.getKey() == null || e.getValue() == null) continue;
            String k = e.getKey().trim();
            String v = e.getValue().trim();
            if (k.isEmpty() || v.isEmpty()) continue;
            if (sb.length() > 0) sb.append("; ");
            sb.append(k).append('=').append(v);
        }
        return sb.toString();
    }

    public static String validateQuarkUcAccountInfo(String json) throws IOException {
        if (json == null || json.trim().isEmpty()) return "";
        JSONObject obj;
        try {
            obj = new JSONObject(json);
        } catch (Exception e) {
            throw new IOException("解析网盘用户信息响应失败");
        }
        if (obj.has("success") && !obj.optBoolean("success", true)) {
            throw new IOException("网盘登录态校验未通过");
        }
        Integer status = optIntStrict(obj, "status");
        if (status != null && status != 0 && status != 200 && status != 2000000) {
            throw new IOException("网盘登录态兑换失败（状态码 " + status + "）");
        }
        Integer code = optIntStrict(obj, "code");
        if (code != null && code != 0 && code != 200 && code != 2000000) {
            throw new IOException("网盘登录态兑换失败（错误码 " + code + "）");
        }
        JSONObject data = obj.optJSONObject("data");
        if (data != null) {
            String nick = data.optString("nickname", "").trim();
            if (!nick.isEmpty()) return nick;
            return data.optString("mobilekps", "").trim();
        }
        return "";
    }

    public static String validateQuarkUcJar(Map<String, String> jar, boolean followupSucceeded,
                                            boolean hasAccountInfo) throws IOException {
        boolean hasPus = !isEmpty(jar.get("__pus"));
        boolean hasPuus = !isEmpty(jar.get("__puus"));
        if (!hasPus) {
            throw new IOException("扫码已确认但缺少核心登录凭证（__pus），已保留原有配置");
        }
        if (!hasPuus && !(followupSucceeded && hasAccountInfo)) {
            throw new IOException("网盘会话兑换未完成（缺少 __puus），已保留原有配置，请重试");
        }
        String finalCookie = formatCookieHeader(jar);
        if (finalCookie.isEmpty()) {
            throw new IOException("扫码已确认但未获取到有效 Cookie，请重试");
        }
        return finalCookie;
    }

    public static Session parseQuarkUcToken(Provider provider, String requestId, String json) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析 " + provider.displayName + " 二维码响应失败");
        Integer status = optIntStrict(obj, "status");
        if (status == null || status != 2000000) {
            throw new IOException(provider.displayName + " 二维码申请失败（状态码 " + (status != null ? status : -1) + "）");
        }
        JSONObject data = obj.optJSONObject("data");
        JSONObject members = data != null ? data.optJSONObject("members") : null;
        String token = members != null ? members.optString("token", "").trim() : "";
        if (token.isEmpty()) {
            throw new IOException(provider.displayName + " 返回缺少 token");
        }
        String qrUrl;
        if (provider == Provider.QUARK) {
            qrUrl = QUARK_QR_BASE
                    + "?uc_param_str=&token=" + urlEncode(token)
                    + "&client_id=" + QUARK_CLIENT_ID
                    + "&uc_biz_str=S%3Acustom%7COPT%3ASAREA%400%7COPT%3AIMMERSIVE%401%7COPT%3ABACK_BTN_STYLE%400";
        } else {
            qrUrl = UC_QR_BASE
                    + "?uc_param_str=dsdnfrpfbivesscpgimibtbmnijblauputogpintnwktprchmt&token=" + urlEncode(token)
                    + "&client_id=" + UC_CLIENT_ID
                    + "&uc_biz_str=S%3Acustom%7CC%3Atitlebar_fix";
        }
        return new Session(provider, qrUrl, token, requestId, "");
    }

    public static PollResult parseQuarkUcPoll(String json) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析扫码状态响应失败");
        Integer statusObj = optIntStrict(obj, "status");
        int status = statusObj != null ? statusObj : -1;
        if (status == 2000000) {
            JSONObject data = obj.optJSONObject("data");
            JSONObject members = data != null ? data.optJSONObject("members") : null;
            String st = members != null ? members.optString("service_ticket", "").trim() : "";
            if (st.isEmpty()) {
                throw new IOException("扫码已确认但缺少 service_ticket");
            }
            return new PollResult(PollStatus.CONFIRMED, st, "");
        }
        if (status == 50004001) {
            return PollResult.of(PollStatus.WAITING);
        }
        if (status == 50004002) {
            return PollResult.of(PollStatus.EXPIRED);
        }
        String msg = obj.optString("message", "");
        if (msg.contains("过期") || msg.toLowerCase(Locale.ROOT).contains("expire")) {
            return PollResult.of(PollStatus.EXPIRED);
        }
        throw new IOException("扫码轮询异常（状态码 " + status + "）");
    }

    public static Session parseAliGenerate(String json) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析阿里云盘二维码响应失败");
        JSONObject content = obj.optJSONObject("content");
        if (content != null && content.has("success") && !content.optBoolean("success", true)) {
            throw new IOException("阿里云盘二维码申请失败");
        }
        JSONObject data = content != null ? content.optJSONObject("data") : null;
        if (data == null) throw new IOException("阿里云盘二维码响应缺少 content.data");
        String codeContent = data.optString("codeContent", "").trim();
        String ck = data.optString("ck", "").trim();
        String t = data.isNull("t") ? "" : String.valueOf(data.opt("t")).trim();
        if (codeContent.isEmpty() || ck.isEmpty() || t.isEmpty() || "null".equals(t)) {
            throw new IOException("阿里云盘二维码字段不完整");
        }
        return new Session(Provider.ALI, codeContent, ck, t, "");
    }

    public static PollResult parseAliPoll(String json) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析阿里云盘扫码状态失败");
        JSONObject content = obj.optJSONObject("content");
        if (content != null && content.has("success") && !content.optBoolean("success", true)) {
            throw new IOException("阿里云盘扫码状态查询返回失败");
        }
        JSONObject data = content != null ? content.optJSONObject("data") : null;
        if (data == null) throw new IOException("阿里云盘状态响应缺少 content.data");
        String st = data.optString("qrCodeStatus", "").trim();
        if (st.isEmpty()) {
            throw new IOException("阿里云盘状态响应缺少 qrCodeStatus");
        }
        switch (st) {
            case "NEW":
                return PollResult.of(PollStatus.WAITING);
            case "SCANED":
                return PollResult.of(PollStatus.SCANNED);
            case "EXPIRED":
                return PollResult.of(PollStatus.EXPIRED);
            case "CANCELED":
                return PollResult.of(PollStatus.CANCELLED);
            case "CONFIRMED": {
                String bizB64 = data.optString("bizExt", "").trim();
                if (bizB64.isEmpty()) throw new IOException("阿里云盘已确认但缺少 bizExt");
                byte[] raw = decodeBase64Strict(bizB64);
                JSONObject biz = parseAliBizExtJson(raw);
                JSONObject pds = biz.optJSONObject("pds_login_result");
                String rt = pds != null ? pds.optString("refreshToken", "").trim() : "";
                if (rt.isEmpty()) rt = biz.optString("refreshToken", "").trim();
                if (rt.isEmpty()) throw new IOException("未在阿里云盘授权结果中找到有效 refreshToken");
                String nick = pds != null ? pds.optString("nickName", "").trim() : "";
                if (nick.isEmpty() && pds != null) nick = pds.optString("userName", "").trim();
                return new PollResult(PollStatus.CONFIRMED, rt, nick);
            }
            default:
                throw new IOException("阿里云盘未知扫码状态（" + st + "）");
        }
    }

    private static JSONObject parseAliBizExtJson(byte[] raw) throws IOException {
        String decoded = decodeStrictCharset(raw, StandardCharsets.UTF_8);
        if (decoded == null) {
            decoded = decodeStrictCharset(raw, Charset.forName("GBK"));
        }
        if (decoded == null) {
            throw new IOException("解码阿里云盘 bizExt 失败（字符集无法识别）");
        }
        return parseJsonSafe(decoded, "解析阿里云盘 bizExt JSON 失败");
    }

    private static String decodeStrictCharset(byte[] raw, Charset cs) {
        try {
            CharsetDecoder decoder = cs.newDecoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT);
            CharBuffer cb = decoder.decode(ByteBuffer.wrap(raw));
            return cb.toString();
        } catch (Exception ignored) {
            return null;
        }
    }

    private static byte[] decodeBase64Strict(String b64) throws IOException {
        // Pure-JVM strict Base64 decoder (works identically on Android API 19+ & JUnit host JVM).
        StringBuilder sb = new StringBuilder(b64.length());
        for (int i = 0; i < b64.length(); i++) {
            char c = b64.charAt(i);
            if (!Character.isWhitespace(c)) sb.append(c);
        }
        String clean = sb.toString();
        if (clean.isEmpty()) {
            throw new IOException("解码阿里云盘 bizExt 失败（Base64 为空）");
        }
        int mod = clean.length() % 4;
        if (mod == 1) {
            throw new IOException("解码阿里云盘 bizExt 失败（非法 Base64 长度）");
        }
        if (mod == 2) clean = clean + "==";
        else if (mod == 3) clean = clean + "=";

        int len = clean.length();
        int pad = 0;
        if (clean.charAt(len - 1) == '=') pad++;
        if (clean.charAt(len - 2) == '=') pad++;
        int outLen = (len / 4) * 3 - pad;
        byte[] out = new byte[Math.max(0, outLen)];
        int oi = 0;
        for (int i = 0; i < len; i += 4) {
            boolean lastQuad = (i + 4 == len);
            int c0 = b64ValStrict(clean.charAt(i));
            int c1 = b64ValStrict(clean.charAt(i + 1));
            char ch2 = clean.charAt(i + 2);
            char ch3 = clean.charAt(i + 3);
            int c2 = (lastQuad && ch2 == '=' && ch3 == '=') ? 0 : b64ValStrict(ch2);
            int c3 = (lastQuad && ch3 == '=') ? 0 : b64ValStrict(ch3);
            if (c0 < 0 || c1 < 0 || c2 < 0 || c3 < 0) {
                throw new IOException("解码阿里云盘 bizExt 失败（包含非法 Base64 字符）");
            }
            int n = (c0 << 18) | (c1 << 12) | (c2 << 6) | c3;
            if (oi < out.length) out[oi++] = (byte) ((n >> 16) & 0xFF);
            if (oi < out.length) out[oi++] = (byte) ((n >> 8) & 0xFF);
            if (oi < out.length) out[oi++] = (byte) (n & 0xFF);
        }
        return out;
    }

    private static int b64ValStrict(char c) {
        if (c >= 'A' && c <= 'Z') return c - 'A';
        if (c >= 'a' && c <= 'z') return c - 'a' + 26;
        if (c >= '0' && c <= '9') return c - '0' + 52;
        if (c == '+' || c == '-') return 62;
        if (c == '/' || c == '_') return 63;
        return -1;
    }

    public static Session parse115Token(String json) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析 115 二维码响应失败");
        if (Boolean.FALSE.equals(optTruthyState(obj, "state"))) {
            throw new IOException("115 二维码申请失败");
        }
        JSONObject data = obj.optJSONObject("data");
        if (data == null) throw new IOException("115 二维码响应缺少 data");
        String uid = data.optString("uid", "").trim();
        String time = data.isNull("time") ? "" : String.valueOf(data.opt("time")).trim();
        String sign = data.optString("sign", "").trim();
        String qr = data.optString("qrcode", "").trim();
        if (uid.isEmpty() || time.isEmpty() || "null".equals(time) || sign.isEmpty()) {
            throw new IOException("115 二维码字段不完整");
        }
        if (qr.isEmpty()) qr = "https://115.com/scan/dg-" + uid;
        return new Session(Provider.PAN115, qr, uid, time, sign);
    }

    public static PollStatus parse115Status(String json) throws Exception {
        if (json == null || json.trim().isEmpty()) {
            throw new IOException("115 扫码状态返回空响应");
        }
        JSONObject obj = parseJsonSafe(json, "解析 115 扫码状态失败");
        Integer code = optIntStrict(obj, "code");
        if (code != null && code == 40199002) return PollStatus.EXPIRED;
        Boolean state = optTruthyState(obj, "state");
        if (Boolean.FALSE.equals(state)) {
            throw new IOException("115 扫码状态查询失败（错误码 " + (code != null ? code : -1) + "）");
        }
        JSONObject data = obj.optJSONObject("data");
        Integer st = optIntStrict(data, "status");
        if (st == null) {
            if (Boolean.TRUE.equals(state) && data != null && data.length() == 0
                    && (code == null || code == 0)) {
                return PollStatus.WAITING;
            }
            throw new IOException("115 扫码状态响应缺少有效 status");
        }
        switch (st) {
            case 0:
                return PollStatus.WAITING;
            case 1:
                return PollStatus.SCANNED;
            case 2:
                return PollStatus.CONFIRMED;
            case -1:
                return PollStatus.EXPIRED;
            case -2:
                return PollStatus.CANCELLED;
            default:
                throw new IOException("115 扫码返回未知状态（" + st + "）");
        }
    }

    public static PollResult parse115LoginCookie(String json, List<String> setCookies) throws Exception {
        Map<String, String> jar = new TreeMap<>();
        mergeSetCookies(jar, setCookies);
        return parse115LoginCookieJar(json, jar);
    }

    private static PollResult parse115LoginCookieJar(String json, Map<String, String> initialJar) throws Exception {
        Map<String, String> jar = new TreeMap<>(initialJar);
        JSONObject obj = parseJsonSafe(json, "解析 115 登录结果失败");
        if (!Boolean.TRUE.equals(optTruthyState(obj, "state"))) {
            Integer code = optIntStrict(obj, "code");
            throw new IOException("115 登录态兑换失败（错误码 " + (code != null ? code : -1) + "）");
        }
        JSONObject data = obj.optJSONObject("data");
        JSONObject cookieObj = data != null ? data.optJSONObject("cookie") : null;
        if (cookieObj != null) {
            Iterator<String> keys = cookieObj.keys();
            while (keys.hasNext()) {
                String k = keys.next();
                String v = cookieObj.optString(k, "").trim();
                if (!k.trim().isEmpty() && !v.isEmpty()) {
                    jar.put(k.trim(), v);
                }
            }
        }
        if (isEmpty(jar.get("UID")) || isEmpty(jar.get("CID")) || isEmpty(jar.get("SEID"))) {
            throw new IOException("115 扫码已确认但缺少必要登录凭证（UID/CID/SEID），已保留原有配置");
        }
        String cookie = formatCookieHeader(jar);
        String user = data != null ? data.optString("user_name", "").trim() : "";
        return new PollResult(PollStatus.CONFIRMED, cookie, user);
    }

    public static Session parseBiliGenerate(String json) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析 B 站二维码响应失败");
        Integer code = optIntStrict(obj, "code");
        if (code == null || code != 0) {
            throw new IOException("B 站二维码申请失败（错误码 " + (code != null ? code : -1) + "）");
        }
        JSONObject data = obj.optJSONObject("data");
        String url = data != null ? data.optString("url", "").trim() : "";
        String key = data != null ? data.optString("qrcode_key", "").trim() : "";
        if (url.isEmpty() || key.isEmpty()) throw new IOException("B 站二维码字段不完整");
        return new Session(Provider.BILI, url, key, "", "");
    }

    public static PollResult parseBiliPoll(String json, List<String> setCookies) throws Exception {
        Map<String, String> jar = new TreeMap<>();
        mergeSetCookies(jar, setCookies);
        return parseBiliPollJar(json, jar);
    }

    private static PollResult parseBiliPollJar(String json, Map<String, String> initialJar) throws Exception {
        JSONObject obj = parseJsonSafe(json, "解析 B 站扫码状态失败");
        Integer topCode = optIntStrict(obj, "code");
        if (topCode == null || topCode != 0) {
            throw new IOException("B 站扫码状态接口异常（错误码 " + (topCode != null ? topCode : -1) + "）");
        }
        JSONObject data = obj.optJSONObject("data");
        if (data == null) throw new IOException("B 站状态响应缺少 data");
        Integer codeObj = optIntStrict(data, "code");
        int code = codeObj != null ? codeObj : -1;
        if (code == 86101) return PollResult.of(PollStatus.WAITING);
        if (code == 86090) return PollResult.of(PollStatus.SCANNED);
        if (code == 86038) return PollResult.of(PollStatus.EXPIRED);
        if (code == 0) {
            Map<String, String> jar = new TreeMap<>(initialJar);
            String redirectUrl = data.optString("url", "").trim();
            if (!redirectUrl.isEmpty()) {
                Map<String, String> q = parseQueryParams(redirectUrl);
                for (String key : new String[]{"SESSDATA", "bili_jct", "DedeUserID", "DedeUserID__ckMd5", "sid"}) {
                    String v = q.get(key);
                    if (v != null && !v.isEmpty() && !jar.containsKey(key)) {
                        jar.put(key, v);
                    }
                }
            }
            if (isEmpty(jar.get("SESSDATA"))) {
                throw new IOException("B 站扫码已确认但缺少 SESSDATA 凭证，已保留原有配置");
            }
            String cookie = formatCookieHeader(jar);
            String uid = jar.get("DedeUserID");
            String hint = (uid != null && !uid.isEmpty()) ? ("UID " + uid) : "";
            return new PollResult(PollStatus.CONFIRMED, cookie, hint);
        }
        throw new IOException("B 站扫码状态异常（错误码 " + code + "）");
    }

    private static JSONObject parseJsonSafe(String json, String sanitizedErr) throws IOException {
        try {
            return new JSONObject(json);
        } catch (Exception e) {
            throw new IOException(sanitizedErr);
        }
    }

    private static Map<String, String> parseQueryParams(String rawUrl) {
        Map<String, String> out = new LinkedHashMap<>();
        try {
            String query = URI.create(rawUrl).getRawQuery();
            if (query == null || query.isEmpty()) return out;
            for (String part : query.split("&")) {
                int eq = part.indexOf('=');
                if (eq <= 0) continue;
                String k = URLDecoder.decode(part.substring(0, eq), "UTF-8");
                String v = URLDecoder.decode(part.substring(eq + 1), "UTF-8");
                out.put(k, v);
            }
        } catch (Throwable ignored) {
        }
        return out;
    }
}
